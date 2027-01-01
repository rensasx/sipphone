//! Calls whose keys are made on the media port (DTLS-SRTP, RFC 5763): both directions, a hold, and
//! everything that has to be refused.

use std::net::IpAddr;
use std::time::{Duration, Instant};

use tokio::sync::mpsc::UnboundedReceiver;

use super::super::fakes::uas::{Answer, Uas, V4, V6, audio, line_for, next_call, registered_as};
use super::super::{Commands, SipClient, WAIT, client};
use super::state::reinvites;
use super::statistics::report;
use crate::Codec;
use crate::media::rtp::Packet;
use crate::media::rtp::socket::hear;
use crate::media::sdp::certificate::Fingerprint;
use crate::media::sdp::{AudioSdp, Origin};
use crate::media::security::dtls::{Handshake, Identity, Role};
use crate::media::security::protection;
use crate::media::security::sdes::SrtpKeys;
use crate::media::security::srtp::Srtp;
use crate::{
    AudioEncryption, CallEnd, CallEvent, DtlsCertificate, DtlsParties, KeyExchange, SipCommand,
    SipEvent, SipLine, SrtpMode,
};

fn line(uas: &Uas) -> SipLine {
    let mut line = line_for(uas);
    line.srtp = SrtpMode::Dtls;
    line
}

fn sdp_of(message: &str) -> AudioSdp {
    let (_, body) = message.split_once("\r\n\r\n").expect("a body");
    AudioSdp::parse(body).expect("SDP")
}

fn is_accepted(response: &str) -> bool {
    response.starts_with("SIP/2.0 200") && response.contains("application/sdp")
}

/// The one STUN check that opens the way for the handshake (RFC 5763 section 6.7.2).
fn is_check(datagram: &[u8]) -> bool {
    datagram.len() == 20 && datagram[..2] == [0, 1]
}

/// The far end's side of the handshake with the engine at the address of its SDP.
async fn shake(uas: &Uas, identity: Identity, role: Role, engine: &AudioSdp) -> SrtpKeys {
    shake_and_listen(uas, identity, role, engine).await.0
}

/// The same; also gives the handshake as the engine sent it.
async fn shake_and_listen(
    uas: &Uas,
    identity: Identity,
    role: Role,
    engine: &AudioSdp,
) -> (SrtpKeys, Vec<u8>) {
    let mut heard = Vec::new();
    let theirs = engine.dtls.as_ref().expect("a DTLS description");
    let mut handshake =
        Handshake::new(identity, role, theirs.fingerprint, Instant::now()).expect("a handshake");
    let (socket, to) = (uas.rtp_socket(), (engine.addr, engine.port));
    let mut buf = [0u8; 2048];
    let run = async {
        loop {
            let mut progress = handshake.advance(Instant::now()).expect("a handshake");
            loop {
                for datagram in &progress.datagrams {
                    socket.send_to(datagram, to).await.expect("send");
                }
                if let Some(keys) = progress.keys {
                    return (keys, heard);
                }
                let next =
                    tokio::time::timeout(Duration::from_millis(100), hear(&socket, &mut buf));
                let Ok(Ok((len, from))) = next.await else {
                    break;
                };
                if from != to.into() {
                    // Another test that ran beside may still send to a port that is ours by now.
                    continue;
                }
                if is_check(&buf[..len]) {
                    assert_eq!(role, Role::Client, "only the side that waits sends one");
                    continue;
                }
                assert!(
                    (20..=63).contains(&buf[0]),
                    "nothing else goes out before the keys"
                );
                heard.extend_from_slice(&buf[..len]);
                progress = handshake
                    .receive(&buf[..len], Instant::now())
                    .expect("DTLS");
            }
        }
    };
    tokio::time::timeout(WAIT, run)
        .await
        .expect("the keys in time")
}

/// The next audio packet of the engine, opened with its key.
async fn next_audio(uas: &Uas, theirs: &mut Srtp) -> Packet {
    loop {
        let datagram = uas.media_datagram().await;
        if let Some(plain) = theirs.unprotect(&datagram) {
            return Packet::parse(&plain).expect("RTP");
        }
    }
}

/// An outgoing DTLS call that is answered with the fingerprint of `named`.
async fn dial(
    ip: IpAddr,
    named: Fingerprint,
) -> (Uas, SipClient, UnboundedReceiver<SipEvent>, u64) {
    dial_with(ip, named, DtlsCertificate::Ecdsa).await
}

/// The same from a line that shows a certificate of this kind.
async fn dial_with(
    ip: IpAddr,
    named: Fingerprint,
    ours: DtlsCertificate,
) -> (Uas, SipClient, UnboundedReceiver<SipEvent>, u64) {
    let uas = Uas::start_on(ip, Answer::AcceptDtls(named)).await;
    let (mut engine, mut events) = client("");
    let mut line = line(&uas);
    line.dtls_certificate = ours;
    let id = engine.dial(&line, "200", audio()).expect("queued");
    assert_eq!(next_call(&mut events).await, (id, CallEvent::Ringing));
    assert_eq!(next_call(&mut events).await, (id, CallEvent::Answered));
    (uas, engine, events, id)
}

#[tokio::test]
async fn an_outgoing_call_makes_its_keys_on_the_media_port_and_survives_a_hold() {
    keys_from_the_media_port(V4).await;
}

#[tokio::test]
async fn an_outgoing_call_makes_its_keys_over_ipv6() {
    keys_from_the_media_port(V6).await;
}

#[tokio::test]
async fn an_incoming_call_makes_its_keys_over_ipv6() {
    let identity = Identity::generate(DtlsCertificate::Ecdsa).unwrap();
    call_in(V6, identity, SrtpMode::Dtls, DtlsCertificate::Ecdsa).await;
}

async fn keys_from_the_media_port(ip: IpAddr) {
    let identity = Identity::generate(DtlsCertificate::Ecdsa).unwrap();
    let (uas, mut engine, mut events, id) = dial(ip, identity.fingerprint()).await;
    let invite = uas.requests("INVITE").pop().unwrap();
    assert!(invite.contains("UDP/TLS/RTP/SAVPF") && invite.contains("a=setup:actpass"));
    assert!(!invite.contains("a=crypto"), "{invite}");

    let certificate = identity.fingerprint().to_string();
    let before = report(&mut engine, &mut events).await;
    assert_eq!(before.media.path.encryption, AudioEncryption::AwaitingKeys);
    let keys = shake(&uas, identity, Role::Client, &sdp_of(&invite)).await;
    while next_call(&mut events).await != (id, CallEvent::Encrypted(KeyExchange::Dtls)) {}
    let after = report(&mut engine, &mut events).await;
    let encryption = AudioEncryption::On {
        keys: KeyExchange::Dtls,
        suite: keys.local.suite.name(),
    };
    assert_eq!(after.media.path.encryption, encryption);
    assert_eq!(after.sdp_profile, "UDP/TLS/RTP/SAVPF");
    let parties = DtlsParties {
        we_open: false,
        our_fingerprint: sdp_of(&invite).dtls.unwrap().fingerprint.to_string(),
        their_fingerprint: certificate,
    };
    assert_eq!(after.dtls, Some(parties));
    let mut theirs = Srtp::new(&keys.remote);
    assert_eq!(next_audio(&uas, &mut theirs).await.payload_type, 8);

    for held in [true, false] {
        engine
            .send(SipCommand::SetHold { call_id: id, held })
            .unwrap();
        let count = if held { 1 } else { 2 };
        uas.until("a re-INVITE", |u| reinvites(u).len() == count)
            .await;
    }
    let again = sdp_of(&reinvites(&uas)[1]);
    assert_eq!(
        again.dtls.unwrap().fingerprint,
        sdp_of(&invite).dtls.unwrap().fingerprint,
        "the certificate stays"
    );
    next_audio(&uas, &mut theirs).await;
    engine.hangup(id).unwrap();
    while next_call(&mut events).await != (id, CallEvent::Ended(CallEnd::LocalHangup)) {}
}

#[tokio::test]
async fn a_far_end_with_another_certificate_loses_the_call() {
    let (uas, _engine, mut events, id) = dial(V4, Fingerprint::of(b"somebody else")).await;
    let engine = sdp_of(&uas.requests("INVITE").pop().unwrap());
    let theirs = engine.dtls.as_ref().unwrap().fingerprint;
    let identity = Identity::generate(DtlsCertificate::Ecdsa).unwrap();
    let mut handshake = Handshake::new(identity, Role::Client, theirs, Instant::now()).unwrap();
    let (socket, to) = (uas.rtp_socket(), (engine.addr, engine.port));
    let far_end = async {
        let mut buf = [0u8; 2048];
        let mut out = handshake.advance(Instant::now()).unwrap().datagrams;
        loop {
            for datagram in out.drain(..) {
                socket.send_to(&datagram, to).await.unwrap();
            }
            let (len, from) = hear(&socket, &mut buf).await.unwrap();
            if from != to.into() || is_check(&buf[..len]) {
                continue;
            }
            assert!((20..=63).contains(&buf[0]), "no audio for a stranger");
            if let Ok(progress) = handshake.receive(&buf[..len], Instant::now()) {
                out = progress.datagrams;
            }
        }
    };
    let ended = tokio::select! {
        () = far_end => unreachable!(),
        event = next_call(&mut events) => event,
    };
    assert_eq!(ended.0, id);
    assert!(
        matches!(&ended.1, CallEvent::Ended(CallEnd::Failed(why)) if why.contains("certificate") || why.contains("not who")),
        "{ended:?}"
    );
    uas.until("BYE", |u| !u.requests("BYE").is_empty()).await;
}

/// A caller with `identity` reaches a line with these settings. Gives the handshake as the engine
/// sent it.
async fn call_in(ip: IpAddr, identity: Identity, mode: SrtpMode, ours: DtlsCertificate) -> Vec<u8> {
    let uas = Uas::start_on(ip, Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let mut line = line(&uas);
    line.srtp = mode;
    line.dtls_certificate = ours;
    registered_as(&line, &mut engine, &mut events).await;

    let mut offer = AudioSdp::offer(uas.addr.ip(), uas.rtp_port(), &[Codec::Pcma]);
    protection::offer(&mut offer, SrtpMode::Dtls, Some(&identity)).unwrap();
    uas.invite_engine_sdp("dtls-in", "", &offer.render(Origin::new(5, offer.addr), 5))
        .await;
    let (id, event) = next_call(&mut events).await;
    assert!(matches!(event, CallEvent::Incoming { .. }));
    engine.answer(id, audio()).unwrap();
    assert_eq!(next_call(&mut events).await, (id, CallEvent::Answered));

    uas.until("200", |u| u.responses().iter().any(|r| is_accepted(r)))
        .await;
    let ok = uas
        .responses()
        .into_iter()
        .find(|r| is_accepted(r))
        .unwrap();
    assert!(
        ok.contains("UDP/TLS/RTP/SAVPF 8") && ok.contains("a=setup:active"),
        "{ok}"
    );
    let (keys, heard) = shake_and_listen(&uas, identity, Role::Server, &sdp_of(&ok)).await;
    assert_eq!(
        next_call(&mut events).await,
        (id, CallEvent::Encrypted(KeyExchange::Dtls))
    );
    let packet = next_audio(&uas, &mut Srtp::new(&keys.remote)).await;
    assert_eq!(packet.payload_type, 8);
    heard
}

/// Whether the certificate in this handshake has an RSA key (RFC 8017 appendix A.1). DTLS 1.2 shows
/// certificates in the clear.
fn shows_rsa(handshake: &[u8]) -> bool {
    let rsa_key = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, 1];
    handshake.windows(rsa_key.len()).any(|at| at == rsa_key)
}

/// The offer decides here: a line with optional encryption takes DTLS too. Its choice of a
/// certificate cannot be seen in the settings, so it does not count.
#[tokio::test]
async fn a_line_that_is_not_set_to_dtls_answers_a_dtls_call_with_an_ecdsa_certificate() {
    for ours in DtlsCertificate::ALL {
        let identity = Identity::generate(DtlsCertificate::Ecdsa).unwrap();
        let shown = call_in(V4, identity, SrtpMode::Optional, ours).await;
        assert!(!shows_rsa(&shown), "{ours:?}");
    }
}

/// Here the engine opens the handshake.
#[tokio::test]
async fn an_incoming_call_takes_an_rsa_far_end_and_shows_what_the_line_is_set_to() {
    for ours in DtlsCertificate::ALL {
        let identity = Identity::generate(DtlsCertificate::Rsa).unwrap();
        let shown = call_in(V4, identity, SrtpMode::Dtls, ours).await;
        assert_eq!(shows_rsa(&shown), ours == DtlsCertificate::Rsa, "{ours:?}");
    }
}

/// Here the far end opens it.
#[tokio::test]
async fn an_outgoing_call_takes_an_rsa_far_end_and_shows_what_the_line_is_set_to() {
    for (theirs, ours) in [
        (DtlsCertificate::Rsa, DtlsCertificate::Ecdsa),
        (DtlsCertificate::Rsa, DtlsCertificate::Rsa),
        (DtlsCertificate::Ecdsa, DtlsCertificate::Rsa),
    ] {
        let identity = Identity::generate(theirs).unwrap();
        let (uas, _engine, mut events, id) = dial_with(V4, identity.fingerprint(), ours).await;
        let engine = sdp_of(&uas.requests("INVITE").pop().unwrap());
        let (keys, shown) = shake_and_listen(&uas, identity, Role::Client, &engine).await;
        assert_eq!(
            next_call(&mut events).await,
            (id, CallEvent::Encrypted(KeyExchange::Dtls))
        );
        let packet = next_audio(&uas, &mut Srtp::new(&keys.remote)).await;
        assert_eq!(packet.payload_type, 8);
        assert_eq!(shows_rsa(&shown), ours == DtlsCertificate::Rsa, "{ours:?}");
    }
}

#[tokio::test]
async fn a_dtls_line_refuses_a_plain_call_with_488_and_hangs_up_on_a_plain_answer() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered_as(&line(&uas), &mut engine, &mut events).await;
    uas.invite_engine("plain-in").await;
    let refused = |r: &String| r.starts_with("SIP/2.0 488");
    uas.until("488", |u| u.responses().iter().any(refused))
        .await;

    let id = engine.dial(&line(&uas), "200", audio()).unwrap();
    assert_eq!(next_call(&mut events).await, (id, CallEvent::Ringing));
    let (_, event) = next_call(&mut events).await;
    assert!(
        matches!(&event, CallEvent::Ended(CallEnd::Failed(why)) if why.contains("DTLS")),
        "{event:?}"
    );
    uas.until("BYE", |u| !u.requests("BYE").is_empty()).await;
}
