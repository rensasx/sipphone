use super::*;

#[test]
fn packet_round_trips() {
    let p = Packet {
        marker: true,
        payload_type: 9,
        seq: 65535,
        timestamp: 0xdead_beef,
        ssrc: 7,
        payload: vec![1, 2, 3],
    };
    assert_eq!(Packet::parse(&p.encode()), Some(p));
}

#[test]
fn parse_skips_csrc_extension_and_padding() {
    let mut d = vec![0x80 | 0x20 | 0x10 | 1, 0, 0, 1, 0, 0, 0, 2, 0, 0, 0, 3];
    d.extend_from_slice(&[0, 0, 0, 9]); // one CSRC
    d.extend_from_slice(&[0xbe, 0xde, 0, 1, 0, 0, 0, 0]); // extension with one word
    d.extend_from_slice(&[0xaa, 0xbb, 0, 0, 2]); // payload + 2 padding bytes
    assert_eq!(Packet::parse(&d).unwrap().payload, vec![0xaa, 0xbb, 0]);
}

#[test]
fn non_rtp_datagrams_are_rejected() {
    assert_eq!(Packet::parse(&[0x80; 5]), None);
    assert_eq!(Packet::parse(&[0x00; 20]), None); // version 0 (STUN-like)
    assert_eq!(
        Packet::parse(&[0x80 | 0x20, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 50]),
        None
    ); // bad padding
}

#[test]
fn dtmf_event_round_trips_and_maps_keys() {
    let e = DtmfEvent {
        event: DtmfEvent::code_of('#').unwrap(),
        end: true,
        volume: 10,
        duration: 1600,
    };
    assert_eq!(DtmfEvent::parse(&e.encode()), Some(e));
    assert_eq!(e.encode(), vec![11, 0x8a, 0x06, 0x40]);
    assert_eq!(DtmfEvent::code_of('d'), Some(15));
    assert_eq!(DtmfEvent::code_of('x'), None);
}

fn drain(jb: &mut JitterBuffer, n: usize) -> Vec<Playout> {
    (0..n).map(|_| jb.pop()).collect()
}

#[test]
fn jitter_buffer_waits_for_depth_then_plays_in_order() {
    let mut jb = JitterBuffer::new(2);
    jb.push(10, vec![10]);
    assert_eq!(jb.pop(), Playout::Packet(vec![10])); // first packet defines the start
    jb.push(12, vec![12]);
    jb.push(11, vec![11]); // reordered
    assert_eq!(
        drain(&mut jb, 3),
        vec![
            Playout::Packet(vec![11]),
            Playout::Packet(vec![12]),
            Playout::Empty
        ]
    );
}

#[test]
fn a_gap_is_reported_lost_once_later_packets_have_piled_up() {
    let mut jb = JitterBuffer::new(2);
    jb.push(1, vec![1]);
    assert_eq!(jb.pop(), Playout::Packet(vec![1]));
    jb.push(3, vec![3]);
    assert_eq!(jb.pop(), Playout::Empty); // 2 may still arrive
    jb.push(4, vec![4]);
    assert_eq!(
        drain(&mut jb, 3),
        vec![
            Playout::Lost,
            Playout::Packet(vec![3]),
            Playout::Packet(vec![4])
        ]
    );
}

#[test]
fn sequence_wraparound_and_late_duplicates_are_handled() {
    let mut jb = JitterBuffer::new(1);
    jb.push(65534, vec![1]);
    jb.push(65535, vec![2]);
    jb.push(0, vec![3]);
    assert_eq!(
        drain(&mut jb, 3),
        vec![
            Playout::Packet(vec![1]),
            Playout::Packet(vec![2]),
            Playout::Packet(vec![3])
        ]
    );
    jb.push(65535, vec![9]); // late duplicate
    assert_eq!(jb.pop(), Playout::Empty);
}

#[test]
fn a_stream_restart_far_away_resyncs() {
    let mut jb = JitterBuffer::new(1);
    jb.push(100, vec![1]);
    assert_eq!(jb.pop(), Playout::Packet(vec![1]));
    jb.push(30000, vec![2]);
    assert_eq!(jb.pop(), Playout::Packet(vec![2]));
}

fn stats_after(packets: &[(u16, u32, u32)]) -> RxStats {
    let mut stats = RxStats::default();
    for &(seq, ts, arrival) in packets {
        stats.update((7, true), seq, ts, arrival);
    }
    stats
}

#[test]
fn a_clean_stream_has_no_loss_and_no_jitter() {
    let packets: Vec<_> = (0..50u32)
        .map(|n| (n as u16, n * 160, n * 160 + 7))
        .collect();
    let stats = stats_after(&packets);
    assert_eq!(
        (stats.received(), stats.expected(), stats.lost()),
        (50, 50, 0)
    );
    assert!(stats.jitter_ms(8000) < 0.001);
}

#[test]
fn missing_sequence_numbers_are_counted_as_lost() {
    let stats = stats_after(&[(10, 0, 0), (11, 160, 160), (14, 640, 640), (15, 800, 800)]);
    assert_eq!(
        (stats.expected(), stats.received(), stats.lost()),
        (6, 4, 2)
    );
}

#[test]
fn a_late_packet_fills_its_gap_and_a_duplicate_is_not_loss() {
    let stats = stats_after(&[(1, 0, 0), (3, 320, 320), (2, 160, 340)]);
    assert_eq!(stats.lost(), 0);
    let dup = stats_after(&[(1, 0, 0), (2, 160, 160), (2, 160, 161)]);
    assert_eq!((dup.expected(), dup.lost()), (2, 0));
}

#[test]
fn the_sequence_number_wrapping_is_not_loss() {
    let stats = stats_after(&[
        (65534, 0, 0),
        (65535, 160, 160),
        (0, 320, 320),
        (1, 480, 480),
    ]);
    assert_eq!((stats.expected(), stats.lost()), (4, 0));
}

#[test]
fn jitter_follows_the_rfc_smoothing() {
    // One packet 80 ticks late: the first difference is 80, so jitter is 80 / 16 = 5 ticks.
    let stats = stats_after(&[(0, 0, 0), (1, 160, 240)]);
    assert!(
        (stats.jitter_ms(8000) - 0.625).abs() < 1e-9,
        "{}",
        stats.jitter_ms(8000)
    );
    // It decays when the stream settles: 5 - 5/16 after one more on-time packet pair.
    let settled = stats_after(&[(0, 0, 0), (1, 160, 240), (2, 320, 400)]);
    assert!(settled.jitter_ms(8000) < stats.jitter_ms(8000) * 1.0001);
}

/// A PBX that connects the call to somebody else may go on with the same SSRC.
#[test]
fn timestamps_that_start_anew_in_the_same_stream_are_no_jitter() {
    let mut packets: Vec<_> = (0..50u16)
        .map(|n| (n, u32::from(n) * 160, u32::from(n) * 160))
        .collect();
    packets.extend((50..100u16).map(|n| {
        let sent = u32::from(n) * 160;
        (n, sent.wrapping_add(3_000_000_000), sent)
    }));
    let stats = stats_after(&packets);
    assert_eq!(stats.jitter_ticks(), 0);
    assert_eq!(stats.lost(), 0);
}

#[test]
fn a_long_delay_in_the_network_is_still_jitter() {
    // The second packet comes a second late.
    let stats = stats_after(&[(0, 0, 0), (1, 160, 160 + 8000)]);
    assert_eq!(stats.jitter_ticks(), 500);
}

#[test]
fn timestamp_wrapping_does_not_make_jitter() {
    let near_end = u32::MAX - 100;
    let stats = stats_after(&[
        (0, near_end, 10),
        (1, near_end.wrapping_add(160), 170),
        (2, near_end.wrapping_add(320), 330),
    ]);
    assert!(stats.jitter_ms(8000) < 0.001, "{}", stats.jitter_ms(8000));
}

#[test]
fn the_packet_behind_a_gap_can_be_looked_at() {
    let mut buffer = JitterBuffer::new(1);
    for seq in [1, 3, 6] {
        buffer.push(seq, vec![seq as u8]);
    }
    assert_eq!(buffer.pop(), Playout::Packet(vec![1]));
    assert_eq!(buffer.pop(), Playout::Lost);
    assert_eq!(buffer.peek(), Some(&[3][..]));
    assert_eq!(buffer.pop(), Playout::Packet(vec![3]));
    assert_eq!(buffer.pop(), Playout::Lost);
    assert_eq!(buffer.peek(), None, "the next one is lost too");
}

mod stream_change_tests {
    use super::super::*;

    #[test]
    fn a_new_ssrc_starts_a_fresh_run_without_inventing_loss_or_jitter() {
        let mut stats = RxStats::default();
        for n in 0..50u32 {
            stats.update((1, true), n as u16, n * 160, n * 160);
        }
        // The far end re-bridged the call: new SSRC, random sequence number and timestamp.
        for n in 0..50u32 {
            stats.update(
                (2, true),
                40_000 + n as u16,
                9_000_000 + n * 160,
                50 * 160 + n * 160,
            );
        }
        assert_eq!(stats.received(), 100);
        assert_eq!(stats.lost(), 0);
        assert!(stats.jitter_ms(8000) < 1.0);
    }

    #[test]
    fn digit_packets_count_for_loss_but_not_for_jitter() {
        let mut stats = RxStats::default();
        stats.update((1, true), 1, 160, 160);
        stats.update((1, false), 2, 320, 9_999);
        stats.update((1, false), 3, 320, 19_999);
        stats.update((1, true), 4, 480, 480);
        assert_eq!(stats.lost(), 0);
        assert!(stats.jitter_ms(8000) < 1.0);
    }
}

#[test]
fn adaptive_jitter_buffer_grows_quickly_and_shrinks_after_calm() {
    let mut jb = JitterBuffer::new(MIN_JITTER_DEPTH);
    assert_eq!(jb.depth(), MIN_JITTER_DEPTH);
    jb.adapt(45.0);
    assert_eq!(jb.depth(), 6);
    for _ in 0..49 {
        jb.adapt(0.0);
    }
    assert_eq!(jb.depth(), 6, "hysteresis holds depth during short calm");
    jb.adapt(0.0);
    assert_eq!(jb.depth(), 5);
}

#[test]
fn plc_conceals_with_decay_and_fades_to_silence() {
    let mut plc = Plc::default();
    let frame: Vec<i16> = (0..160)
        .map(|i| ((i as f32 * 0.25).sin() * 8000.0) as i16)
        .collect();
    plc.record(&frame);
    let first = plc.conceal(160);
    assert!(first.iter().any(|&s| s != 0));
    for _ in 0..5 {
        let _ = plc.conceal(160);
    }
    let after_limit = plc.conceal(160);
    assert!(after_limit.iter().all(|&s| s == 0));
}
