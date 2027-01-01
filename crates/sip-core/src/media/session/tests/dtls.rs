//! Sessions whose keys are made on their own socket.

use super::*;
use crate::media::rtp::socket::hear;
use crate::media::sdp::certificate::Fingerprint;
use crate::media::security::dtls::{Identity, Role};
use crate::media::session::Security;
use crate::{AudioEncryption, DtlsCertificate, KeyExchange};

const CODEC: Codec = Codec::Pcmu;

fn secured(socket: UdpSocket, remote: SocketAddr, handshake: Handshake) -> Started {
    let (mic_tx, mic_rx) = mpsc::channel(8);
    let (spk_tx, spk_rx) = mpsc::channel(64);
    let config = SessionConfig {
        socket: socket.into(),
        remote,
        rtcp_port: None,
        rtcp_mux: true,
        codec: CODEC,
        payload_type: 0,
        dtmf: None,
        security: Security::Dtls(Box::new(handshake)),
        ice: None,
    };
    (MediaSession::start(config, mic_rx, spk_tx), mic_tx, spk_rx)
}

fn handshake(identity: Identity, role: Role, expected: Fingerprint) -> Handshake {
    Handshake::new(identity, role, expected, std::time::Instant::now()).unwrap()
}

async fn until(what: &str, ready: impl Fn() -> bool) {
    timeout(WAIT, async {
        while !ready() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

#[tokio::test]
async fn audio_flows_once_the_handshake_has_made_the_keys() {
    let (client, server) = (
        Identity::generate(DtlsCertificate::Ecdsa).unwrap(),
        Identity::generate(DtlsCertificate::Ecdsa).unwrap(),
    );
    let (of_client, of_server) = (client.fingerprint(), server.fingerprint());
    let (sa, sb) = pair().await;
    let (at_a, at_b) = (sa.local_addr().unwrap(), sb.local_addr().unwrap());
    let (a, mic, _spk_a) = secured(sa, at_b, handshake(client, Role::Client, of_server));
    let (b, _mic_b, mut heard) = secured(sb, at_a, handshake(server, Role::Server, of_client));
    until("the keys", || a.is_encrypted() && b.is_encrypted()).await;

    tokio::spawn(async move {
        while mic.send(loud_frame(CODEC)).await.is_ok() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    timeout(WAIT, async {
        while heard.recv().await.unwrap().iter().all(|s| s.abs() < 3000) {}
    })
    .await
    .expect("the audio arrives");
    assert_eq!((a.failure(), b.failure()), (None, None));
    let statistics = a.statistics().await.unwrap();
    let encryption = AudioEncryption::On {
        keys: KeyExchange::Dtls,
        suite: "AEAD_AES_256_GCM",
    };
    assert_eq!(statistics.path.encryption, encryption);
}

#[tokio::test]
async fn the_wrong_certificate_ends_the_call_and_nothing_is_ever_sent_in_the_clear() {
    let (client, server) = (
        Identity::generate(DtlsCertificate::Ecdsa).unwrap(),
        Identity::generate(DtlsCertificate::Ecdsa).unwrap(),
    );
    let of_client = client.fingerprint();
    let (sa, far, _far_rtcp) = facing_a_far_end().await;
    let (at_a, at_far) = (sa.local_addr().unwrap(), far.local_addr().unwrap());
    let wrong = Fingerprint::of(b"somebody else");
    let (a, mic, _spk) = secured(sa, at_far, handshake(client, Role::Client, wrong));
    let statistics = a.statistics().await.unwrap();
    assert_eq!(statistics.path.encryption, AudioEncryption::AwaitingKeys);
    tokio::spawn(async move { while mic.send(loud_frame(CODEC)).await.is_ok() {} });

    let mut theirs = handshake(server, Role::Server, of_client);
    let mut buf = [0u8; MAX_DATAGRAM];
    while a.failure().is_none() {
        let received = timeout(Duration::from_millis(200), hear(&far, &mut buf)).await;
        let Ok(Ok((len, _))) = received else { continue };
        assert!(
            (20..=63).contains(&buf[0]),
            "only the handshake is on the wire"
        );
        let progress = theirs
            .receive(&buf[..len], std::time::Instant::now())
            .unwrap();
        for datagram in progress.datagrams {
            far.send_to(&datagram, at_a).await.unwrap();
        }
    }
    assert!(a.failure().unwrap().contains("not who the call says it is"));
    assert!(!a.is_encrypted());
    assert_eq!(a.stop().await.sent, 0);
}
