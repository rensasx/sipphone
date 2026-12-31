//! SIP in a WebSocket over TLS (RFC 7118): the handshake, whom the line trusts, calls both ways on
//! the one connection, and a new connection when it is closed.

use std::net::SocketAddr;
use std::num::NonZeroU16;
use std::sync::Arc;
use std::time::Duration;

use futures_util::{SinkExt as _, StreamExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{Notify, mpsc};
use tokio_rustls::TlsAcceptor;
use tokio_tungstenite::accept_hdr_async;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::server::{
    Callback, ErrorResponse, Request, Response,
};
use tokio_tungstenite::tungstenite::http::StatusCode;

use super::fakes::uas::{answer_sdp, audio, next_call, respond};
use super::registration::client_with_pins;
use super::{
    AUTH_ID, Commands as _, PASSWORD, Seen, WAIT, client, header, plain_line, reply, test_ca,
    tls_acceptor, tls_acceptor_with_pin,
};
use crate::{CallEnd, CallEvent, RegistrationState, SipEvent, SipLine, SrtpMode, Transport};

pub(super) const PATH: &str = "/asterisk/ws";
const PROTOCOL: &str = "sec-websocket-protocol";

/// A PBX that serves SIP only at `PATH`.
struct WssPbx {
    addr: SocketAddr,
    seen: Seen,
    /// What it sends by itself.
    push: mpsc::UnboundedSender<String>,
    /// Closes the connection that is open.
    close: Arc<Notify>,
}

impl WssPbx {
    async fn start(acceptor: TlsAcceptor) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("address");
        let (push, mut pushed) = mpsc::unbounded_channel();
        let (seen, close) = (Seen::default(), Arc::new(Notify::new()));
        let (messages, closing) = (Arc::clone(&seen), Arc::clone(&close));
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                tokio::select! {
                    () = serve(stream, &acceptor, &messages, &mut pushed) => {}
                    () = closing.notified() => {}
                }
            }
        });
        Self {
            addr,
            seen,
            push,
            close,
        }
    }

    fn line(&self) -> SipLine {
        let mut line = plain_line();
        line.domain = self.addr.ip().to_string();
        line.sip_server = line.domain.clone();
        line.port = NonZeroU16::new(self.addr.port());
        line.username = String::from("alice");
        line.auth_id = String::from(AUTH_ID);
        line.password = String::from(PASSWORD);
        line.transport = Transport::Wss;
        line.ws_path = String::from(PATH);
        line.srtp = SrtpMode::Disabled;
        line
    }

    fn all(&self, start: &str) -> Vec<String> {
        let seen = self.seen.lock().expect("seen");
        let found = seen.iter().filter(|message| message.starts_with(start));
        found.cloned().collect()
    }

    async fn first(&self, start: &str) -> String {
        let found = async {
            loop {
                if let Some(message) = self.all(start).into_iter().next() {
                    return message;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        };
        let found = tokio::time::timeout(WAIT, found).await;
        found.unwrap_or_else(|_| panic!("no {start}"))
    }
}

/// The handshake of a server that knows one path.
pub(super) struct Greeting;

impl Callback for Greeting {
    fn on_request(
        self,
        request: &Request,
        mut response: Response,
    ) -> Result<Response, ErrorResponse> {
        if request.uri().path() != PATH {
            let mut refusal = ErrorResponse::new(None);
            *refusal.status_mut() = StatusCode::NOT_FOUND;
            return Err(refusal);
        }
        let protocol = request.headers()[PROTOCOL].clone();
        assert_eq!(protocol, "sip");
        response.headers_mut().insert(PROTOCOL, protocol);
        Ok(response)
    }
}

/// Serves one connection until it ends.
async fn serve(
    stream: TcpStream,
    acceptor: &TlsAcceptor,
    seen: &Seen,
    pushed: &mut mpsc::UnboundedReceiver<String>,
) {
    let Ok(tls) = acceptor.accept(stream).await else {
        return;
    };
    let Ok(mut socket) = accept_hdr_async(tls, Greeting).await else {
        return;
    };
    loop {
        let out = tokio::select! {
            Some(message) = pushed.recv() => Some(message),
            message = socket.next() => match message {
                Some(Ok(Message::Text(text))) => {
                    seen.lock().expect("seen").push(text.to_string());
                    answer(&text)
                }
                Some(Ok(_)) => None,
                Some(Err(_)) | None => return,
            }
        };
        if let Some(out) = out
            && socket.send(Message::Text(out.into())).await.is_err()
        {
            return;
        }
    }
}

fn answer(message: &str) -> Option<String> {
    // Asterisk names an address there that a WebSocket phone cannot reach.
    let contact = "Contact: <sip:200@192.0.2.1:5060;transport=ws>\r\n";
    let ok = |extra, body: &str| respond(message, 200, "OK", Some("ws"), extra, body);
    match message.split_whitespace().next()? {
        "REGISTER" => reply(message, PASSWORD),
        "INVITE" => Some(ok(contact, &answer_sdp(9))),
        "BYE" => Some(ok("", "")),
        "SUBSCRIBE" => Some(respond(message, 489, "Bad Event", Some("ws"), "", "")),
        _ => None,
    }
}

/// The state the line ends up in.
async fn outcome(events: &mut mpsc::UnboundedReceiver<SipEvent>) -> RegistrationState {
    let state = async {
        loop {
            if let SipEvent::Registration { state, .. } = events.recv().await.expect("events open")
                && state != RegistrationState::Registering
            {
                return state;
            }
        }
    };
    tokio::time::timeout(WAIT, state).await.expect("an outcome")
}

#[tokio::test]
async fn calls_go_both_ways_over_the_websocket_of_the_line() {
    let ca = test_ca();
    let pbx = WssPbx::start(tls_acceptor(&ca)).await;
    let (mut engine, mut events) = client(&ca.pem);
    engine.register(&pbx.line()).expect("queued");
    assert_eq!(outcome(&mut events).await, RegistrationState::Registered);
    let register = pbx.first("REGISTER ").await;
    let via = header(&register, "Via").expect("Via");
    assert!(via.starts_with("SIP/2.0/WSS "), "{via}");
    let contact = header(&register, "Contact").expect("Contact").to_owned();
    let lower = contact.to_lowercase();
    assert!(lower.contains(";transport=ws>"), "{contact}");

    let id = engine.dial(&pbx.line(), "200", audio()).expect("queued");
    while next_call(&mut events).await != (id, CallEvent::Answered) {}
    pbx.first("ACK ").await;
    engine.hangup(id).expect("queued");
    pbx.first("BYE ").await;
    while next_call(&mut events).await != (id, CallEvent::Ended(CallEnd::LocalHangup)) {}

    let uri = contact.trim_start_matches('<').split('>').next();
    let (uri, sdp) = (uri.expect("URI"), answer_sdp(9));
    let invite = format!(
        "INVITE {uri} SIP/2.0\r\n\
Via: SIP/2.0/WSS {addr};branch=z9hG4bKwsin\r\n\
From: <sip:300@{addr}>;tag=caller\r\n\
To: <sip:alice@{addr}>\r\n\
Call-ID: ws-in\r\n\
CSeq: 1 INVITE\r\n\
Max-Forwards: 70\r\n\
Contact: <sip:300@192.0.2.1:5060;transport=ws>\r\n\
Content-Type: application/sdp\r\n\
Content-Length: {length}\r\n\r\n{sdp}",
        addr = pbx.addr,
        length = sdp.len(),
    );
    pbx.push.send(invite).expect("open");
    let (_, event) = next_call(&mut events).await;
    assert!(matches!(event, CallEvent::Incoming { .. }), "{event:?}");
    pbx.first("SIP/2.0 180").await;
}

#[tokio::test]
async fn a_closed_websocket_is_opened_again() {
    let ca = test_ca();
    let pbx = WssPbx::start(tls_acceptor(&ca)).await;
    let (mut engine, mut events) = client(&ca.pem);
    engine.register(&pbx.line()).expect("queued");
    assert_eq!(outcome(&mut events).await, RegistrationState::Registered);
    let before = pbx.all("REGISTER ").len();
    pbx.close.notify_one();
    assert_eq!(outcome(&mut events).await, RegistrationState::Registered);
    assert!(pbx.all("REGISTER ").len() > before);
}

#[tokio::test]
async fn a_server_nobody_vouches_for_learns_nothing() {
    let (ours, theirs) = (test_ca(), test_ca());
    let pbx = WssPbx::start(tls_acceptor(&theirs)).await;
    let (mut engine, mut events) = client(&ours.pem);
    engine.register(&pbx.line()).expect("queued");
    let outcome = outcome(&mut events).await;
    assert!(
        matches!(&outcome, RegistrationState::Failed { reason } if reason.contains("certificate")),
        "{outcome:?}"
    );
    assert!(pbx.seen.lock().expect("seen").is_empty());
}

#[tokio::test]
async fn a_pinned_certificate_counts_for_websockets_too() {
    let ca = test_ca();
    let (acceptor, pin) = tls_acceptor_with_pin(&ca);
    let pbx = WssPbx::start(acceptor).await;
    let (mut engine, mut events) = client_with_pins(&ca.pem, vec![pin]);
    engine.register(&pbx.line()).expect("queued");
    assert_eq!(outcome(&mut events).await, RegistrationState::Registered);

    let pbx = WssPbx::start(tls_acceptor(&ca)).await;
    let wrong = format!("sha256/{}=", "A".repeat(43));
    let (mut engine, mut events) = client_with_pins(&ca.pem, vec![wrong]);
    engine.register(&pbx.line()).expect("queued");
    let outcome = outcome(&mut events).await;
    assert!(matches!(outcome, RegistrationState::Failed { .. }));
    assert!(pbx.seen.lock().expect("seen").is_empty());
}

#[tokio::test]
async fn a_wrong_path_is_named_as_the_reason() {
    let ca = test_ca();
    let pbx = WssPbx::start(tls_acceptor(&ca)).await;
    let mut line = pbx.line();
    line.ws_path = String::from("/ws");
    let (mut engine, mut events) = client(&ca.pem);
    engine.register(&line).expect("queued");
    let outcome = outcome(&mut events).await;
    assert!(
        matches!(&outcome, RegistrationState::Failed { reason } if reason.contains("404")),
        "{outcome:?}"
    );
}
