//! INVITEs without SDP: the engine offers in its 200 and takes the answer from the ACK.

use crate::media::rtp::socket::hear;
use tokio::net::UdpSocket;

use super::super::WAIT;
use super::super::fakes::uas::{answer_sdp, registered_as};
use super::*;
use crate::media::rtp::Packet;
use crate::media::sdp::AudioSdp;
use crate::media::sdp::keys::Crypto;
use crate::media::security::srtp::Srtp;
use crate::{KeyExchange, SrtpMode};

fn sdp_of(message: &str) -> AudioSdp {
    let body = message.split_once("\r\n\r\n").map_or("", |(_, body)| body);
    AudioSdp::parse(body).expect("SDP")
}

/// An answered call whose INVITE brought no offer; the 200 is not confirmed yet.
async fn accepted_without_offer(
    uas: &Uas,
    call_id: &str,
    line: SipLine,
) -> (SipClient, UnboundedReceiver<SipEvent>, u64, String, String) {
    let (mut engine, mut events) = client("");
    registered_as(&line, &mut engine, &mut events).await;
    let invite = uas.invite_engine_sdp(call_id, "", "").await;
    let (id, event) = next_call(&mut events).await;
    assert!(matches!(event, CallEvent::Incoming { .. }), "{event:?}");
    engine.answer(id, audio()).expect("queued");
    let ok = uas.accepted(1).await;
    (engine, events, id, invite, ok)
}

/// Sends a re-INVITE without SDP, again when it overtakes the ACK before it (491), as a real far end
/// does; returns the CSeq that was accepted and the 200.
async fn reinvite_without_sdp(uas: &Uas, invite: &str) -> (u32, String) {
    let contact = format!("Contact: <sip:300@{}>\r\n", uas.addr);
    for cseq in 22..32 {
        uas.send_in_dialog_with("INVITE", invite, false, cseq, &contact)
            .await;
        let of = format!("{cseq} INVITE");
        let is_final =
            |r: &String| header(r, "CSeq") == Some(of.as_str()) && !r.starts_with("SIP/2.0 1");
        uas.until("an answer to the re-INVITE", |u| {
            u.responses().iter().any(is_final)
        })
        .await;
        let answer = uas.responses().into_iter().find(is_final).expect("answer");
        if !answer.starts_with("SIP/2.0 491") {
            assert!(answer.starts_with("SIP/2.0 200"), "{answer}");
            return (cseq, answer);
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("the re-INVITE was never accepted");
}

/// The next packet that arrives at this socket.
async fn packet_at(socket: &UdpSocket) -> Packet {
    let mut buf = [0u8; 2048];
    let (len, _) = tokio::time::timeout(WAIT, hear(socket, &mut buf))
        .await
        .expect("audio at the new address")
        .expect("rtp");
    Packet::parse(&buf[..len]).expect("an RTP packet")
}

#[tokio::test]
async fn an_invite_without_sdp_gets_our_offer_and_the_ack_starts_the_audio() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events, id, invite, ok) =
        accepted_without_offer(&uas, "late1", line_for(&uas)).await;
    let offered: Vec<_> = sdp_of(&ok).codecs.into_iter().map(|(_, c)| c).collect();
    assert_eq!(
        offered,
        [Codec::Pcma, Codec::Pcmu, Codec::G722, Codec::Opus],
        "the offer has every codec of the line, in its order"
    );

    // The far end takes the second one.
    let answer = answer_sdp(uas.rtp_port())
        .replace("RTP/AVP 8", "RTP/AVP 0")
        .replace("8 PCMA", "0 PCMU");
    uas.acknowledge(&invite, &ok, 1, &answer).await;
    assert_eq!(next_call(&mut events).await, (id, CallEvent::Answered));
    assert_eq!(uas.media_packet().await.payload_type, 0);

    engine.hangup(id).expect("queued");
    uas.until("BYE", |u| !u.requests("BYE").is_empty()).await;
    assert_eq!(
        next_call(&mut events).await,
        (id, CallEvent::Ended(CallEnd::LocalHangup))
    );
}

#[tokio::test]
async fn an_ack_without_an_answer_ends_the_call_with_a_bye() {
    let uas = Uas::start(Answer::Accept).await;
    let (_engine, mut events, id, invite, ok) =
        accepted_without_offer(&uas, "late2", line_for(&uas)).await;
    uas.acknowledge(&invite, &ok, 1, "").await;
    uas.until("BYE", |u| !u.requests("BYE").is_empty()).await;
    let (ended, event) = next_call(&mut events).await;
    assert_eq!(ended, id);
    assert!(
        matches!(event, CallEvent::Ended(CallEnd::Failed(_))),
        "{event:?}"
    );
}

#[tokio::test]
async fn a_line_that_requires_srtp_offers_keys_and_the_audio_is_encrypted() {
    let uas = Uas::start(Answer::Accept).await;
    let mut line = line_for(&uas);
    line.srtp = SrtpMode::Mandatory;
    let (_engine, mut events, id, invite, ok) = accepted_without_offer(&uas, "late3", line).await;
    let offer = sdp_of(&ok);
    assert!(offer.profile.is_secure());
    let chosen = &offer.cryptos[1];
    let ours = Crypto::generate(chosen.tag, chosen.suite).expect("key");
    let answer = answer_sdp(uas.rtp_port())
        .replace("RTP/AVP", "RTP/SAVP")
        .replace("a=ptime", &format!("a={}\r\na=ptime", ours.attribute()));
    uas.acknowledge(&invite, &ok, 1, &answer).await;
    assert_eq!(next_call(&mut events).await, (id, CallEvent::Answered));
    assert_eq!(
        next_call(&mut events).await,
        (id, CallEvent::Encrypted(KeyExchange::Sdes))
    );
    let wire = uas.media_datagram().await;
    let plain = Srtp::new(chosen)
        .unprotect(&wire)
        .expect("SRTP with the key the far end chose");
    assert_eq!(Packet::parse(&plain).expect("RTP").payload_type, 8);
}

#[tokio::test]
async fn a_caller_that_wants_a_reliable_180_but_offers_nothing_can_still_be_answered() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;
    let invite = uas
        .invite_engine_sdp("late4", "Require: 100rel\r\n", "")
        .await;
    let (id, _) = next_call(&mut events).await;
    engine.answer(id, audio()).expect("queued");
    let ok = uas.accepted(1).await;
    assert!(
        !uas.responses().iter().any(|r| r.starts_with("SIP/2.0 180")),
        "a reliable 180 would need our offer"
    );
    uas.acknowledge(&invite, &ok, 1, &answer_sdp(uas.rtp_port()))
        .await;
    assert_eq!(next_call(&mut events).await, (id, CallEvent::Answered));
}

#[tokio::test]
async fn a_reinvite_without_sdp_is_offered_the_call_and_its_answer_moves_the_audio() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;
    let invite = uas.invite_engine("late5").await;
    let (id, _) = next_call(&mut events).await;
    engine.answer(id, audio()).expect("queued");
    let ok = uas.accepted(1).await;
    uas.acknowledge(&invite, &ok, 1, "").await;
    assert_eq!(next_call(&mut events).await, (id, CallEvent::Answered));

    let confirmed = invite.replace(
        &format!("To: {}", header(&invite, "To").expect("to")),
        &format!("To: {}", header(&ok, "To").expect("to")),
    );
    let (cseq, offered) = reinvite_without_sdp(&uas, &confirmed).await;
    assert_eq!(sdp_of(&offered).codecs, [(8, Codec::Pcma)]);
    assert!(offered.contains("a=sendrecv"));

    // The far end answers with another address, as when the PBX connects two phones directly.
    let (elsewhere, _rtcp) = media_ports().await;
    let port = elsewhere.local_addr().expect("addr").port();
    uas.acknowledge(&invite, &ok, cseq, &answer_sdp(port)).await;
    assert_eq!(packet_at(&elsewhere).await.payload_type, 8);

    engine.hangup(id).expect("queued");
    assert_eq!(
        next_call(&mut events).await,
        (id, CallEvent::Ended(CallEnd::LocalHangup))
    );
}
