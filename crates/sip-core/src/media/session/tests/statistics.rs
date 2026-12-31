//! What a session measures about itself.

use super::*;
use crate::{AudioEncryption, IceState, KeyExchange};

#[tokio::test]
async fn the_session_reports_loss_and_jitter_of_the_incoming_stream() {
    let (socket, sender, _sender_rtcp) = facing_a_far_end().await;
    let (session_addr, sender_addr) = (socket.local_addr().unwrap(), sender.local_addr().unwrap());
    let (session, _mic, _spk) = start(socket, sender_addr, Codec::Pcmu, 0);
    // Sequence numbers 3 and 4 never arrive.
    for seq in [1u16, 2, 5, 6] {
        let packet = Packet {
            marker: false,
            payload_type: 0,
            seq,
            timestamp: u32::from(seq) * 160,
            ssrc: 9,
            payload: vec![0xFF; 160],
        };
        sender
            .send_to(&packet.encode(), session_addr)
            .await
            .unwrap();
    }
    timeout(WAIT, async {
        while session.quality().received < 4 {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the packets arrive");
    let quality = session.quality();
    assert_eq!((quality.received, quality.lost), (4, 2));
    session.stop().await;
}

fn silent_packet(seq: u16, payload_type: u8) -> Vec<u8> {
    let packet = Packet {
        marker: false,
        payload_type,
        seq,
        timestamp: u32::from(seq) * 160,
        ssrc: 9,
        payload: vec![0xFF; 160],
    };
    packet.encode()
}

#[tokio::test]
async fn statistics_tell_the_path_the_losses_and_every_kind_of_fault() {
    let (socket, sender, _sender_rtcp) = facing_a_far_end().await;
    let (to, from) = (socket.local_addr().unwrap(), sender.local_addr().unwrap());
    let (session, _mic, _spk) = start(socket, from, Codec::Pcmu, 0);
    // 3, 4 and 5 are lost, 2 comes twice (which hides one loss, RFC 3550 A.3), 77 was not agreed, and one datagram is not RTP.
    for seq in [1, 2, 2, 6, 7] {
        sender.send_to(&silent_packet(seq, 0), to).await.unwrap();
    }
    sender.send_to(&silent_packet(8, 77), to).await.unwrap();
    sender.send_to(b"junk", to).await.unwrap();
    timeout(WAIT, async {
        while session.quality().received < 5 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("the packets arrive");
    tokio::time::sleep(Duration::from_millis(100)).await;

    let first = session.statistics().await.expect("running");
    let (path, received, errors) = (&first.path, &first.received, &first.errors);
    assert_eq!((path.remote, path.announced_remote), (from, from));
    assert_eq!((path.codec, path.payload_type), (Codec::Pcmu.name(), 0));
    assert_eq!(path.dtmf_payload_type, Some(101));
    assert_eq!(path.encryption, AudioEncryption::Off);
    assert_eq!(path.ice, IceState::Off);
    assert_eq!(received.ssrc, Some(9));
    assert_eq!(received.lost, 2);
    assert!(received.recent_lost_permille > 0 && received.lost_permille > 0);
    assert!(received.bytes >= 4 * 172 && received.recent_bits_per_sec > 0);
    assert!(received.silent_for.is_some());
    assert_eq!(first.buffer.duplicates, 1);
    assert_eq!(errors.unknown_payload, 1);
    assert_eq!(errors.malformed, 1);
    assert_eq!(errors.foreign_source, 0);
    assert_eq!(errors.decrypt_failed, 0);
    assert!(first.sent.packets > 0 && first.sent.bytes > first.sent.packets * 160);
    assert!(first.audio.microphone_gaps > 0, "nobody fed the microphone");

    // Nothing more came in: totals stay, "recent" is about the time since the last look.
    tokio::time::sleep(Duration::from_millis(60)).await;
    let second = session.statistics().await.expect("running");
    assert_eq!(second.received.lost, 2);
    assert_eq!(second.received.recent_lost_permille, 0);
    assert_eq!(second.received.recent_bits_per_sec, 0);
    assert!(second.sent.packets > first.sent.packets);
    session.stop().await;
}

#[tokio::test]
async fn statistics_name_the_encryption_and_count_what_fails_its_check() {
    let (ours, _theirs) = secure_pair();
    let in_use = ours.0.suite().name();
    let (socket, sender, _sender_rtcp) = facing_a_far_end().await;
    let (to, from) = (socket.local_addr().unwrap(), sender.local_addr().unwrap());
    let (session, _mic, _spk) = start_with(socket, from, Codec::Pcmu, 0, Some(ours));
    sender.send_to(&silent_packet(1, 0), to).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let statistics = session.statistics().await.expect("running");
    let AudioEncryption::On { keys, suite } = statistics.path.encryption else {
        panic!("{:?}", statistics.path.encryption);
    };
    assert_eq!((keys, suite), (KeyExchange::Sdes, in_use));
    assert_eq!(statistics.errors.decrypt_failed, 1);
    assert_eq!(statistics.errors.malformed, 0);
    assert_eq!(statistics.received.packets, 0);
    session.stop().await;
}

#[tokio::test]
async fn statistics_measure_how_loud_the_microphone_is() {
    let (socket, far, _far_rtcp) = facing_a_far_end().await;
    let (session, mic, _spk) = start(socket, far.local_addr().unwrap(), Codec::Pcmu, 0);
    mic.send(loud_frame(Codec::Pcmu)).await.unwrap();
    tokio::time::sleep(Duration::from_millis(80)).await;
    let first = session.statistics().await.expect("running");
    assert_eq!(first.audio.sent_peak, 6000);
    let second = session.statistics().await.expect("running");
    assert_eq!(second.audio.sent_peak, 0, "a peak covers one interval");
    session.stop().await;
}
