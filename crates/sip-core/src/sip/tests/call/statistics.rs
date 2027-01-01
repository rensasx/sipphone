//! Detailed statistics of a call: sent only when asked for, at the asked interval.

use crate::media::rtp::socket::hear;
use std::time::{Duration, Instant};

use tokio::sync::mpsc::UnboundedReceiver;

use super::super::fakes::uas::{
    Answer, Uas, audio, line_for, next_call, next_call_any, registered,
};
use super::super::{Commands, SipClient, client, client_with_options, header};
use super::state::dial_answered;
use crate::media::nat::stun;
use crate::{
    AudioEncryption, CallEnd, CallEvent, CallStatistics, KeyExchange, OutsideAddress, SeenBy,
    SessionRefresh, SipCommand, SipEvent, SrtpMode, Transport,
};

/// Longer than the longest interval asked for here, shorter than the media timeout.
const LISTEN: Duration = Duration::from_millis(500);

async fn statistics_within(
    events: &mut UnboundedReceiver<SipEvent>,
    limit: Duration,
) -> Vec<CallStatistics> {
    let mut seen = Vec::new();
    let until = tokio::time::Instant::now() + limit;
    while let Ok(event) = tokio::time::timeout_at(until, events.recv()).await {
        if let Some(SipEvent::Call {
            event: CallEvent::Statistics(statistics),
            ..
        }) = event
        {
            seen.push(*statistics);
        }
    }
    seen
}

#[tokio::test]
async fn statistics_come_only_when_asked_for_and_as_often_as_asked() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let id = engine
        .dial(&line_for(&uas), "200", audio())
        .expect("queued");
    assert_eq!(next_call(&mut events).await, (id, CallEvent::Ringing));
    assert_eq!(next_call(&mut events).await, (id, CallEvent::Answered));
    assert!(statistics_within(&mut events, LISTEN).await.is_empty());

    let every = |millis| SipCommand::SetStatistics {
        every: Some(Duration::from_millis(millis)),
    };
    engine.send(every(100)).expect("queued");
    let often = statistics_within(&mut events, LISTEN).await;
    assert!((3..=7).contains(&often.len()), "{} reports", often.len());
    let last = often.last().expect("a report");
    assert_eq!(last.transport, Transport::Udp);
    assert!(!last.sip_call_id.is_empty());
    assert_eq!(last.media.path.remote.port(), uas.rtp_port());
    assert!(last.media.sent.packets > 0, "counted from the answer");

    // Too short an interval is not taken literally.
    engine.send(every(1)).expect("queued");
    let clamped = statistics_within(&mut events, LISTEN).await;
    assert!(clamped.len() <= 7, "{} reports", clamped.len());

    engine
        .send(SipCommand::SetStatistics { every: None })
        .expect("queued");
    // One may have been on its way.
    assert!(statistics_within(&mut events, LISTEN).await.len() <= 1);

    // A slow interval still gives one report at once and the final one before the end.
    engine.send(every(60_000)).expect("queued");
    let started = Instant::now();
    assert!(matches!(
        next_call_any(&mut events).await,
        (_, CallEvent::Statistics(_))
    ));
    assert!(started.elapsed() < Duration::from_secs(1));
    engine.hangup(id).expect("queued");
    assert!(matches!(
        next_call_any(&mut events).await,
        (_, CallEvent::Statistics(_))
    ));
    assert_eq!(
        next_call_any(&mut events).await,
        (id, CallEvent::Ended(CallEnd::LocalHangup))
    );
}

/// The next report, asked for now.
pub(in crate::sip::tests) async fn report(
    engine: &mut SipClient,
    events: &mut UnboundedReceiver<SipEvent>,
) -> CallStatistics {
    let every = Some(Duration::from_millis(100));
    engine
        .send(SipCommand::SetStatistics { every })
        .expect("queued");
    loop {
        if let (_, CallEvent::Statistics(statistics)) = next_call_any(events).await {
            return *statistics;
        }
    }
}

#[tokio::test]
async fn a_report_describes_an_outgoing_call() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    dial_answered(&uas, &mut engine, &mut events).await;
    let first = report(&mut engine, &mut events).await;
    assert!(!first.incoming);
    assert_eq!(first.number, "200");
    assert_eq!(first.far_end_software.as_deref(), Some("fake PBX 1.0"));
    assert_eq!(first.sdp_profile, "RTP/AVP");
    assert_eq!(first.media.path.encryption, AudioEncryption::Off);
    assert_eq!(first.dtls, None);
    assert_eq!(first.outside, None, "nobody has told it");
    assert_eq!(first.announced_local, first.local_media, "there is no NAT");
    let invite = uas.requests("INVITE").pop().expect("an INVITE");
    assert_eq!(header(&invite, "Call-ID"), Some(first.sip_call_id.as_str()));

    tokio::time::sleep(Duration::from_millis(150)).await;
    let mut later = report(&mut engine, &mut events).await;
    while later.lasted < first.lasted + Duration::from_millis(100) {
        later = report(&mut engine, &mut events).await;
    }
}

#[tokio::test]
async fn a_report_describes_an_incoming_call_and_its_session_timer() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client_with_options("", Duration::from_secs(60), 1800);
    registered(&uas, &mut engine, &mut events).await;
    let extra =
        "User-Agent: Old PBX 7\r\nSupported: timer\r\nSession-Expires: 1800;refresher=uac\r\n";
    uas.invite_engine_with("told", extra).await;
    let (id, _) = next_call(&mut events).await;
    engine.answer(id, audio()).expect("queued");
    let told = report(&mut engine, &mut events).await;
    assert!(told.incoming);
    assert_eq!(told.number, "300");
    assert_eq!(told.sip_call_id, "told");
    assert_eq!(told.far_end_software.as_deref(), Some("Old PBX 7"));
    let refresh = SessionRefresh {
        expires: Duration::from_secs(1800),
        by_us: false,
    };
    assert_eq!(told.session_refresh, Some(refresh));
}

#[tokio::test]
async fn a_report_tells_that_the_keys_came_in_the_sdp() {
    let uas = Uas::start(Answer::AcceptEncrypted).await;
    let (mut engine, mut events) = client("");
    let mut line = line_for(&uas);
    line.srtp = SrtpMode::Mandatory;
    engine.dial(&line, "200", audio()).expect("queued");
    while next_call(&mut events).await.1 != CallEvent::Answered {}
    let told = report(&mut engine, &mut events).await;
    let encryption = AudioEncryption::On {
        keys: KeyExchange::Sdes,
        suite: "AEAD_AES_256_GCM",
    };
    assert_eq!(told.media.path.encryption, encryption);
    assert_eq!(told.dtls, None);
}

#[tokio::test]
async fn a_report_tells_the_address_on_the_device_from_the_one_outside() {
    let outside = "198.51.100.7:41000".parse().expect("an address");
    let server = tokio::net::UdpSocket::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let at = server.local_addr().expect("addr").to_string();
    tokio::spawn(async move {
        let mut buf = [0u8; 512];
        while let Ok((len, from)) = hear(&server, &mut buf).await {
            let answer = stun::answer(&buf[..len], outside).expect("a question");
            server.send_to(&answer, from).await.expect("sent");
        }
    });
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let mut line = line_for(&uas);
    line.stun_enabled = true;
    line.stun_server = at;
    engine.dial(&line, "200", audio()).expect("queued");
    while next_call(&mut events).await.1 != CallEvent::Answered {}
    let told = report(&mut engine, &mut events).await;
    assert_eq!(told.announced_local, outside);
    assert!(told.local_media.ip().is_loopback());
    let seen = OutsideAddress {
        ip: outside.ip(),
        port: Some(outside.port()),
        seen_by: SeenBy::Stun,
    };
    assert_eq!(told.outside, Some(seen));
}

#[tokio::test]
async fn without_stun_and_ice_the_sip_server_tells_our_address_outside() {
    let uas = Uas::start(Answer::Accept).await;
    uas.sees_engine_at("198.51.100.7");
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;
    dial_answered(&uas, &mut engine, &mut events).await;
    let told = report(&mut engine, &mut events).await;
    let seen = OutsideAddress {
        ip: "198.51.100.7".parse().expect("an address"),
        port: None,
        seen_by: SeenBy::Sip,
    };
    assert_eq!(told.outside, Some(seen));
}
