//! A session that goes on over another socket.

use super::*;
use crate::DtlsCertificate;
use crate::media::rtp::socket::hear;
use crate::media::security::dtls::{Handshake, Identity, Role};

/// Speaks until the other side has nobody to hear it.
fn speak(mic: mpsc::Sender<Vec<i16>>) {
    tokio::spawn(async move {
        while mic.send(loud_frame(Codec::Pcmu)).await.is_ok() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
}

#[tokio::test]
async fn the_stream_its_keys_and_its_reports_go_on_over_the_new_socket() {
    let (ours, far_rtp, far_rtcp) = facing_a_far_end().await;
    let ((send, receive), (_, mut theirs)) = secure_pair();
    let remote = far_rtp.local_addr().unwrap();
    let (session, _mic, _spk) = start_with(ours, remote, Codec::Pcmu, 0, Some((send, receive)));

    let mut buf = [0u8; MAX_DATAGRAM];
    let (len, _) = timeout(WAIT, hear(&far_rtp, &mut buf))
        .await
        .unwrap()
        .unwrap();
    let before = Packet::parse(&theirs.unprotect(&buf[..len]).unwrap()).unwrap();

    let next = socket_with_room_for_rtcp().await;
    let port = next.local_addr().unwrap().port();
    session.replace_socket(next);
    let after = timeout(WAIT, async {
        loop {
            let (len, from) = hear(&far_rtp, &mut buf).await.unwrap();
            let plain = theirs.unprotect(&buf[..len]).expect("the same keys");
            if from.port() == port {
                return Packet::parse(&plain).unwrap();
            }
        }
    });
    let after = after.await.expect("audio from the new socket");
    assert_eq!(after.ssrc, before.ssrc, "the same stream");
    let reported = timeout(WAIT, async {
        while hear(&far_rtcp, &mut buf).await.unwrap().1.port() != port + 1 {}
    });
    reported.await.expect("a report from beside the new socket");
    session.stop().await;
}

#[tokio::test]
async fn the_source_of_the_audio_is_learned_anew() {
    let (ours, far, _far_rtcp) = facing_a_far_end().await;
    // The far end is somewhere else than its SDP says, and in the new network somewhere else again.
    let announced = SocketAddr::from(([127, 0, 0, 1], 9));
    let first = UdpSocket::bind(("127.0.0.1", 0)).await.unwrap();
    let at = ours.local_addr().unwrap();
    let (session, _mic, _spk) = start(ours, announced, Codec::Pcmu, 0);
    let mut packet = vec![0xff; 172];
    packet[..12].copy_from_slice(&[0x80, 0, 0, 1, 0, 0, 0, 160, 1, 2, 3, 4]);
    let mut buf = [0u8; MAX_DATAGRAM];
    first.send_to(&packet, at).await.unwrap();
    timeout(WAIT, hear(&first, &mut buf))
        .await
        .expect("found")
        .unwrap();

    let next = socket_with_room_for_rtcp().await;
    let at = next.local_addr().unwrap();
    session.replace_socket(next);
    // The command comes first: the session is one task.
    session.statistics().await.unwrap();
    packet[3] = 2;
    far.send_to(&packet, at).await.unwrap();
    timeout(WAIT, hear(&far, &mut buf))
        .await
        .expect("found again")
        .unwrap();
    session.stop().await;
}

struct Side {
    session: MediaSession,
    heard: mpsc::Receiver<Vec<i16>>,
    ours: IceDescription,
    local: SocketAddr,
    we_offered: bool,
}

impl Side {
    /// Goes to a socket over IPv6; the other side has to be told.
    async fn move_to_ipv6(&mut self) {
        let socket = UdpSocket::bind("[::1]:0").await.unwrap();
        self.local = socket.local_addr().unwrap();
        self.ours = IceDescription::ours(self.local, None, &[]).unwrap();
        self.session.replace_socket(socket);
    }

    fn hears_about(&self, theirs: &IceDescription) {
        self.session.restart_ice(IceTerms {
            ours: self.ours.clone(),
            theirs: theirs.clone(),
            local: self.local,
            we_offered: self.we_offered,
        });
    }

    async fn assert_hears(&mut self) {
        while self.heard.try_recv().is_ok() {}
        let loud = async {
            while self
                .heard
                .recv()
                .await
                .unwrap()
                .iter()
                .all(|s| s.abs() < 3000)
            {}
        };
        timeout(WAIT, loud).await.expect("the audio arrives");
    }
}

/// Two sides that look for their way with ICE and make their keys with DTLS.
async fn connected() -> (Side, Side) {
    let [a, b] = [(); 2].map(|()| Identity::generate(DtlsCertificate::Ecdsa).unwrap());
    let (of_a, of_b) = (a.fingerprint(), b.fingerprint());
    let (socket_a, socket_b) = pair().await;
    let at = |socket: &UdpSocket| socket.local_addr().unwrap();
    let (at_a, at_b) = (at(&socket_a), at(&socket_b));
    let ours = |local| IceDescription::ours(local, None, &[]).unwrap();
    let (ice_a, ice_b) = (ours(at_a), ours(at_b));
    let start = |socket,
                 remote,
                 (identity, role, expected),
                 ours: &IceDescription,
                 theirs: &IceDescription| {
        let now = std::time::Instant::now();
        let we_offered = role == Role::Server;
        let local = if we_offered { at_a } else { at_b };
        let (mic, mic_rx) = mpsc::channel(8);
        let (speaker, heard) = mpsc::channel(64);
        let config = SessionConfig {
            socket,
            remote,
            rtcp_port: None,
            rtcp_mux: true,
            codec: Codec::Pcmu,
            payload_type: 0,
            dtmf: None,
            security: Security::Dtls(Box::new(
                Handshake::new(identity, role, expected, now).unwrap(),
            )),
            ice: Some(IceTerms {
                ours: ours.clone(),
                theirs: theirs.clone(),
                local,
                we_offered,
            }),
        };
        speak(mic);
        Side {
            session: MediaSession::start(config, mic_rx, speaker),
            heard,
            ours: ours.clone(),
            local,
            we_offered,
        }
    };
    let side_a = start(
        socket_a.into(),
        at_b,
        (a, Role::Server, of_b),
        &ice_a,
        &ice_b,
    );
    let side_b = start(
        socket_b.into(),
        at_a,
        (b, Role::Client, of_a),
        &ice_b,
        &ice_a,
    );
    (side_a, side_b)
}

#[tokio::test]
async fn ice_finds_the_way_over_ipv6_and_the_keys_of_dtls_stay() {
    let (mut a, mut b) = connected().await;
    a.assert_hears().await;
    b.assert_hears().await;
    a.move_to_ipv6().await;
    b.move_to_ipv6().await;
    a.hears_about(&b.ours);
    b.hears_about(&a.ours);
    let chosen = timeout(WAIT, async {
        loop {
            if let Some(pair) = a.session.selected_pair(&a.ours) {
                return pair;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    });
    let chosen = chosen.await.expect("a new way");
    assert_eq!((chosen.ours.addr(), chosen.theirs), (a.local, b.local));
    a.assert_hears().await;
    b.assert_hears().await;
    assert_eq!((a.session.failure(), b.session.failure()), (None, None));
}
