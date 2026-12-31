use super::*;
use crate::media::sdp::candidates::IceDescription;
use crate::media::sdp::certificate::Fingerprint;
use crate::media::security::dtls::{Identity, Role};
use crate::{DtlsCertificate, IceCandidate, IceState};
use tokio::net::UdpSocket;

async fn plain_wire() -> (Wire, UdpSocket) {
    let ours = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let far = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let at = far.local_addr().unwrap();
    (
        Wire::new(ours.into(), at, None, true, Security::Plain, None),
        far,
    )
}

#[test]
fn the_first_byte_tells_what_a_datagram_is() {
    // RFC 7983 section 7.
    for (first, kind) in [
        (0, Kind::Stun),
        (3, Kind::Stun),
        (4, Kind::Media),
        (19, Kind::Media),
        (20, Kind::Dtls),
        (63, Kind::Dtls),
        (64, Kind::Media),
        (128, Kind::Media),
        (191, Kind::Media),
    ] {
        assert_eq!(Kind::of(&[first]), kind, "{first}");
    }
    assert_eq!(Kind::of(&[]), Kind::Media);
}

#[tokio::test]
async fn a_quiet_call_keeps_the_nat_open() {
    let (mut wire, far) = plain_wire().await;
    wire.advance().await;
    let mut buf = [0u8; 64];
    assert!(far.try_recv(&mut buf).is_err(), "nothing is due yet");

    assert!(!wire.needs_filler());

    wire.link.last_sent -= KEEP_ALIVE;
    assert!(wire.due() <= Instant::now());
    wire.advance().await;
    assert!(
        far.try_recv(&mut buf).is_err(),
        "no STUN for a far end without ICE"
    );
    assert!(wire.needs_filler());
    assert!(wire.due() > Instant::now(), "the next one is due later");
    assert!(!wire.needs_filler());
}

#[tokio::test]
async fn a_report_on_the_shared_port_keeps_the_nat_open_as_well() {
    let (mut wire, _far) = plain_wire().await;
    wire.link.last_sent -= KEEP_ALIVE;
    assert!(wire.send_rtcp(vec![0x80, 201, 0, 1, 0, 0, 0, 1]).await);
    assert!(!wire.needs_filler());
}

#[tokio::test]
async fn a_call_whose_audio_is_switched_off_sends_nothing_at_all() {
    let (mut wire, far) = plain_wire().await;
    wire.set_closed(true);
    wire.link.last_sent -= KEEP_ALIVE;
    assert!(wire.due() > Instant::now(), "there is nothing to do");
    wire.advance().await;
    assert!(!wire.needs_filler());
    assert!(!wire.send(vec![0x80; 20]).await);
    assert!(!wire.send_rtcp(vec![0x80, 201, 0, 1, 0, 0, 0, 1]).await);
    assert!(far.try_recv(&mut [0u8; 64]).is_err());

    wire.set_closed(false);
    assert!(wire.send(vec![0x80; 20]).await);
}

fn dtls(role: Role) -> Security {
    let identity = Identity::generate(DtlsCertificate::Ecdsa).unwrap();
    let expected = Fingerprint::of(b"the far end");
    let handshake = Handshake::new(identity, role, expected, Instant::now()).unwrap();
    Security::Dtls(Box::new(handshake))
}

async fn dtls_wire(role: Role) -> (Wire, UdpSocket) {
    let ours = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let far = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let at = far.local_addr().unwrap();
    (
        Wire::new(ours.into(), at, None, true, dtls(role), None),
        far,
    )
}

/// RFC 5763 section 6.7.2.
#[tokio::test]
async fn the_side_that_waits_for_the_handshake_opens_the_way_with_one_check() {
    let (mut wire, far) = dtls_wire(Role::Server).await;
    assert!(wire.due() <= Instant::now(), "at once");
    wire.advance().await;
    let mut buf = [0u8; 64];
    let len = far.recv(&mut buf).await.unwrap();
    assert_eq!(
        (len, &buf[..8]),
        (20, &[0, 1, 0, 0, 0x21, 0x12, 0xa4, 0x42][..])
    );
    wire.advance().await;
    assert!(far.try_recv(&mut buf).is_err(), "only one");

    let (mut wire, far) = dtls_wire(Role::Client).await;
    wire.advance().await;
    let len = far.recv(&mut [0u8; 2048]).await.unwrap();
    assert!(len > 100, "the other side begins with the handshake");
}

#[tokio::test]
async fn a_check_is_answered_as_long_as_the_handshake_runs() {
    let check = Query::new().unwrap();
    for role in [Role::Client, Role::Server] {
        let (mut wire, far) = dtls_wire(role).await;
        let from = far.local_addr().unwrap();
        assert!(wire.signal(Kind::Stun, &check.request(), from.into()).await);
        let mut buf = [0u8; 64];
        let len = far.recv(&mut buf).await.unwrap();
        assert_eq!(check.read(&buf[..len]), Some(from));
    }
    let (mut wire, far) = plain_wire().await;
    let from = far.local_addr().unwrap();
    assert!(!wire.signal(Kind::Stun, &check.request(), from.into()).await);
}

#[tokio::test]
async fn a_stun_server_is_asked_on_the_socket_of_the_call() {
    let (mut wire, server) = plain_wire().await;
    let at = server.local_addr().unwrap();
    let (reply, address) = oneshot::channel();
    wire.ask_address(at, reply).await;
    let mut buf = [0u8; 64];
    server.recv(&mut buf).await.unwrap();
    let mut answer = buf[..20].to_vec();
    (answer[0], answer[3]) = (1, 12);
    answer.extend_from_slice(&[0, 1, 0, 8, 0, 1, 0x1f, 0x90, 203, 0, 113, 7]);
    assert!(wire.signal(Kind::Stun, &answer, at.into()).await);
    assert_eq!(address.await.unwrap(), "203.0.113.7:8080".parse().unwrap());
    assert!(
        !wire.signal(Kind::Stun, &answer, at.into()).await,
        "asked once"
    );
}

#[tokio::test]
async fn the_statistics_follow_the_search_for_a_way() {
    let (ours, far) = (
        UdpSocket::bind("127.0.0.1:0").await.unwrap(),
        UdpSocket::bind("127.0.0.1:0").await.unwrap(),
    );
    let (local, at) = (ours.local_addr().unwrap(), far.local_addr().unwrap());
    let ours_said = IceDescription::ours(local, None, &[]).unwrap();
    let theirs_said = IceDescription::ours(at, None, &[]).unwrap();
    let terms = |ours: &IceDescription, theirs: &IceDescription, local, we_offered| IceTerms {
        ours: ours.clone(),
        theirs: theirs.clone(),
        local,
        we_offered,
    };
    let mut wire = Wire::new(
        ours.into(),
        at,
        None,
        true,
        Security::Plain,
        Some(&terms(&ours_said, &theirs_said, local, true)),
    );
    let mut other = Ice::new(&terms(&theirs_said, &ours_said, at, false));
    assert_eq!(wire.ice_state(), IceState::Checking);

    let mut buf = [0u8; 2048];
    for _ in 0..200 {
        wire.advance().await;
        for (datagram, to) in other.advance(Instant::now()) {
            far.send_to(&datagram, to.far).await.unwrap();
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
        while let Ok((len, from)) = far.try_recv_from(&mut buf) {
            other.receive(&buf[..len], from.into(), Instant::now());
        }
        while let Ok(Ok((len, from))) =
            tokio::time::timeout(Duration::from_millis(5), wire.receive(&mut buf)).await
        {
            let (data, from) = wire.unwrap(&buf[..len], &from).expect("no relay");
            wire.signal(Kind::Stun, data, from).await;
        }
        if wire.path().is_some() {
            break;
        }
    }
    let ours = Some(IceCandidate {
        kind: String::from("host"),
        address: local,
    });
    assert_eq!(wire.ice_state(), IceState::Connected { ours });

    // The audio goes on over the old way while a new one is looked for.
    let anew = IceDescription::ours(local, None, &[]).unwrap();
    wire.use_ice(&terms(&anew, &theirs_said, local, true));
    assert_eq!(wire.ice_state(), IceState::Connected { ours: None });
}
