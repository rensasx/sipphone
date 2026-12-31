//! Encrypted calls on the wire (SDES, RFC 4568): negotiation, refusals and what goes out.

use std::net::IpAddr;

use super::super::fakes::uas::{Answer, Uas, V4, V6, audio, line_for, next_call, registered_as};
use super::super::{Commands, client, header};
use crate::Codec;
use crate::media::sdp::keys::Suite;
use crate::media::sdp::{AudioSdp, Origin};
use crate::media::security::sdes;
use crate::media::security::srtp::Srtp;
use crate::{CallEnd, CallEvent, KeyExchange, SipLine, SrtpMode};

fn line(uas: &Uas, mode: SrtpMode) -> SipLine {
    let mut line = line_for(uas);
    line.srtp = mode;
    line
}

fn body(message: &str) -> &str {
    message.split_once("\r\n\r\n").map_or("", |(_, body)| body)
}

/// The SDP of the authorized INVITE the engine sent.
fn invite_sdp(uas: &Uas) -> (String, AudioSdp) {
    let invite = uas.requests("INVITE").pop().expect("an INVITE");
    let sdp = AudioSdp::parse(body(&invite)).expect("SDP in the INVITE");
    (invite, sdp)
}

/// An INVITE offer from the far end that wants SRTP.
fn secure_offer(uas: &Uas, mode: SrtpMode) -> String {
    let mut sdp = AudioSdp::offer(uas.addr.ip(), uas.rtp_port(), &[Codec::Pcma]);
    sdes::offer(&mut sdp, mode).unwrap();
    sdp.render(Origin::new(5, sdp.addr), 5)
}

#[tokio::test]
async fn an_optional_line_offers_keys_and_an_encrypting_far_end_gets_encrypted_audio() {
    encrypted_audio(V4).await;
}

#[tokio::test]
async fn audio_is_encrypted_with_keys_from_the_sdp_over_ipv6() {
    encrypted_audio(V6).await;
}

async fn encrypted_audio(ip: IpAddr) {
    let uas = Uas::start_on(ip, Answer::AcceptEncrypted).await;
    let (mut engine, mut events) = client("");
    let id = engine
        .dial(&line(&uas, SrtpMode::Optional), "200", audio())
        .unwrap();

    assert_eq!(next_call(&mut events).await, (id, CallEvent::Ringing));
    assert_eq!(next_call(&mut events).await, (id, CallEvent::Answered));
    assert_eq!(
        next_call(&mut events).await,
        (id, CallEvent::Encrypted(KeyExchange::Sdes))
    );

    let (invite, offer) = invite_sdp(&uas);
    assert!(
        invite.contains("RTP/AVP 8 0 9 111 101 110"),
        "keys ride on plain RTP/AVP"
    );
    assert_eq!(offer.cryptos.len(), 4);
    assert_eq!(
        offer.cryptos[0].suite,
        Suite::Aead256Gcm,
        "AEAD is preferred"
    );

    // The far end echoed the first line, so that key protects what the engine sends.
    let wire = uas.media_datagram().await;
    let plain = Srtp::new(&offer.cryptos[0])
        .unprotect(&wire)
        .expect("SRTP with the offered key");
    let packet = crate::media::rtp::Packet::parse(&plain).expect("RTP");
    assert_eq!(packet.payload_type, 8);
    assert_eq!(wire.len(), plain.len() + 16, "a 128-bit GCM tag was added");

    engine.hangup(id).unwrap();
    assert_eq!(
        next_call(&mut events).await,
        (id, CallEvent::Ended(CallEnd::LocalHangup))
    );
}

/// Asterisk 11.0 answers our third line under tag 1, which is the tag of another suite.
#[tokio::test]
async fn an_answer_under_the_wrong_tag_still_makes_an_encrypted_call() {
    let suite = Suite::Aes128Sha1_80;
    let uas = Uas::start(Answer::AcceptEncryptedAsTagOne(suite)).await;
    let (mut engine, mut events) = client("");
    let id = engine
        .dial(&line(&uas, SrtpMode::Mandatory), "200", audio())
        .unwrap();

    assert_eq!(next_call(&mut events).await, (id, CallEvent::Ringing));
    assert_eq!(next_call(&mut events).await, (id, CallEvent::Answered));
    assert_eq!(
        next_call(&mut events).await,
        (id, CallEvent::Encrypted(KeyExchange::Sdes))
    );

    let (_, offer) = invite_sdp(&uas);
    let ours = offer.cryptos.iter().find(|c| c.suite == suite).unwrap();
    assert_ne!(ours.tag, 1, "the tag in the answer has to be a wrong one");
    let wire = uas.media_datagram().await;
    let plain = Srtp::new(ours)
        .unprotect(&wire)
        .expect("SRTP with our key of the suite the far end took");
    let packet = crate::media::rtp::Packet::parse(&plain).expect("RTP");
    assert_eq!(packet.payload_type, 8);
}

#[tokio::test]
async fn a_line_that_checks_the_tag_ends_a_call_answered_under_the_wrong_one() {
    let uas = Uas::start(Answer::AcceptEncryptedAsTagOne(Suite::Aes128Sha1_80)).await;
    let (mut engine, mut events) = client("");
    let mut strict = line(&uas, SrtpMode::Mandatory);
    strict.check_srtp_tag = true;
    let id = engine.dial(&strict, "200", audio()).unwrap();

    assert_eq!(next_call(&mut events).await, (id, CallEvent::Ringing));
    let (_, event) = next_call(&mut events).await;
    assert!(
        matches!(&event, CallEvent::Ended(CallEnd::Failed(why)) if why.contains("never offered")),
        "{event:?}"
    );
    uas.until("BYE", |u| !u.requests("BYE").is_empty()).await;
}

#[tokio::test]
async fn a_far_end_without_srtp_gives_a_plain_call_on_an_optional_line() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let id = engine
        .dial(&line(&uas, SrtpMode::Optional), "200", audio())
        .unwrap();
    assert_eq!(next_call(&mut events).await, (id, CallEvent::Ringing));
    assert_eq!(next_call(&mut events).await, (id, CallEvent::Answered));
    assert_eq!(uas.media_packet().await.payload_type, 8, "plain RTP");

    engine.hangup(id).unwrap();
    assert_eq!(
        next_call(&mut events).await,
        (id, CallEvent::Ended(CallEnd::LocalHangup)),
        "no Encrypted event in between"
    );
}

#[tokio::test]
async fn a_mandatory_line_offers_rtp_savp_and_hangs_up_on_an_answer_without_keys() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let id = engine
        .dial(&line(&uas, SrtpMode::Mandatory), "200", audio())
        .unwrap();

    assert_eq!(next_call(&mut events).await, (id, CallEvent::Ringing));
    let (call, event) = next_call(&mut events).await;
    assert_eq!(call, id);
    assert!(
        matches!(&event, CallEvent::Ended(CallEnd::Failed(why)) if why.contains("SRTP")),
        "{event:?}"
    );
    assert!(invite_sdp(&uas).0.contains("RTP/SAVP"));
    uas.until("BYE", |u| !u.requests("BYE").is_empty()).await;
}

#[tokio::test]
async fn a_disabled_line_offers_no_keys() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let id = engine
        .dial(&line(&uas, SrtpMode::Disabled), "200", audio())
        .unwrap();
    assert_eq!(next_call(&mut events).await, (id, CallEvent::Ringing));
    assert_eq!(next_call(&mut events).await, (id, CallEvent::Answered));
    let (invite, offer) = invite_sdp(&uas);
    assert!(!invite.contains("a=crypto") && !invite.contains("SAVP"));
    assert!(offer.cryptos.is_empty());
}

#[tokio::test]
async fn an_incoming_srtp_call_is_answered_with_our_own_key_and_encrypted_audio() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered_as(&line(&uas, SrtpMode::Optional), &mut engine, &mut events).await;

    let offer = secure_offer(&uas, SrtpMode::Mandatory);
    uas.invite_engine_sdp("in1", "", &offer).await;
    let (id, event) = next_call(&mut events).await;
    assert!(matches!(event, CallEvent::Incoming { .. }));

    engine.answer(id, audio()).unwrap();
    assert_eq!(next_call(&mut events).await, (id, CallEvent::Answered));
    assert_eq!(
        next_call(&mut events).await,
        (id, CallEvent::Encrypted(KeyExchange::Sdes))
    );

    let has_sdp = |r: &String| r.starts_with("SIP/2.0 200") && r.contains("application/sdp");
    uas.until("200 with SDP", |u| u.responses().iter().any(has_sdp))
        .await;
    let ok = uas.responses().into_iter().find(has_sdp).unwrap();
    assert!(ok.contains("RTP/SAVP 8"), "the profile is mirrored: {ok}");
    let answer = AudioSdp::parse(body(&ok)).unwrap();
    assert_eq!(answer.cryptos.len(), 1);
    assert_eq!(answer.cryptos[0].tag, 1, "the offerer's tag is repeated");

    let wire = uas.media_datagram().await;
    let plain = Srtp::new(&answer.cryptos[0])
        .unprotect(&wire)
        .expect("SRTP with our key");
    assert_eq!(
        crate::media::rtp::Packet::parse(&plain)
            .unwrap()
            .payload_type,
        8
    );
}

#[tokio::test]
async fn a_mandatory_line_refuses_a_plain_incoming_call_with_488() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered_as(&line(&uas, SrtpMode::Mandatory), &mut engine, &mut events).await;
    uas.invite_engine("in2").await;
    uas.until("488", |u| {
        u.responses().iter().any(|r| r.starts_with("SIP/2.0 488"))
    })
    .await;
    assert!(
        !uas.responses().iter().any(|r| r.starts_with("SIP/2.0 180")),
        "it never rang"
    );
}

#[tokio::test]
async fn a_disabled_line_refuses_an_offer_that_requires_srtp_with_488() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered_as(&line(&uas, SrtpMode::Disabled), &mut engine, &mut events).await;
    let offer = secure_offer(&uas, SrtpMode::Mandatory);
    uas.invite_engine_sdp("in3", "", &offer).await;
    uas.until("488", |u| {
        u.responses().iter().any(|r| r.starts_with("SIP/2.0 488"))
    })
    .await;
    assert!(header(&uas.responses().pop().unwrap(), "To").is_some());
}

#[tokio::test]
async fn an_incoming_call_gets_the_codec_the_line_prefers_not_the_caller() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered_as(&line(&uas, SrtpMode::Disabled), &mut engine, &mut events).await;
    let codecs = [Codec::Opus, Codec::Pcmu, Codec::Pcma];
    let offer = AudioSdp::offer(uas.addr.ip(), uas.rtp_port(), &codecs);
    uas.invite_engine_sdp("in-order", "", &offer.render(Origin::new(5, offer.addr), 5))
        .await;
    let (id, _) = next_call(&mut events).await;
    engine.answer(id, audio()).unwrap();

    let has_sdp = |r: &String| r.starts_with("SIP/2.0 200") && r.contains("application/sdp");
    uas.until("200 with SDP", |u| u.responses().iter().any(has_sdp))
        .await;
    let ok = uas.responses().into_iter().find(has_sdp).unwrap();
    assert!(ok.contains("RTP/AVP 8 101\r\n"), "PCMA is first: {ok}");
}
