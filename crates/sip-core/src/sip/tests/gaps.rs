//! Targeted gap tests for `sip-core`:
//! - audio device error while answering an incoming call
//! - MWI subscription terminates when its line unregisters
//! - PBX rejects re-INVITE after a network change
//! - blind call transfer over TLS
//! - re-INVITE collision (491 Request Pending)

use std::net::SocketAddr;
use std::num::NonZeroU16;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::mpsc::UnboundedReceiver;
use tokio_rustls::TlsAcceptor;

use super::call::state::{dial_answered, reinvites};
use super::fakes::uas::{
    Answer, Uas, answer_sdp, applied, audio, line_for, next_call, registered, respond,
};
use super::{
    Commands, LINE_ID, PASSWORD, SipClient, TEST_MEDIA_TIMEOUT, TEST_REQUEST_TIMEOUT,
    TEST_SESSION_TIMER_SECS, UNREGISTER_WAIT, WAIT, client, header, reply, test_ca, tls_acceptor,
};
use crate::error::SipError;
use crate::media::audio::device::Devices;
use crate::{
    AudioBackend, CallEnd, CallEvent, DeviceNames, EngineConfig, RegistrationState, SipCommand,
    SipEvent, TlsTrust, Transport,
};

pub(super) fn client_with_audio(
    audio_backend: AudioBackend,
) -> (SipClient, UnboundedReceiver<SipEvent>) {
    SipClient::start(EngineConfig {
        unregister_timeout: UNREGISTER_WAIT,
        server_check_interval: Duration::ZERO,
        watch_network: true,
        notify_wait: super::WAIT,
        media_timeout: TEST_MEDIA_TIMEOUT,
        session_timer_secs: TEST_SESSION_TIMER_SECS,
        request_timeout: TEST_REQUEST_TIMEOUT,
        max_calls: 8,
        max_conference_calls: 3,
        tls_trust: TlsTrust::Pem(Vec::new()),
        tls_spki_pins: Vec::new(),
        tls_client_identity: None,
        audio: audio_backend,
        manage_audio: true,
        network: crate::NetworkBackend::System,
    })
    .expect("engine starts")
}

async fn until(what: &str, mut ready: impl FnMut() -> bool) {
    tokio::time::timeout(WAIT, async {
        while !ready() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

#[tokio::test]
async fn audio_device_failure_on_answer_rejects_incoming_call() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client_with_audio(AudioBackend::Failing);
    registered(&uas, &mut engine, &mut events).await;

    let _ = uas.invite_engine("audio-fail-1").await;

    let (incoming_id, event) = next_call(&mut events).await;
    assert!(
        matches!(event, CallEvent::Incoming { .. }),
        "expected Incoming, got {event:?}"
    );
    assert!(
        engine
            .send(SipCommand::Answer {
                call_id: incoming_id,
                audio: audio(),
            })
            .is_ok()
    );

    let (ended_id, end_event) = loop {
        let ev = next_call(&mut events).await;
        if matches!(ev.1, CallEvent::Ended(_)) {
            break ev;
        }
    };
    assert_eq!(ended_id, incoming_id);
    assert!(
        matches!(end_event, CallEvent::Ended(CallEnd::Failed(ref msg)) if msg.contains("simulated audio failure")),
        "expected Failed(simulated audio failure), got {end_event:?}"
    );
}

#[tokio::test]
async fn a_switch_to_devices_that_do_not_open_is_reported_and_the_call_goes_on() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client_with_audio(AudioBackend::Stub {
        open: |choice, _, _| match choice.microphone.as_str() {
            "broken" => Err(SipError::Audio(String::from("the device is busy"))),
            _ => Ok(Devices::silent()),
        },
        names: |_, _, _| Some(DeviceNames::default()),
        keeps_loudspeaker: || true,
    });
    let id = engine
        .dial(&line_for(&uas), "200", audio())
        .expect("queued");
    while next_call(&mut events).await.1 != CallEvent::Answered {}

    let mut audio = audio();
    audio.microphone = String::from("broken");
    engine
        .send(SipCommand::StartAudio { call_id: id, audio })
        .expect("queued");
    let notice = loop {
        match next_call(&mut events).await.1 {
            CallEvent::Notice(notice) => break notice,
            CallEvent::Ended(end) => panic!("the call ended: {end:?}"),
            _ => {}
        }
    };
    assert!(notice.contains("the device is busy"), "{notice}");

    engine.hangup(id).expect("queued");
    while next_call(&mut events).await.1 != CallEvent::Ended(CallEnd::LocalHangup) {}
}

#[tokio::test]
async fn mwi_subscription_ends_when_line_unregisters() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;

    until("initial MWI SUBSCRIBE", || {
        uas.requests("SUBSCRIBE").iter().any(|r| {
            header(r, "Event") == Some("message-summary") && header(r, "Expires") != Some("0")
        })
    })
    .await;

    engine
        .send(SipCommand::Unregister { line_id: LINE_ID })
        .expect("queued");

    until("MWI unsubscribe (Expires: 0)", || {
        uas.requests("SUBSCRIBE").iter().any(|r| {
            header(r, "Event") == Some("message-summary") && header(r, "Expires") == Some("0")
        })
    })
    .await;

    tokio::time::timeout(WAIT, async {
        while !matches!(
            events.recv().await,
            Some(SipEvent::Registration {
                line_id: LINE_ID,
                state: RegistrationState::Unregistered,
            })
        ) {}
    })
    .await
    .expect("line unregistered");
}

#[tokio::test]
async fn rejected_reinvite_after_network_change_emits_notice_and_keeps_call_alive() {
    let uas = Uas::start(Answer::Accept).await;
    uas.sees_engine_at("198.51.100.1");
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;
    let id = dial_answered(&uas, &mut engine, &mut events).await;

    // Make the next re-INVITE fail with 488 Not Acceptable Here.
    uas.reject_next_reinvite(488, "Not Acceptable Here");
    uas.sees_engine_at("203.0.113.2");
    engine.send(SipCommand::NetworkChanged).expect("queued");

    uas.until("move re-INVITE", |u| !reinvites(u).is_empty())
        .await;
    let notice = tokio::time::timeout(WAIT, async {
        loop {
            if let (cid, CallEvent::Notice(msg)) = next_call(&mut events).await
                && cid == id
            {
                return msg;
            }
        }
    })
    .await
    .expect("expected Notice after rejected re-INVITE");
    assert!(notice.contains("488"), "expected 488 in notice: {notice}");

    // The call is still running and can be hung up cleanly.
    engine.hangup(id).expect("queued");
    while next_call(&mut events).await != (id, CallEvent::Ended(CallEnd::LocalHangup)) {}
}

#[tokio::test]
async fn a_refused_hold_emits_a_notice_and_keeps_the_call_alive() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;
    let id = dial_answered(&uas, &mut engine, &mut events).await;

    uas.reject_next_reinvite(488, "Not Acceptable Here");
    engine
        .send(SipCommand::SetHold {
            call_id: id,
            held: true,
        })
        .expect("queued");

    uas.until("hold re-INVITE", |u| !reinvites(u).is_empty())
        .await;
    let notice = tokio::time::timeout(WAIT, async {
        loop {
            if let (cid, CallEvent::Notice(msg)) = next_call(&mut events).await
                && cid == id
            {
                return msg;
            }
        }
    })
    .await
    .expect("a notice");
    assert!(notice.contains("488"), "{notice}");

    engine.hangup(id).expect("queued");
    while next_call(&mut events).await != (id, CallEvent::Ended(CallEnd::LocalHangup)) {}
}

fn next_tcp_message(buffer: &mut Vec<u8>) -> Option<String> {
    let head = buffer.windows(4).position(|w| w == b"\r\n\r\n")? + 4;
    let text = String::from_utf8_lossy(&buffer[..head]).into_owned();
    let body: usize = header(&text, "Content-Length").map_or(0, |v| v.parse().expect("length"));
    (buffer.len() >= head + body).then(|| {
        let message: Vec<u8> = buffer.drain(..head + body).collect();
        String::from_utf8_lossy(&message).trim_start().to_owned()
    })
}

async fn serve_tls_transfer(
    stream: tokio::net::TcpStream,
    acceptor: TlsAcceptor,
    pbx: SocketAddr,
    seen: Arc<Mutex<Vec<String>>>,
) {
    let Ok(mut tls) = acceptor.accept(stream).await else {
        return;
    };
    let (mut buffer, mut chunk) = (Vec::new(), [0u8; 4096]);
    while let Ok(n @ 1..) = tls.read(&mut chunk).await {
        buffer.extend_from_slice(&chunk[..n]);
        while let Some(msg) = next_tcp_message(&mut buffer) {
            seen.lock().expect("seen").push(msg.clone());
            let method = msg.split_whitespace().next().unwrap_or_default();
            let contact = format!("Contact: <sip:200@{pbx};transport=tls>\r\n");
            let response = match method {
                "REGISTER" => reply(&msg, PASSWORD),
                "INVITE" => {
                    let sdp = answer_sdp(9);
                    Some(respond(&msg, 200, "OK", Some("tls"), &contact, &sdp))
                }
                "REFER" => Some(respond(&msg, 202, "Accepted", Some("tls"), "", "")),
                "BYE" => Some(respond(&msg, 200, "OK", Some("tls"), "", "")),
                _ => None,
            };
            if let Some(resp) = response
                && tls.write_all(resp.as_bytes()).await.is_err()
            {
                return;
            }
            if method == "REFER" {
                let from = header(&msg, "To").unwrap_or_default();
                let to = header(&msg, "From").unwrap_or_default();
                let call_id = header(&msg, "Call-ID").unwrap_or_default();
                let frag = "SIP/2.0 200 OK\r\n";
                let notify = format!(
                    "NOTIFY sip:alice@{pbx};transport=tls SIP/2.0\r\n\
Via: SIP/2.0/TLS {pbx};branch=z9hG4bKtlstransfer\r\n\
From: {from}\r\n\
To: {to}\r\n\
Call-ID: {call_id}\r\n\
CSeq: 20 NOTIFY\r\n\
Max-Forwards: 70\r\n\
Event: refer\r\n\
Subscription-State: terminated;reason=noresource\r\n\
Content-Type: message/sipfrag;version=2.0\r\n\
Content-Length: {}\r\n\r\n{frag}",
                    frag.len()
                );
                let _ = tls.write_all(notify.as_bytes()).await;
            }
        }
    }
}

#[tokio::test]
async fn blind_transfer_over_tls_sends_refer_and_ends_on_200_sipfrag() {
    let ca = test_ca();
    let acceptor = tls_acceptor(&ca);
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let pbx = listener.local_addr().expect("addr");
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let shared = Arc::clone(&seen);
    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(serve_tls_transfer(
                stream,
                acceptor.clone(),
                pbx,
                Arc::clone(&shared),
            ));
        }
    });

    let dummy = Uas::start(Answer::Accept).await;
    let mut line = line_for(&dummy);
    line.transport = Transport::Tls;
    line.port = NonZeroU16::new(pbx.port());

    let (mut engine, mut events) = client(&ca.pem);
    engine.register(&line).expect("queued");
    tokio::time::timeout(WAIT, async {
        while !matches!(
            events.recv().await,
            Some(SipEvent::Registration {
                line_id: LINE_ID,
                state: RegistrationState::Registered,
            })
        ) {}
    })
    .await
    .expect("TLS registered");

    let id = engine.dial(&line, "200", audio()).expect("queued");
    while next_call(&mut events).await != (id, CallEvent::Answered) {}

    engine
        .send(SipCommand::Transfer {
            call_id: id,
            target: String::from("305"),
        })
        .expect("queued");

    until("REFER over TLS", || {
        seen.lock()
            .expect("seen")
            .iter()
            .any(|m| m.starts_with("REFER "))
    })
    .await;
    let refer = seen
        .lock()
        .expect("seen")
        .iter()
        .find(|m| m.starts_with("REFER "))
        .cloned()
        .expect("REFER");
    assert!(
        header(&refer, "Refer-To")
            .unwrap_or_default()
            .contains("sip:305@"),
        "{refer}"
    );
    let ended = tokio::time::timeout(WAIT, async {
        loop {
            let ev = next_call(&mut events).await;
            if ev == (id, CallEvent::Ended(CallEnd::LocalHangup)) {
                return;
            }
        }
    })
    .await;
    assert!(
        ended.is_ok(),
        "call should finish cleanly after 200 sipfrag"
    );
}

#[tokio::test]
async fn auto_answer_answers_sole_incoming_call_in_order() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    engine
        .send(SipCommand::SetAutoAnswer {
            audio: Some(audio()),
        })
        .expect("queued");
    registered(&uas, &mut engine, &mut events).await;

    let _ = uas.invite_engine("auto-ans-1").await;

    let (id1, ev1) = next_call(&mut events).await;
    assert!(
        matches!(ev1, CallEvent::Incoming { .. }),
        "UI must receive Incoming first, got {ev1:?}"
    );
    let (id2, _ev2) = tokio::time::timeout(WAIT, async {
        loop {
            let ev = next_call(&mut events).await;
            if matches!(ev.1, CallEvent::Answered) {
                return ev;
            }
        }
    })
    .await
    .expect("auto-answer should answer incoming call");
    assert_eq!(id1, id2);

    engine.hangup(id1).expect("queued");
    while next_call(&mut events).await != (id1, CallEvent::Ended(CallEnd::LocalHangup)) {}
}

#[tokio::test]
async fn auto_answer_skips_second_call_and_respects_none() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    engine
        .send(SipCommand::SetCallWaiting { enabled: true })
        .expect("queued");
    engine
        .send(SipCommand::SetAutoAnswer {
            audio: Some(audio()),
        })
        .expect("queued");
    registered(&uas, &mut engine, &mut events).await;

    let first_id = dial_answered(&uas, &mut engine, &mut events).await;

    // Second incoming call while call 1 is active must NOT auto-answer.
    let _ = uas.invite_engine("auto-ans-second").await;
    let (second_id, ev) = next_call(&mut events).await;
    assert_ne!(second_id, first_id);
    assert!(matches!(ev, CallEvent::Incoming { .. }));
    tokio::time::sleep(Duration::from_millis(200)).await;
    while let Ok(SipEvent::Call { call_id, event }) = events.try_recv() {
        assert!(
            !(call_id == second_id && matches!(event, CallEvent::Answered)),
            "second call must not auto-answer"
        );
    }

    engine
        .send(SipCommand::Reject { call_id: second_id })
        .expect("queued");
    while next_call(&mut events).await != (second_id, CallEvent::Ended(CallEnd::LocalHangup)) {}

    engine.hangup(first_id).expect("queued");
    while next_call(&mut events).await != (first_id, CallEvent::Ended(CallEnd::LocalHangup)) {}

    // Disabling auto-answer with None leaves a sole incoming call ringing.
    engine
        .send(SipCommand::SetAutoAnswer { audio: None })
        .expect("queued");
    applied(&uas, &mut engine, &mut events).await;
    let _ = uas.invite_engine("auto-ans-off").await;
    let (third_id, ev3) = next_call(&mut events).await;
    assert!(matches!(ev3, CallEvent::Incoming { .. }));
    tokio::time::sleep(Duration::from_millis(200)).await;
    while let Ok(SipEvent::Call { call_id, event }) = events.try_recv() {
        assert!(
            !(call_id == third_id && matches!(event, CallEvent::Answered)),
            "disabled auto-answer must not answer"
        );
    }
    engine
        .send(SipCommand::Reject { call_id: third_id })
        .expect("queued");
    while next_call(&mut events).await != (third_id, CallEvent::Ended(CallEnd::LocalHangup)) {}
}
