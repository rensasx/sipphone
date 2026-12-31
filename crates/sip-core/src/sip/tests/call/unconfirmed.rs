//! Calls that end before the far end has confirmed our 200 with an ACK.

use std::time::Duration;

use super::super::fakes::uas::answer_sdp;
use super::super::{TEST_MEDIA_TIMEOUT, test_config};
use super::*;
use crate::EngineConfig;

/// How long our 200 is repeated without an ACK.
const GIVE_UP: Duration = Duration::from_secs(20);

/// Longer than a call that ended waits for its BYE.
const LATE: Duration = Duration::from_millis(2500);

/// An accepted call without an ACK, hung up by the user. `sdp` is the offer of the caller.
async fn hung_up_before_the_ack(uas: &Uas, sdp: &str) -> (String, String, SipClient) {
    let config = EngineConfig {
        request_timeout: GIVE_UP,
        ..test_config("", TEST_MEDIA_TIMEOUT, 0)
    };
    let (mut engine, mut events) = SipClient::start(config).expect("engine starts");
    registered(uas, &mut engine, &mut events).await;
    let invite = uas.invite_engine_sdp("early-bye", "", sdp).await;
    let (id, _) = next_call(&mut events).await;
    engine.answer(id, audio()).expect("queued");
    let ok = uas.accepted(1).await;
    engine.hangup(id).expect("queued");
    let ended = (id, CallEvent::Ended(CallEnd::LocalHangup));
    while next_call(&mut events).await != ended {}
    (invite, ok, engine)
}

#[tokio::test]
async fn the_bye_waits_for_the_ack() {
    for with_offer in [true, false] {
        let uas = Uas::start(Answer::Accept).await;
        let offer = answer_sdp(uas.rtp_port());
        let offer = if with_offer { offer.as_str() } else { "" };
        let (invite, ok, _engine) = hung_up_before_the_ack(&uas, offer).await;
        tokio::time::sleep(LATE).await;
        assert!(uas.requests("BYE").is_empty(), "offer: {with_offer}");
        uas.acknowledge(&invite, &ok, 1, "").await;
        uas.until("BYE", |u| !u.requests("BYE").is_empty()).await;
    }
}

#[tokio::test]
async fn no_bye_follows_when_the_far_end_hangs_up_too() {
    let uas = Uas::start(Answer::Accept).await;
    let offer = answer_sdp(uas.rtp_port());
    let (invite, ok, _engine) = hung_up_before_the_ack(&uas, &offer).await;
    uas.request_with_body(("BYE", 2), (&invite, &ok), "", "")
        .await;
    assert!(uas.answer_to("BYE", 2).await.starts_with("SIP/2.0 200"));
    uas.acknowledge(&invite, &ok, 1, "").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(uas.requests("BYE").is_empty());
}
