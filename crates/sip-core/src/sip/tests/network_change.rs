//! A network change during a call, on the wire: the line registers again and its calls tell the
//! far end the new address.

use std::net::SocketAddr;
use std::num::NonZeroU16;
use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::UnboundedReceiver;

use super::call::state::{dial_answered, reinvites};
use super::fakes::uas::{
    Answer, Uas, answer_sdp, audio, line_for, next_call, registered, registered_as, respond,
};
use super::{Commands, PASSWORD, SipClient, WAIT, client, header, reply};
use crate::{CallEnd, CallEvent, RegistrationState, SipCommand, SipEvent, Transport};

const OLD: &str = "198.51.100.7";
const NEW: &str = "203.0.113.9";

fn contact(message: &str) -> &str {
    header(message, "Contact").expect("contact")
}

/// A registered line with a running call; the PBX sees the engine at `OLD`.
async fn in_a_call(answer: Answer) -> (Uas, SipClient, UnboundedReceiver<SipEvent>, u64) {
    let uas = Uas::start(answer).await;
    uas.sees_engine_at(OLD);
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;
    let id = dial_answered(&uas, &mut engine, &mut events).await;
    assert!(contact(&uas.requests("INVITE")[0]).contains(OLD));
    (uas, engine, events, id)
}

#[tokio::test]
async fn a_running_call_tells_the_far_end_its_new_address_and_keeps_it() {
    let (uas, mut engine, mut events, id) = in_a_call(Answer::Accept).await;

    uas.sees_engine_at(NEW);
    engine.send(SipCommand::NetworkChanged).expect("queued");
    uas.until("the move", |u| reinvites(u).len() == 1).await;
    let moved = reinvites(&uas).remove(0);
    assert!(contact(&moved).contains(NEW), "{moved}");
    assert_eq!(moved.matches("Contact:").count(), 1, "{moved}");
    assert!(moved.contains("a=sendrecv"), "the call is not put on hold");

    // A later request must not send the far end back to the old address.
    let hold = SipCommand::SetHold {
        call_id: id,
        held: true,
    };
    engine.send(hold).expect("queued");
    uas.until("hold", |u| reinvites(u).len() == 2).await;
    let held = reinvites(&uas).remove(1);
    assert!(contact(&held).contains(NEW), "{held}");
    assert!(held.contains("a=sendonly"), "{held}");

    engine.hangup(id).expect("queued");
    while next_call(&mut events).await != (id, CallEvent::Ended(CallEnd::LocalHangup)) {}
}

#[tokio::test]
async fn a_call_whose_address_did_not_change_is_left_alone() {
    let (uas, mut engine, mut events, id) = in_a_call(Answer::Accept).await;
    let registers = uas.requests("REGISTER").len();
    engine.send(SipCommand::NetworkChanged).expect("queued");
    uas.until("a new REGISTER", |u| {
        u.requests("REGISTER").len() >= registers + 2
    })
    .await;
    // The hold comes after the check, so a needless re-INVITE would be seen before it.
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let hold = SipCommand::SetHold {
        call_id: id,
        held: true,
    };
    engine.send(hold).expect("queued");
    uas.until("hold", |u| !reinvites(u).is_empty()).await;
    assert!(reinvites(&uas)[0].contains("a=sendonly"));
    engine.hangup(id).expect("queued");
    while next_call(&mut events).await != (id, CallEvent::Ended(CallEnd::LocalHangup)) {}
}

#[tokio::test]
async fn a_move_while_the_call_still_rings_is_told_once_it_is_answered() {
    let uas = Uas::start(Answer::AcceptAfterRinging).await;
    uas.sees_engine_at(OLD);
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;
    let id = engine
        .dial(&line_for(&uas), "200", audio())
        .expect("queued");
    while next_call(&mut events).await != (id, CallEvent::Ringing) {}
    uas.sees_engine_at(NEW);
    engine.send(SipCommand::NetworkChanged).expect("queued");
    uas.until("the move", |u| !reinvites(u).is_empty()).await;
    assert!(contact(&reinvites(&uas)[0]).contains(NEW));
}

type Seen = Arc<Mutex<Vec<(usize, String)>>>;

/// Takes one whole SIP message, body included, out of `buffer`.
pub(super) fn next_message(buffer: &mut Vec<u8>) -> Option<String> {
    let head = buffer.windows(4).position(|w| w == b"\r\n\r\n")? + 4;
    let text = String::from_utf8_lossy(&buffer[..head]).into_owned();
    let body: usize = header(&text, "Content-Length").map_or(0, |v| v.parse().expect("length"));
    (buffer.len() >= head + body).then(|| {
        let message: Vec<u8> = buffer.drain(..head + body).collect();
        String::from_utf8_lossy(&message).trim_start().to_owned()
    })
}

/// One TCP connection to a PBX that accepts every call.
async fn serve(mut stream: TcpStream, number: usize, pbx: SocketAddr, seen: Seen) {
    let (mut buffer, mut chunk) = (Vec::new(), [0u8; 4096]);
    while let Ok(n @ 1..) = stream.read(&mut chunk).await {
        buffer.extend_from_slice(&chunk[..n]);
        while let Some(message) = next_message(&mut buffer) {
            let contact = format!("Contact: <sip:200@{pbx};transport=tcp>\r\n");
            let answer = match message.split_whitespace().next() {
                Some("REGISTER") => reply(&message, PASSWORD),
                Some("INVITE") => {
                    let sdp = answer_sdp(9);
                    Some(respond(&message, 200, "OK", Some("tcp"), &contact, &sdp))
                }
                Some("BYE") => Some(respond(&message, 200, "OK", None, "", "")),
                _ => None,
            };
            seen.lock().expect("seen").push((number, message));
            if let Some(answer) = answer
                && stream.write_all(answer.as_bytes()).await.is_err()
            {
                return;
            }
        }
    }
}

#[tokio::test]
async fn a_tcp_call_moves_to_the_new_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let pbx = listener.local_addr().expect("addr");
    let seen = Seen::default();
    let shared = Arc::clone(&seen);
    tokio::spawn(async move {
        for number in 0.. {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(serve(stream, number, pbx, Arc::clone(&shared)));
        }
    });
    let on = |method: &str| -> Vec<(usize, String)> {
        let seen = seen.lock().expect("seen");
        let wanted = |(_, m): &&(usize, String)| m.starts_with(method);
        seen.iter().filter(wanted).cloned().collect()
    };
    let until = async |method: &str, count: usize| {
        let arrived = async {
            while on(method).len() < count {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        };
        let arrived = tokio::time::timeout(WAIT, arrived).await;
        arrived.unwrap_or_else(|_| panic!("no {method}: {:?}", on("")));
    };

    let uas = Uas::start(Answer::Accept).await;
    let mut line = line_for(&uas);
    line.transport = Transport::Tcp;
    line.port = NonZeroU16::new(pbx.port());
    let (mut engine, mut events) = client("");
    registered_as(&line, &mut engine, &mut events).await;
    let id = engine.dial(&line, "200", audio()).expect("queued");
    while next_call(&mut events).await != (id, CallEvent::Answered) {}

    engine.send(SipCommand::NetworkChanged).expect("queued");
    until("INVITE", 2).await;
    engine.hangup(id).expect("queued");
    until("BYE", 1).await;

    let (invites, byes) = (on("INVITE"), on("BYE"));
    assert_eq!(invites[0].0, 0);
    assert_ne!(invites[1].0, 0, "the move goes over a new connection");
    assert_ne!(byes[0].0, 0, "and so does the BYE");
    assert_ne!(contact(&invites[0].1), contact(&invites[1].1));
}

/// The PBX throws the line's address away with the connection, so the line has to register again
/// at once and not at the next refresh.
#[tokio::test]
async fn a_line_registers_again_when_the_pbx_closes_its_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let pbx = listener.local_addr().expect("addr");
    let seen = Seen::default();
    let shared = Arc::clone(&seen);
    let (close, closed) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        let (first, _) = listener.accept().await.expect("first connection");
        tokio::select! {
            () = serve(first, 0, pbx, Arc::clone(&shared)) => {}
            _ = closed => {}
        }
        for number in 1.. {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(serve(stream, number, pbx, Arc::clone(&shared)));
        }
    });
    let uas = Uas::start(Answer::Accept).await;
    let mut line = line_for(&uas);
    line.transport = Transport::Tcp;
    line.port = NonZeroU16::new(pbx.port());
    let (mut engine, mut events) = client("");
    registered_as(&line, &mut engine, &mut events).await;

    close
        .send(())
        .expect("the first connection is still served");
    super::wait_for(&mut events, |s| matches!(s, RegistrationState::Registering)).await;
    super::wait_for(&mut events, |s| matches!(s, RegistrationState::Registered)).await;
    let seen = seen.lock().expect("seen");
    let registers = |n| {
        seen.iter()
            .any(|(number, m)| *number == n && m.starts_with("REGISTER"))
    };
    assert!(registers(0) && registers(1), "{seen:?}");
}

/// A UDP socket is open on every address of the device; the one that the PBX sees counts. The library
/// names the one it found when it started, also in requests of a running call.
#[tokio::test]
async fn requests_over_udp_name_the_address_they_come_from() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;
    let id = dial_answered(&uas, &mut engine, &mut events).await;
    engine.send(SipCommand::NetworkChanged).expect("queued");
    uas.until("SUBSCRIBE", |u| !u.requests("SUBSCRIBE").is_empty())
        .await;
    engine.hangup(id).expect("queued");
    uas.until("BYE", |u| !u.requests("BYE").is_empty()).await;
    let engine_at = uas.engine.lock().expect("engine").expect("an address");
    for method in ["REGISTER", "INVITE", "ACK", "SUBSCRIBE", "BYE"] {
        for request in uas.requests(method) {
            let via = header(&request, "Via").expect("Via");
            let sender = format!("SIP/2.0/UDP {engine_at};");
            assert!(via.starts_with(&sender), "{request}");
            assert!(via.contains(";rport") && !via.contains(";alias"), "{via}");
        }
    }
}

/// A PBX that restarts twice: the line notices each time that its connection is gone.
#[tokio::test]
async fn a_line_registers_again_after_every_restart_of_the_pbx() {
    let mut listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let pbx = listener.local_addr().expect("addr");
    let uas = Uas::start(Answer::Accept).await;
    let mut line = line_for(&uas);
    line.transport = Transport::Tcp;
    line.port = NonZeroU16::new(pbx.port());
    let (mut engine, mut events) = client("");
    engine.register(&line).expect("queued");
    for _ in 0..3 {
        let seen = Seen::default();
        let shared = Arc::clone(&seen);
        let running = tokio::spawn(async move {
            let mut connections = tokio::task::JoinSet::new();
            while let Ok((stream, _)) = listener.accept().await {
                connections.spawn(serve(stream, 0, pbx, Arc::clone(&shared)));
            }
        });
        let registered = async {
            while !seen
                .lock()
                .expect("seen")
                .iter()
                .any(|(_, m)| m.starts_with("REGISTER"))
            {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        };
        let registered = tokio::time::timeout(2 * WAIT, registered).await;
        registered.expect("the line registers with the PBX that is back");
        super::wait_for(&mut events, |s| matches!(s, RegistrationState::Registered)).await;
        // Everything the PBX had open closes with it.
        running.abort();
        super::wait_for(&mut events, |s| *s != RegistrationState::Registered).await;
        tokio::time::sleep(std::time::Duration::from_millis(1_300)).await;
        listener = TcpListener::bind(pbx).await.expect("the same port");
    }
}
