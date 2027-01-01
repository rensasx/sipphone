//! What a line tells the PBX about itself (RFC 3903), on the wire.

use crate::media::rtp::socket::hear;
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use tokio::net::UdpSocket;

use super::names::bears_only_our_name;
use super::{
    Commands, LINE_ID, PASSWORD, Seen, SipClient, WAIT, client, header, plain_line, reply,
};
use crate::{DndSpan, DoNotDisturb, SipCommand, SipLine, Transport, UserActivity, UserStatus};

/// An event state compositor: it takes every PUBLISH, except for the answers it is told to give.
struct Compositor {
    addr: std::net::SocketAddr,
    seen: Seen,
    /// A status line and further headers.
    refusals: Arc<Mutex<VecDeque<&'static str>>>,
}

fn answer(request: &str, status: &str, headers: &str) -> String {
    let mirrored = request.lines().filter(|line| {
        let name = line
            .split(':')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        ["via", "from", "to", "call-id", "cseq"].contains(&name.as_str())
    });
    let mirrored: String = mirrored.map(|line| format!("{line}\r\n")).collect();
    let mirrored = mirrored.replacen(";rport", ";rport=5060;received=127.0.0.1", 1);
    format!("SIP/2.0 {status}\r\n{mirrored}{headers}Content-Length: 0\r\n\r\n")
}

impl Compositor {
    /// `expires`: the time that it grants.
    async fn start(expires: u32) -> Self {
        let socket = UdpSocket::bind("127.0.0.1:0").await.expect("udp bind");
        let new = Self {
            addr: socket.local_addr().expect("addr"),
            seen: Seen::default(),
            refusals: Arc::default(),
        };
        let (seen, refusals) = (Arc::clone(&new.seen), Arc::clone(&new.refusals));
        tokio::spawn(async move {
            let mut buf = vec![0u8; 8192];
            let mut tags = 0;
            while let Ok((len, from)) = hear(&socket, &mut buf).await {
                let request = String::from_utf8_lossy(&buf[..len]).into_owned();
                let answer = if !request.starts_with("PUBLISH ") {
                    reply(&request, PASSWORD)
                } else if header(&request, "Authorization").is_none() {
                    let challenge = "WWW-Authenticate: Digest realm=\"pbx.test\", nonce=\"1\"\r\n";
                    Some(answer(&request, "401 Unauthorized", challenge))
                } else {
                    seen.lock().expect("seen").push(request.clone());
                    let refusal = refusals.lock().expect("refusals").pop_front();
                    Some(match refusal {
                        Some(refusal) => {
                            let (status, headers) = refusal.split_once('|').expect("both");
                            answer(&request, status, headers)
                        }
                        None => {
                            tags += 1;
                            let headers = format!("SIP-ETag: tag{tags}\r\nExpires: {expires}\r\n");
                            answer(&request, "200 OK", &headers)
                        }
                    })
                };
                if let Some(answer) = answer {
                    socket.send_to(answer.as_bytes(), from).await.expect("sent");
                }
            }
        });
        new
    }

    fn line(&self) -> SipLine {
        let mut line = plain_line();
        line.sip_server = self.addr.ip().to_string();
        line.domain.clone_from(&line.sip_server);
        line.port = std::num::NonZeroU16::new(self.addr.port());
        line.transport = Transport::Udp;
        line.extension = String::from("alice");
        line.username = String::from("alice");
        line.auth_id = String::from(super::AUTH_ID);
        line.password = String::from(PASSWORD);
        line.publish_state = true;
        line
    }

    async fn until(&self, count: usize) -> Vec<String> {
        let wait = async {
            loop {
                let seen = self.seen.lock().expect("seen").clone();
                if seen.len() >= count {
                    return seen;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
        };
        let found = tokio::time::timeout(WAIT, wait).await;
        found.unwrap_or_else(|_| panic!("{count} are due: {:#?}", self.seen.lock()))
    }

    /// Nothing more is told for a while.
    async fn stays_at(&self, count: usize) {
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert_eq!(self.seen.lock().expect("seen").len(), count);
    }
}

fn body(request: &str) -> &str {
    request.split_once("\r\n\r\n").expect("a message").1
}

fn dnd(on: bool) -> SipCommand {
    SipCommand::SetDoNotDisturb(DoNotDisturb {
        everywhere: on.then(DndSpan::default),
        ..DoNotDisturb::default()
    })
}

fn send(engine: &mut SipClient, command: SipCommand) {
    engine.send(command).expect("queued");
}

/// Sections 4.2 to 4.5: told, changed and taken back, each time with the last entity-tag.
#[tokio::test]
async fn the_state_is_told_changed_and_taken_back() {
    let pbx = Compositor::start(3600).await;
    let (mut engine, _events) = client("");
    engine.register(&pbx.line()).expect("queued");
    let first = pbx.until(1).await.remove(0);
    // The user of the domain, whatever port and transport lead there.
    let host = pbx.addr.ip();
    assert!(first.starts_with(&format!("PUBLISH sip:alice@{host} SIP/2.0\r\n")));
    assert!(body(&first).contains(&format!("entity=\"sip:alice@{host}\"")));
    let from = format!("<sip:alice@{host}>;tag=");
    assert!(header(&first, "From").is_some_and(|given| given.starts_with(&from)));
    assert_eq!(header(&first, "Event"), Some("presence"));
    assert_eq!(header(&first, "SIP-If-Match"), None);
    assert_eq!(header(&first, "Content-Type"), Some("application/pidf+xml"));
    assert_eq!(
        header(&first, "To"),
        Some(format!("<sip:alice@{host}>").as_str())
    );
    assert!(body(&first).contains("<note>Ready</note>"));
    bears_only_our_name(&first);

    send(&mut engine, dnd(true));
    let changed = pbx.until(2).await.remove(1);
    assert_eq!(header(&changed, "SIP-If-Match"), Some("tag1"));
    assert_eq!(header(&changed, "Call-ID"), header(&first, "Call-ID"));
    assert!(body(&changed).contains("<note>Do Not Disturb</note>"));
    // Section 10.4: the tuple keeps its name.
    let tuple = |text: &str| {
        Some(
            text.split_once("<tuple id=\"")?
                .1
                .split_once('"')?
                .0
                .to_owned(),
        )
    };
    assert!(tuple(&first).is_some() && tuple(&first) == tuple(&changed));

    let status = UserStatus {
        activity: UserActivity::Meal,
        text: String::from("Back at 14:00"),
    };
    send(&mut engine, SipCommand::SetUserStatus(Some(status)));
    let own = pbx.until(3).await.remove(2);
    assert!(body(&own).contains("<note>Back at 14:00</note>") && body(&own).contains("rpid:meal"));
    send(&mut engine, dnd(true));
    pbx.stays_at(3).await;

    send(&mut engine, SipCommand::Unregister { line_id: LINE_ID });
    let last = pbx.until(4).await.remove(3);
    assert_eq!(header(&last, "Expires"), Some("0"));
    assert_eq!(header(&last, "SIP-If-Match"), Some("tag3"));
    assert_eq!(header(&last, "Content-Type"), None);
    assert_eq!(body(&last), "");
}

/// Section 4.3.
#[tokio::test]
async fn before_it_expires_it_is_refreshed_without_a_body() {
    let pbx = Compositor::start(2).await;
    let (mut engine, _events) = client("");
    engine.register(&pbx.line()).expect("queued");
    let refresh = pbx.until(2).await.remove(1);
    assert_eq!(header(&refresh, "SIP-If-Match"), Some("tag1"));
    assert_eq!(header(&refresh, "Expires"), Some("300"));
    assert_eq!(body(&refresh), "");
}

/// Section 5.
#[tokio::test]
async fn a_state_that_the_pbx_has_lost_is_told_anew() {
    let pbx = Compositor::start(3600).await;
    let refusals = ["423 Interval Too Brief|Min-Expires: 900\r\n"];
    pbx.refusals.lock().expect("refusals").extend(refusals);
    let (mut engine, _events) = client("");
    engine.register(&pbx.line()).expect("queued");
    let seen = pbx.until(2).await;
    assert_eq!(header(&seen[1], "Expires"), Some("900"));

    let refusals = ["412 Conditional Request Failed|"];
    pbx.refusals.lock().expect("refusals").extend(refusals);
    send(&mut engine, dnd(true));
    let seen = pbx.until(4).await;
    assert_eq!(header(&seen[2], "SIP-If-Match"), Some("tag1"));
    assert_eq!(header(&seen[3], "SIP-If-Match"), None);
    assert!(body(&seen[3]).contains("Do Not Disturb"));
}

#[tokio::test]
async fn a_pbx_that_does_not_take_it_is_left_alone() {
    let pbx = Compositor::start(3600).await;
    pbx.refusals
        .lock()
        .expect("refusals")
        .push_back("489 Bad Event|");
    let (mut engine, _events) = client("");
    engine.register(&pbx.line()).expect("queued");
    pbx.until(1).await;
    send(&mut engine, dnd(true));
    engine.send(SipCommand::NetworkChanged).expect("queued");
    pbx.stays_at(1).await;
}

#[tokio::test]
async fn who_does_not_want_it_tells_nothing() {
    let pbx = Compositor::start(3600).await;
    let mut line = pbx.line();
    line.publish_state = false;
    let (mut engine, _events) = client("");
    engine.register(&line).expect("queued");
    pbx.stays_at(0).await;
}
