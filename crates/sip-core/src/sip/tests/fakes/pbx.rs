//! A PBX with BLF: answers SUBSCRIBE with Digest auth and pushes dialog-info NOTIFYs.

use std::net::SocketAddr;
use std::num::NonZeroU16;
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, UdpSocket};

use crate::media::rtp::socket::hear;
use crate::sip::tests::{
    AUTH_ID, NONCE, REALM, WAIT, header, md5_hex, plain_line, quoted_param, reply,
};
use crate::{SipLine, Transport};

pub(crate) const TARGET: &str = "1001@127.0.0.1";

/// The last SUBSCRIBE the fake PBX accepted, which is all it needs to push NOTIFYs back.
#[derive(Clone)]
pub(crate) struct Dialog {
    pub(crate) from: SocketAddr,
    pub(crate) call_id: String,
    pub(crate) contact: String,
    pub(crate) from_header: String,
}

/// Behaviour a test can switch on in the fake PBX.
#[derive(Default)]
pub(crate) struct Knobs {
    /// Adds this Record-Route value (and a Contact) to every 2xx.
    pub(crate) record_route: Option<String>,
    /// Answers 423 with this Min-Expires to a SUBSCRIBE asking for less.
    pub(crate) min_expires: Option<u32>,
    /// Grants this many seconds whatever was asked.
    pub(crate) grant_expires: Option<u32>,
    /// Answers the next in-dialog SUBSCRIBE (one with a To tag) with this status instead.
    pub(crate) fail_in_dialog: Option<u16>,
    /// Refuses the message-summary package, like a PBX without a mailbox for the line.
    pub(crate) no_mailbox: bool,
    /// Refuses every package but this one.
    pub(crate) only: Option<&'static str>,
    /// Sends a NOTIFY with this dialog state before the 200 to a SUBSCRIBE, as RFC 6665 section 4.1.2.4
    /// allows.
    pub(crate) notify_first: Option<&'static str>,
    /// Refuses every new subscription with this status, like a PBX that has no such list.
    pub(crate) refuse_new: Option<u16>,
}

pub(crate) struct FakePbx {
    pub(crate) knobs: Arc<Mutex<Knobs>>,
    pub(crate) addr: SocketAddr,
    pub(crate) socket: Arc<UdpSocket>,
    pub(crate) requests: Arc<Mutex<Vec<String>>>,
    pub(crate) dialog: Arc<Mutex<Option<Dialog>>>,
    /// The engine's answers to the NOTIFYs this fake PBX sent.
    pub(crate) answers: Arc<Mutex<Vec<String>>>,
    /// Gives every NOTIFY its own branch and CSeq, so none is taken for a retransmission.
    pub(crate) notify_seq: std::sync::atomic::AtomicU32,
}

/// The parts of a NOTIFY a test may bend.
pub(crate) struct Notify<'a> {
    pub(crate) state: Option<&'a str>,
    pub(crate) call_id: Option<&'a str>,
    pub(crate) event: &'a str,
    /// The complete Subscription-State header line.
    pub(crate) sub_state: &'a str,
    pub(crate) content_type: &'a str,
    pub(crate) version: Option<u32>,
    pub(crate) cseq: Option<u32>,
    /// Sent as it is, instead of a dialog-info document.
    pub(crate) body: Option<&'a str>,
}

impl Default for Notify<'_> {
    fn default() -> Self {
        Self {
            state: None,
            call_id: None,
            event: "Event: dialog\r\n",
            sub_state: "Subscription-State: active;expires=60\r\n",
            content_type: "application/dialog-info+xml",
            version: None,
            cseq: None,
            body: None,
        }
    }
}

fn mirror(request: &str, code: u16, reason: &str, to_tag: bool) -> String {
    let mut out = format!("SIP/2.0 {code} {reason}\r\n");
    for line in request.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        if key.eq_ignore_ascii_case("via") {
            // A real PBX fills in where it saw the request come from (RFC 3581), as Asterisk does.
            let value = value.replacen(";rport", ";rport=5060;received=127.0.0.1", 1);
            out.push_str(&format!("{key}:{value}\r\n"));
        } else if ["from", "call-id", "cseq"]
            .iter()
            .any(|k| key.eq_ignore_ascii_case(k))
        {
            out.push_str(&format!("{key}:{value}\r\n"));
        } else if key.eq_ignore_ascii_case("to") {
            if to_tag && !value.contains("tag=") {
                out.push_str(&format!("To:{value};tag=pbx\r\n"));
            } else {
                out.push_str(&format!("To:{value}\r\n"));
            }
        }
    }
    out
}

/// An unquoted parameter of an Authorization header, such as `nc=00000001`.
fn header_param(header_value: &str, key: &str) -> String {
    header_value
        .split(',')
        .find_map(|part| {
            part.trim()
                .strip_prefix(&format!("{key}="))
                .map(str::to_owned)
        })
        .unwrap_or_default()
}

fn subscribe_reply(request: &str, password: &str, knobs: &mut Knobs, pbx: SocketAddr) -> String {
    let Some(auth) = header(request, "Authorization") else {
        let mut out = mirror(request, 401, "Unauthorized", true);
        out.push_str(&format!(
            "WWW-Authenticate: Digest realm=\"{REALM}\", nonce=\"{NONCE}\", opaque=\"op4que\", algorithm=MD5, qop=\"auth\"\r\nContent-Length:  0\r\n\r\n"
        ));
        return out;
    };
    let uri = quoted_param(auth, "uri").unwrap_or_default();
    let ha1 = md5_hex(&format!("{AUTH_ID}:{REALM}:{password}"));
    let ha2 = md5_hex(&format!("SUBSCRIBE:{uri}"));
    // qop=auth, as Asterisk demands: the response also covers the nonce count and client nonce.
    let expected = md5_hex(&format!(
        "{ha1}:{NONCE}:{}:{}:auth:{ha2}",
        header_param(auth, "nc"),
        quoted_param(auth, "cnonce").unwrap_or_default()
    ));
    if quoted_param(auth, "response").as_deref() != Some(expected.as_str()) {
        return format!(
            "{}Content-Length: 0\r\n\r\n",
            mirror(request, 403, "Forbidden", false)
        );
    }
    let asked: u32 = header(request, "Expires")
        .and_then(|v| v.parse().ok())
        .unwrap_or(60);
    let in_dialog = header(request, "To").is_some_and(|to| to.contains("tag="));
    if in_dialog && let Some(code) = knobs.fail_in_dialog.take() {
        return format!(
            "{}Content-Length: 0\r\n\r\n",
            mirror(request, code, "Failure", false)
        );
    }
    if !in_dialog && let Some(code) = knobs.refuse_new {
        return format!(
            "{}Content-Length: 0\r\n\r\n",
            mirror(request, code, "Refused", true)
        );
    }
    if let Some(min) = knobs.min_expires.filter(|min| asked != 0 && asked < *min) {
        return format!(
            "{}Min-Expires: {min}\r\nContent-Length: 0\r\n\r\n",
            mirror(request, 423, "Interval Too Brief", false)
        );
    }
    let expires = knobs.grant_expires.unwrap_or(asked);
    let record_route = knobs
        .record_route
        .as_ref()
        .map_or_else(String::new, |rr| format!("Record-Route: {rr}\r\n"));
    format!(
        "{}{record_route}Contact: <sip:pbx@{pbx}>\r\nExpires: {expires}\r\nContent-Length: 0\r\n\r\n",
        mirror(request, 200, "OK", true)
    )
}

impl FakePbx {
    pub(crate) async fn start(password: &'static str) -> Self {
        let socket = Arc::new(UdpSocket::bind("127.0.0.1:0").await.expect("udp bind"));
        let pbx = Self {
            addr: socket.local_addr().expect("addr"),
            socket: Arc::clone(&socket),
            requests: Arc::default(),
            dialog: Arc::default(),
            answers: Arc::default(),
            notify_seq: std::sync::atomic::AtomicU32::new(100),
            knobs: Arc::default(),
        };
        let (requests, dialog, answers, knobs, pbx_addr) = (
            Arc::clone(&pbx.requests),
            Arc::clone(&pbx.dialog),
            Arc::clone(&pbx.answers),
            Arc::clone(&pbx.knobs),
            pbx.addr,
        );
        tokio::spawn(async move {
            let mut buf = vec![0u8; 8192];
            while let Ok((len, from)) = hear(&socket, &mut buf).await {
                let message = String::from_utf8_lossy(&buf[..len]).into_owned();
                if message.starts_with("SIP/2.0") {
                    // The engine's answer to one of our NOTIFYs.
                    answers.lock().expect("answers").push(message.clone());
                    continue;
                }
                requests.lock().expect("requests").push(message.clone());
                if let Some(answer) = reply(&message, password)
                    && socket.send_to(answer.as_bytes(), from).await.is_err()
                {
                    break;
                }
                if !message.starts_with("SUBSCRIBE ") {
                    continue;
                }
                // This fake PBX only knows the dialog package; presence is refused at once.
                let (no_mailbox, only) = {
                    let knobs = knobs.lock().expect("knobs");
                    (knobs.no_mailbox, knobs.only)
                };
                let event = header(&message, "Event");
                if event == Some("presence")
                    || (no_mailbox && event == Some("message-summary"))
                    || only.is_some_and(|only| event != Some(only))
                {
                    if socket
                        .send_to(bad_event(&message).as_bytes(), from)
                        .await
                        .is_err()
                    {
                        break;
                    }
                    continue;
                }
                let response = subscribe_reply(
                    &message,
                    password,
                    &mut knobs.lock().expect("knobs"),
                    pbx_addr,
                );
                if response.starts_with("SIP/2.0 200") {
                    let early = knobs.lock().expect("knobs").notify_first.take();
                    if let Some(state) = early {
                        let body = format!(
                            "<dialog-info state=\"full\"><dialog id=\"1\"><state>{state}</state></dialog></dialog-info>"
                        );
                        let kind = "application/dialog-info+xml";
                        let notify = notify_over("UDP", &message, pbx_addr, kind, &body);
                        if socket.send_to(notify.as_bytes(), from).await.is_err() {
                            break;
                        }
                        // Two datagrams may overtake each other; this one has to be read first.
                        tokio::time::sleep(NOTIFY_LEAD).await;
                    }
                    *dialog.lock().expect("dialog") = Some(Dialog {
                        from,
                        call_id: header(&message, "Call-ID").unwrap_or_default().to_owned(),
                        contact: header(&message, "Contact")
                            .unwrap_or_default()
                            .trim_matches(|c| c == '<' || c == '>')
                            .to_owned(),
                        from_header: header(&message, "From").unwrap_or_default().to_owned(),
                    });
                }
                if socket.send_to(response.as_bytes(), from).await.is_err() {
                    break;
                }
            }
        });
        pbx
    }

    /// Also takes SUBSCRIBEs over TCP, on the port it has for UDP, and answers each accepted one
    /// with a NOTIFY of this type and body. An error: that port is taken for TCP.
    pub(crate) async fn serve_tcp(
        &self,
        password: &'static str,
        content_type: &'static str,
        body: String,
    ) -> std::io::Result<()> {
        let listener = TcpListener::bind(self.addr).await?;
        let (requests, addr) = (Arc::clone(&self.requests), self.addr);
        tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.expect("accept");
            let (mut heard, mut buf) = (String::new(), vec![0u8; 8192]);
            while let Ok(len) = stream.read(&mut buf).await
                && len > 0
            {
                heard.push_str(&String::from_utf8_lossy(&buf[..len]));
                // Neither a SUBSCRIBE nor the answer to a NOTIFY has a body.
                while let Some(end) = heard.find("\r\n\r\n") {
                    let message: String = heard.drain(..end + 4).collect();
                    if !message.starts_with("SUBSCRIBE ") {
                        continue;
                    }
                    requests.lock().expect("requests").push(message.clone());
                    let mut answer =
                        subscribe_reply(&message, password, &mut Knobs::default(), addr);
                    if answer.starts_with("SIP/2.0 200") {
                        answer.push_str(&notify_over("TCP", &message, addr, content_type, &body));
                    }
                    stream.write_all(answer.as_bytes()).await.expect("write");
                }
            }
        });
        Ok(())
    }

    pub(crate) fn subscribes(&self) -> Vec<String> {
        self.requests
            .lock()
            .expect("requests")
            .iter()
            .filter(|r| r.starts_with("SUBSCRIBE ") && header(r, "Event") != Some("presence"))
            .cloned()
            .collect()
    }

    /// The SUBSCRIBEs for the presence package, which this fake PBX refuses.
    pub(crate) fn presence_subscribes(&self) -> Vec<String> {
        self.requests
            .lock()
            .expect("requests")
            .iter()
            .filter(|r| r.starts_with("SUBSCRIBE ") && header(r, "Event") == Some("presence"))
            .cloned()
            .collect()
    }

    /// Pushes a dialog-info NOTIFY for the accepted subscription; `call_id` overrides the Call-ID.
    pub(crate) async fn notify(&self, state: Option<&str>, call_id: Option<&str>) {
        self.notify_event(state, call_id, "Event: dialog\r\n").await;
    }

    /// `event` is the complete Event header line (or empty), so a test can break it.
    pub(crate) async fn notify_event(
        &self,
        state: Option<&str>,
        call_id: Option<&str>,
        event: &str,
    ) {
        let opts = Notify {
            state,
            call_id,
            event,
            ..Notify::default()
        };
        self.notify_with(opts).await;
    }

    pub(crate) async fn notify_with(&self, opts: Notify<'_>) {
        let Notify {
            state,
            call_id,
            event,
            sub_state,
            content_type,
            version,
            cseq,
            body: raw_body,
        } = opts;
        let dialog = self
            .dialog
            .lock()
            .expect("dialog")
            .clone()
            .expect("subscription accepted");
        let version = version.map_or_else(String::new, |v| format!(" version=\"{v}\""));
        let body = match state {
            Some(s) => format!(
                "<dialog-info{version} state=\"full\"><dialog id=\"1\"><state>{s}</state></dialog></dialog-info>"
            ),
            None => format!("<dialog-info{version} state=\"full\"></dialog-info>"),
        };
        let body = raw_body.map_or(body, str::to_owned);
        let n = self
            .notify_seq
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let cseq = cseq.unwrap_or(n);
        let message = format!(
            "NOTIFY {contact} SIP/2.0\r\nVia: SIP/2.0/UDP {pbx};branch=z9hG4bKnotify{n}\r\nFrom: <sip:{TARGET}>;tag=pbx\r\nTo: {from}\r\nCall-ID: {call_id}\r\nCSeq: {cseq} NOTIFY\r\nContact: <sip:{TARGET}>\r\nMax-Forwards: 70\r\n{event}{sub_state}Content-Type: {content_type}\r\nContent-Length: {len}\r\n\r\n{body}",
            contact = dialog.contact,
            pbx = self.addr,
            from = dialog.from_header,
            call_id = call_id.unwrap_or(&dialog.call_id),
            len = body.len(),
            event = event,
        );
        self.socket
            .send_to(message.as_bytes(), dialog.from)
            .await
            .expect("send NOTIFY");
    }

    pub(crate) async fn wait_answer(&self, count: usize) -> Vec<String> {
        tokio::time::timeout(WAIT, async {
            loop {
                let answers = self.answers.lock().expect("answers").clone();
                if answers.len() >= count {
                    return answers;
                }
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        })
        .await
        .expect("timed out waiting for the engine to answer a NOTIFY")
    }
}

/// How long before the 200 an early NOTIFY is sent.
const NOTIFY_LEAD: std::time::Duration = std::time::Duration::from_millis(100);

/// The first dialog NOTIFY of the subscription that `request` opens.
fn notify_over(
    transport: &str,
    request: &str,
    pbx: SocketAddr,
    content_type: &str,
    body: &str,
) -> String {
    let line = |name| header(request, name).unwrap_or_default();
    format!(
        "NOTIFY {contact} SIP/2.0\r\nVia: SIP/2.0/{transport} {pbx};branch=z9hG4bKfirst{cseq}\r\nFrom: <sip:{TARGET}>;tag=pbx\r\nTo: {from}\r\nCall-ID: {call_id}\r\nCSeq: 1 NOTIFY\r\nContact: <sip:{TARGET}>\r\nMax-Forwards: 70\r\nEvent: dialog\r\nSubscription-State: active;expires=60\r\nContent-Type: {content_type}\r\nContent-Length: {len}\r\n\r\n{body}",
        contact = line("Contact").trim_matches(['<', '>']),
        cseq = line("CSeq").replace(' ', ""),
        from = line("From"),
        call_id = line("Call-ID"),
        len = body.len(),
    )
}

/// `489 Bad Event`, the answer of a PBX that does not know the requested event package.
fn bad_event(request: &str) -> String {
    let line = |name| header(request, name).unwrap_or_default();
    format!(
        "SIP/2.0 489 Bad Event\r\nVia: {}\r\nFrom: {}\r\nTo: {};tag=nopresence\r\nCall-ID: {}\r\nCSeq: {}\r\nContent-Length: 0\r\n\r\n",
        line("Via"),
        line("From"),
        line("To"),
        line("Call-ID"),
        line("CSeq"),
    )
}

pub(crate) fn line(pbx: &FakePbx, password: &str) -> SipLine {
    let mut line = plain_line();
    line.domain = pbx.addr.ip().to_string();
    line.sip_server = line.domain.clone();
    line.port = NonZeroU16::new(pbx.addr.port());
    line.transport = Transport::Udp;
    line.username = String::from("alice");
    line.auth_id = String::from(AUTH_ID);
    line.password = password.to_owned();
    line.has_password = true;
    line
}
