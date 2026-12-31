//! Calls on the wire: placing them, talking, and hanging up.

use tokio::sync::mpsc::UnboundedReceiver;

use super::fakes::uas::{
    Answer, Uas, V4, V6, answer_sdp_at, audio, line_for, media_ports, next_call, next_call_any,
    registered, respond,
};
use super::{
    AUTH_ID, Commands, LINE_ID, REALM, SipClient, client, client_with_media_timeout,
    client_with_options, header, quoted_param,
};
use crate::{
    CallEnd, CallEvent, Codec, DtmfMode, LineCodec, SipCommand, SipEvent, SipLine, TransferMethod,
};

mod carrier;
mod directed_pickup;
mod dtls;
mod early_media;
mod feature_code;
mod incoming;
mod late_offer;
mod refusals;
mod reliable;
mod session_timer;
mod srtp;
pub(super) mod state;
pub(super) mod statistics;
mod strangers;
mod streams;
mod transfer;
mod turn;
mod unconfirmed;

#[tokio::test]
async fn an_outgoing_call_is_authenticated_answered_carries_audio_and_ends_with_bye() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let id = engine
        .dial(&line_for(&uas), "200", audio())
        .expect("queued");

    assert_eq!(next_call(&mut events).await, (id, CallEvent::Ringing));
    assert_eq!(next_call(&mut events).await, (id, CallEvent::Answered));

    let invites = uas.requests("INVITE");
    assert_eq!(invites.len(), 2, "one challenged, one authorized");
    let invite = &invites[1];
    assert!(invite.starts_with(&format!("INVITE sip:200@{}", uas.addr.ip())));
    assert_eq!(header(invite, "Content-Type"), Some("application/sdp"));
    assert!(invite.contains("m=audio ") && invite.contains("RTP/AVP 8 0 9 111 101 110"));
    assert!(invite.contains("a=rtpmap:101 telephone-event/8000"));
    assert_eq!(
        quoted_param(header(invite, "Authorization").expect("auth"), "username").as_deref(),
        Some(AUTH_ID)
    );
    uas.until("ACK", |u| !u.requests("ACK").is_empty()).await;

    // The far end chose PCMA; the engine sends it as payload type 8.
    assert_eq!(uas.media_packet().await.payload_type, 8);

    engine.hangup(id).expect("queued");
    uas.until("BYE", |u| !u.requests("BYE").is_empty()).await;
    assert_eq!(
        next_call(&mut events).await,
        (id, CallEvent::Ended(CallEnd::LocalHangup))
    );
}

#[tokio::test]
async fn the_agreed_codec_is_reported_right_after_the_answer() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let id = engine
        .dial(&line_for(&uas), "200", audio())
        .expect("queued");
    while next_call_any(&mut events).await != (id, CallEvent::Answered) {}
    let codec = CallEvent::Codec(Codec::Pcma);
    assert_eq!(next_call_any(&mut events).await, (id, codec));
}

#[tokio::test]
async fn dtmf_goes_out_as_telephone_events() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let id = engine
        .dial(&line_for(&uas), "200", audio())
        .expect("queued");
    while next_call(&mut events).await.1 != CallEvent::Answered {}

    engine.send_dtmf(id, '5').expect("queued");
    let mut event = None;
    for _ in 0..200 {
        let p = uas.media_packet().await;
        if p.payload_type == 101 {
            event = Some(p);
            break;
        }
    }
    assert_eq!(event.expect("a telephone-event packet").payload[0], 5);
}

#[tokio::test]
async fn a_busy_far_end_ends_the_call_as_busy() {
    let uas = Uas::start(Answer::Busy).await;
    let (mut engine, mut events) = client("");
    let id = engine
        .dial(&line_for(&uas), "200", audio())
        .expect("queued");
    assert_eq!(next_call(&mut events).await, (id, CallEvent::Ringing));
    assert_eq!(
        next_call(&mut events).await,
        (id, CallEvent::Ended(CallEnd::Busy))
    );
}

#[tokio::test]
async fn hanging_up_while_it_rings_sends_cancel() {
    let uas = Uas::start(Answer::RingForever).await;
    let (mut engine, mut events) = client("");
    let id = engine
        .dial(&line_for(&uas), "200", audio())
        .expect("queued");
    assert_eq!(next_call(&mut events).await, (id, CallEvent::Ringing));

    engine.hangup(id).expect("queued");
    uas.until("CANCEL", |u| !u.requests("CANCEL").is_empty())
        .await;
    assert_eq!(
        next_call(&mut events).await,
        (id, CallEvent::Ended(CallEnd::LocalHangup))
    );
}

#[tokio::test]
async fn the_far_end_hanging_up_ends_the_call() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let id = engine
        .dial(&line_for(&uas), "200", audio())
        .expect("queued");
    while next_call(&mut events).await.1 != CallEvent::Answered {}

    let invite = uas.requests("INVITE").pop().expect("invite");
    let ok = respond(
        &invite,
        200,
        "OK",
        Some("uas1"),
        &format!("Contact: <sip:200@{}>\r\n", uas.addr),
        "",
    );
    uas.send_in_dialog("BYE", &ok, true).await;
    assert_eq!(
        next_call(&mut events).await,
        (id, CallEvent::Ended(CallEnd::RemoteHangup))
    );
}

#[tokio::test]
async fn a_number_that_cannot_be_dialled_is_refused_before_any_traffic() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let id = engine
        .dial(&line_for(&uas), "20 0;x", audio())
        .expect("queued");
    let (call_id, event) = next_call(&mut events).await;
    assert_eq!(call_id, id);
    assert!(matches!(event, CallEvent::Ended(CallEnd::Failed(_))));
    assert!(uas.requests("INVITE").is_empty());
}

async fn answered_call(line: SipLine, uas: &Uas) -> (SipClient, UnboundedReceiver<SipEvent>, u64) {
    let (mut engine, mut events) = client("");
    let id = engine.dial(&line, "200", audio()).expect("queued");
    while next_call(&mut events).await.1 != CallEvent::Answered {}
    uas.until("ACK", |u| !u.requests("ACK").is_empty()).await;
    (engine, events, id)
}

#[tokio::test]
async fn sip_info_lines_send_digits_as_info_requests() {
    let uas = Uas::start(Answer::Accept).await;
    let mut line = line_for(&uas);
    line.dtmf = DtmfMode::SipInfo;
    let (mut engine, _events, id) = answered_call(line, &uas).await;

    engine.send_dtmf(id, '7').expect("queued");
    uas.until("INFO", |u| !u.requests("INFO").is_empty()).await;
    let info = uas.requests("INFO").remove(0);
    assert_eq!(
        header(&info, "Content-Type"),
        Some("application/dtmf-relay")
    );
    assert!(info.contains("Signal=7"));
}

#[tokio::test]
async fn inband_lines_send_digits_as_audio_not_events() {
    let uas = Uas::start(Answer::Accept).await;
    let mut line = line_for(&uas);
    line.dtmf = DtmfMode::Inband;
    let (mut engine, _events, id) = answered_call(line, &uas).await;

    engine.send_dtmf(id, '1').expect("queued");
    let mut loud = false;
    for _ in 0..30 {
        let p = uas.media_packet().await;
        assert_ne!(p.payload_type, 101, "no telephone-event packets");
        // PCMA silence encodes to 0xd5/0x55; a tone does not.
        loud |= p.payload.iter().any(|b| *b != 0xd5 && *b != 0x55);
    }
    assert!(loud, "a tone was sent");
}

/// What `7` becomes on an `Auto` line whose call was answered like this: the payload type of an event,
/// or a loud tone, and how many INFOs were sent before that.
async fn seven_on_auto(answer: Answer) -> (Option<u8>, bool, usize) {
    let uas = Uas::start(answer).await;
    let mut line = line_for(&uas);
    line.dtmf = DtmfMode::Auto;
    let (mut engine, _events, id) = answered_call(line, &uas).await;
    engine.send_dtmf(id, '7').expect("queued");
    let (mut event, mut loud) = (None, false);
    for _ in 0..30 {
        let packet = uas.media_packet().await;
        match packet.payload_type {
            8 => loud |= packet.payload.iter().any(|b| *b != 0xd5 && *b != 0x55),
            other => event = Some(other),
        }
    }
    (event, loud, uas.requests("INFO").len())
}

#[tokio::test]
async fn auto_sends_digits_the_way_the_far_end_takes_them() {
    let without_events = |info| seven_on_auto(Answer::AcceptWithoutEvents { info });
    let ways = tokio::join!(
        seven_on_auto(Answer::Accept),
        without_events(Some(200)),
        without_events(Some(415)),
        without_events(None),
    );
    assert_eq!(ways.0, (Some(101), false, 0), "RTP events first");
    assert_eq!(ways.1, (None, false, 1), "then INFO");
    assert_eq!(ways.2, (None, true, 1), "INFO, but not for digits");
    assert_eq!(ways.3, (None, true, 0), "nothing but tones is left");
}

#[tokio::test]
async fn the_codecs_a_line_enables_are_offered_in_its_order() {
    let uas = Uas::start(Answer::Accept).await;
    let mut line = line_for(&uas);
    line.codecs = [
        (Codec::G722, true),
        (Codec::Pcmu, false),
        (Codec::Pcma, true),
    ]
    .map(|(codec, enabled)| LineCodec { codec, enabled })
    .to_vec();
    let (_engine, _events, _) = answered_call(line, &uas).await;
    let invite = uas.requests("INVITE").pop().expect("invite");
    assert!(invite.contains("RTP/AVP 9 8 101\r\n"), "{invite}");
}

#[tokio::test]
async fn a_call_that_goes_silent_is_ended_without_waiting_for_a_bye() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client_with_media_timeout("", std::time::Duration::from_secs(2));
    let id = engine
        .dial(&line_for(&uas), "200", audio())
        .expect("queued");
    while next_call(&mut events).await.1 != CallEvent::Answered {}

    // The fake PBX never sends RTP, as if the network had gone away.
    let (call, event) = next_call(&mut events).await;
    assert_eq!(call, id);
    assert!(
        matches!(event, CallEvent::Ended(CallEnd::Failed(_))),
        "{event:?}"
    );
}

#[tokio::test]
async fn stopping_and_starting_audio_keeps_the_call_running() {
    let uas = Uas::start(Answer::Accept).await;
    let (engine, mut events, id) = answered_call(line_for(&uas), &uas).await;

    engine
        .send(SipCommand::StopAudio { call_id: id })
        .expect("queued");
    engine
        .send(SipCommand::StartAudio {
            call_id: id,
            audio: audio(),
        })
        .expect("queued");
    // The RTP stream is still up after both: a DTMF digit reaches the far end.
    engine
        .send(SipCommand::SendDtmf {
            call_id: id,
            digit: '7',
        })
        .expect("queued");
    let mut event = None;
    for _ in 0..200 {
        let p = uas.media_packet().await;
        if p.payload_type == 101 {
            event = Some(p);
            break;
        }
    }
    assert_eq!(event.expect("a telephone-event packet").payload[0], 7);

    engine
        .send(SipCommand::Hangup { call_id: id })
        .expect("queued");
    uas.until("BYE", |u| !u.requests("BYE").is_empty()).await;
    assert_eq!(
        next_call(&mut events).await,
        (id, CallEvent::Ended(CallEnd::LocalHangup))
    );
}

#[tokio::test]
async fn outgoing_call_sends_prack_for_reliable_183() {
    let uas = Uas::start(Answer::AcceptReliable183).await;
    let (mut engine, mut events) = client("");
    let id = engine
        .dial(&line_for(&uas), "200", audio())
        .expect("queued");
    while next_call(&mut events).await.1 != CallEvent::Answered {}

    uas.until("PRACK with RAck", |u| {
        u.requests("PRACK")
            .iter()
            .any(|r| header(r, "RAck").is_some_and(|v| v.starts_with("1 ")))
    })
    .await;

    engine.hangup(id).expect("queued");
    assert_eq!(
        next_call(&mut events).await,
        (id, CallEvent::Ended(CallEnd::LocalHangup))
    );
}

#[tokio::test]
async fn forked_200_ok_sends_bye_to_extra_branch() {
    let uas = Uas::start(Answer::AcceptForked).await;
    let (mut engine, mut events) = client("");
    let id = engine
        .dial(&line_for(&uas), "200", audio())
        .expect("queued");
    while next_call(&mut events).await.1 != CallEvent::Answered {}

    uas.until("BYE for forked branch uas2", |u| {
        u.requests("BYE")
            .iter()
            .any(|r| header(r, "To").is_some_and(|t| t.contains("tag=uas2")))
    })
    .await;

    engine.hangup(id).expect("queued");
    assert_eq!(
        next_call(&mut events).await,
        (id, CallEvent::Ended(CallEnd::LocalHangup))
    );
}
