//! Early media (RFC 3960): audio that comes with a provisional response, before the answer.

use std::time::Duration;

use super::super::fakes::uas::{
    Answer, EARLY_MEDIA_FOR, REDIRECT_TARGET, Uas, audio, line_for, next_call, next_call_any,
};
use super::super::{Commands, client};
use crate::media::rtp::Packet;
use crate::{CallEnd, CallEvent};

#[tokio::test]
async fn audio_in_a_183_is_set_up_before_the_answer_and_the_same_stream_carries_on() {
    let uas = Uas::start(Answer::AcceptAfterEarlyMedia).await;
    let (mut engine, mut events) = client("");
    let id = engine.dial(&line_for(&uas), "200", audio()).unwrap();

    assert_eq!(next_call(&mut events).await, (id, CallEvent::Ringing));
    // Before the 200, the engine already sends (silent) RTP, so the far end can play to us.
    let early = tokio::time::timeout(EARLY_MEDIA_FOR / 2, uas.media_datagram())
        .await
        .expect("RTP before the answer");
    let early = Packet::parse(&early).expect("RTP");
    assert_eq!(early.payload_type, 8);
    assert!(
        early.payload.iter().all(|b| *b == 0xD5),
        "the microphone is muted: PCMA silence"
    );

    assert_eq!(next_call(&mut events).await, (id, CallEvent::Answered));
    // Same session, same SSRC: nothing was restarted by the answer.
    tokio::time::sleep(Duration::from_millis(100)).await;
    let mut seen = Vec::new();
    for _ in 0..10 {
        seen.push(
            Packet::parse(&uas.media_datagram().await)
                .expect("RTP")
                .ssrc,
        );
    }
    assert!(
        seen.iter().all(|ssrc| *ssrc == early.ssrc),
        "{seen:?} vs {}",
        early.ssrc
    );

    engine.hangup(id).unwrap();
    assert_eq!(
        next_call(&mut events).await,
        (id, CallEvent::Ended(CallEnd::LocalHangup))
    );
}

#[tokio::test]
async fn cancelling_while_early_media_plays_ends_the_call_cleanly() {
    let uas = Uas::start(Answer::AcceptAfterEarlyMedia).await;
    let (mut engine, mut events) = client("");
    let id = engine.dial(&line_for(&uas), "200", audio()).unwrap();
    assert_eq!(next_call(&mut events).await, (id, CallEvent::Ringing));
    tokio::time::timeout(EARLY_MEDIA_FOR / 2, uas.media_datagram())
        .await
        .expect("early media is running");
    engine.hangup(id).unwrap();
    assert_eq!(
        next_call(&mut events).await,
        (id, CallEvent::Ended(CallEnd::LocalHangup))
    );
}

#[tokio::test]
async fn a_ringing_far_end_without_audio_gets_a_local_ringback_that_stops_at_the_answer() {
    let uas = Uas::start(Answer::AcceptAfterRinging).await;
    let (mut engine, mut events) = client("");
    let id = engine.dial(&line_for(&uas), "200", audio()).unwrap();
    for expected in [
        CallEvent::Ringing,
        CallEvent::LocalRingback(true),
        CallEvent::LocalRingback(false),
        CallEvent::Answered,
    ] {
        assert_eq!(next_call_any(&mut events).await, (id, expected));
    }
}

#[tokio::test]
async fn early_media_from_the_far_end_takes_over_from_the_local_ringback() {
    // The fake far end sends a plain 180 first, then a 183 with audio.
    let uas = Uas::start(Answer::AcceptAfterEarlyMedia).await;
    let (mut engine, mut events) = client("");
    let id = engine.dial(&line_for(&uas), "200", audio()).unwrap();
    for expected in [
        CallEvent::Ringing,
        CallEvent::LocalRingback(true),
        CallEvent::LocalRingback(false),
        CallEvent::Answered,
    ] {
        assert_eq!(next_call_any(&mut events).await, (id, expected));
    }
}

/// The value of the line that starts with `key` in the SDP of a request.
fn sdp_line<'a>(request: &'a str, key: &str) -> &'a str {
    let line = request.lines().find(|line| line.starts_with(key));
    line.expect("the line is there")
}

#[tokio::test]
async fn a_call_redirected_after_early_media_starts_its_media_anew() {
    let uas = Uas::start(Answer::RedirectAfterEarlyMedia).await;
    let (mut engine, mut events) = client("");
    let id = engine.dial(&line_for(&uas), "200", audio()).unwrap();
    assert_eq!(next_call(&mut events).await, (id, CallEvent::Ringing));
    let early = tokio::time::timeout(EARLY_MEDIA_FOR / 2, uas.media_datagram())
        .await
        .expect("RTP before the redirect");
    let early = Packet::parse(&early).expect("RTP").ssrc;

    let moved = CallEvent::Identity {
        number: REDIRECT_TARGET.into(),
        name: None,
    };
    for expected in [moved, CallEvent::Ringing, CallEvent::Answered] {
        assert_eq!(next_call(&mut events).await, (id, expected));
    }
    let invites = uas.requests("INVITE");
    let (first, last) = (invites.first().unwrap(), invites.last().unwrap());
    // Another far end answers: neither the port nor the SDP session of the first one is its own.
    for key in ["m=audio", "o="] {
        assert_ne!(sdp_line(first, key), sdp_line(last, key));
    }
    let ssrc = async || {
        Packet::parse(&uas.media_datagram().await)
            .expect("RTP")
            .ssrc
    };
    tokio::time::timeout(Duration::from_secs(2), async {
        while ssrc().await == early {}
    })
    .await
    .expect("audio of the new session");
    engine.hangup(id).unwrap();
    assert_eq!(
        next_call(&mut events).await,
        (id, CallEvent::Ended(CallEnd::LocalHangup))
    );
}
