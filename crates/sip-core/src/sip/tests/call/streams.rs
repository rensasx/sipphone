//! What the SDP of a call may ask for beside plain talk: other streams, one-way audio, no audio.

use std::time::Duration;

use super::super::fakes::uas::{Answer, Uas, answer_sdp, audio, next_call, registered};
use super::super::{Commands, SipClient, client};
use super::state::dial_answered;
use super::*;
use crate::CallEvent;

/// An incoming call that is up: the INVITE and the 200 to it.
async fn talking(
    uas: &Uas,
    engine: &mut SipClient,
    events: &mut UnboundedReceiver<SipEvent>,
    sdp: &str,
) -> (u64, String, String) {
    registered(uas, engine, events).await;
    let invite = uas.invite_engine_sdp("streams", "", sdp).await;
    let (id, _) = next_call(events).await;
    engine.answer(id, audio()).expect("queued");
    let ok = uas.accepted(1).await;
    uas.acknowledge(&invite, &ok, 1, "").await;
    assert_eq!(next_call(events).await, (id, CallEvent::Answered));
    (id, invite, ok)
}

fn lines<'a>(message: &'a str, start: &str) -> Vec<&'a str> {
    message.lines().filter(|l| l.starts_with(start)).collect()
}

/// Time for the ACK to reach the call: the far end's next INVITE must not overtake it.
pub(super) const ACK_ARRIVES: Duration = Duration::from_millis(100);

/// RFC 3264 sections 6 and 8: also in the offers we make later.
#[tokio::test]
async fn a_video_line_is_refused_in_its_place_and_never_disappears() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let sdp = answer_sdp(uas.rtp_port()) + "m=video 5004 RTP/AVP 96\r\na=inactive\r\n";
    let (id, _, ok) = talking(&uas, &mut engine, &mut events, &sdp).await;
    assert_eq!(lines(&ok, "m=").len(), 2, "{ok}");
    assert_eq!(lines(&ok, "m=")[1], "m=video 0 RTP/AVP 96");
    assert!(ok.contains("a=sendrecv"), "inactive was about the video");

    let hold = SipCommand::SetHold {
        call_id: id,
        held: true,
    };
    engine.send(hold).expect("queued");
    uas.until("our offer", |u| !u.requests("INVITE").is_empty())
        .await;
    let offer = uas.requests("INVITE").pop().expect("our offer");
    assert_eq!(lines(&offer, "m=")[1], "m=video 0 RTP/AVP 96");
}

/// RFC 3264 sections 6.1 and 8.4.
#[tokio::test]
async fn the_answer_to_a_one_way_offer_goes_the_other_way() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let sdp = answer_sdp(uas.rtp_port());
    let one_way = sdp.replace("sendrecv", "recvonly");
    let (id, invite, ok) = talking(&uas, &mut engine, &mut events, &one_way).await;
    assert!(ok.contains("a=sendonly"), "{ok}");
    assert_eq!(uas.media_packet().await.payload_type, 8, "they do listen");

    let hold = SipCommand::SetHold {
        call_id: id,
        held: true,
    };
    engine.send(hold).expect("queued");
    uas.until("the hold", |u| !u.requests("INVITE").is_empty())
        .await;
    uas.until("its ACK", |u| !u.requests("ACK").is_empty())
        .await;
    uas.reinvite_engine(&invite, &ok, 2, &sdp).await;
    let ok = uas.accepted(2).await;
    assert!(ok.contains("a=sendonly"), "we still hold the call: {ok}");
}

/// Reads what has already arrived, then tells whether anything more comes for a while.
async fn is_quiet(uas: &Uas) -> bool {
    let socket = uas.rtp_socket();
    let mut buf = [0u8; 2048];
    tokio::time::sleep(Duration::from_millis(200)).await;
    while socket.try_recv(&mut buf).is_ok() {}
    let next = tokio::time::timeout(Duration::from_millis(600), socket.recv(&mut buf));
    next.await.is_err()
}

/// RFC 3264 section 8.2.
#[tokio::test]
async fn port_zero_stops_the_audio_until_the_far_end_wants_it_again() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let sdp = answer_sdp(uas.rtp_port());
    let (_, invite, ok) = talking(&uas, &mut engine, &mut events, &sdp).await;
    uas.media_packet().await;
    tokio::time::sleep(ACK_ARRIVES).await;

    let off = answer_sdp(0);
    uas.reinvite_engine(&invite, &ok, 2, &off).await;
    let answer = uas.accepted(2).await;
    uas.acknowledge(&invite, &ok, 2, "").await;
    assert_eq!(lines(&answer, "m=audio 0 ").len(), 1, "{answer}");
    assert!(is_quiet(&uas).await);

    uas.reinvite_engine(&invite, &ok, 3, &sdp).await;
    let answer = uas.accepted(3).await;
    uas.acknowledge(&invite, &ok, 3, "").await;
    assert!(lines(&answer, "m=audio 0 ").is_empty(), "{answer}");
    uas.media_packet().await;
}

#[tokio::test]
async fn a_call_without_any_audio_is_refused() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;
    uas.invite_engine_sdp("silent", "", &answer_sdp(0)).await;
    let refused = uas.answer_to("INVITE", 1).await;
    assert!(refused.starts_with("SIP/2.0 488"), "{refused}");
}

/// With a server that answers without ICE there is nothing to settle; the offer stays complete.
#[tokio::test]
async fn a_silent_call_gets_no_stun() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    dial_answered(&uas, &mut engine, &mut events).await;
    for _ in 0..20 {
        let datagram = uas.media_datagram().await;
        assert!((128..=191).contains(&datagram[0]), "RTP or RTCP only");
    }
}
