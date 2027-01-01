use super::*;

const US: u32 = 0xaabb_ccdd;
const THEM: u32 = 0x1122_3344;

fn wall(millis: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_800_000_000) + Duration::from_millis(millis)
}

/// What a receiver that got `received` of the first `first_seq..=last_seq` packets knows.
fn rx_of(ssrc: u32, seqs: impl IntoIterator<Item = u16>) -> RxStats {
    let mut rx = RxStats::default();
    for seq in seqs {
        rx.update(
            (ssrc, true),
            seq,
            u32::from(seq) * 160,
            u32::from(seq) * 160,
        );
    }
    rx
}

fn word(data: &[u8], at: usize) -> u32 {
    read_u32(data, at)
}

#[test]
fn a_receiver_report_has_the_layout_of_rfc_3550() {
    let mut rtcp = Rtcp::new(US);
    let rx = rx_of(THEM, 100..200);
    let wire = rtcp.report(&rx, Instant::now(), wall(0));
    // Header: version 2, one report block, receiver report, 7 words after the first.
    assert_eq!(wire[..4], [0x81, RECEIVER_REPORT, 0, 7]);
    assert_eq!(word(&wire, 4), US);
    let block = &wire[8..32];
    assert_eq!(word(block, 0), THEM);
    assert_eq!(block[4], 0, "nothing lost");
    assert_eq!(block[5..8], [0, 0, 0], "cumulative loss");
    assert_eq!(word(block, 8), 199, "highest sequence number");
    assert_eq!(word(block, 16), 0, "no sender report seen yet");
    assert_eq!(word(block, 20), 0);
}

#[test]
fn the_report_ends_with_our_name_padded_to_whole_words() {
    let mut rtcp = Rtcp::new(US);
    let wire = rtcp.report(&RxStats::default(), Instant::now(), wall(0));
    // Receiver report without a block: 8 bytes, then the description.
    assert_eq!(wire[..4], [0x80, RECEIVER_REPORT, 0, 1]);
    let sdes = &wire[8..];
    assert_eq!(sdes[..2], [0x81, SOURCE_DESCRIPTION]);
    assert_eq!(word(sdes, 4), US);
    assert_eq!(sdes[8], CNAME);
    let len = usize::from(sdes[9]);
    let name = format!("{}-aabbccdd", crate::APP_NAME);
    assert_eq!(&sdes[10..10 + len], name.as_bytes());
    assert_eq!(sdes.len() % 4, 0);
    assert_eq!(
        usize::from(u16::from_be_bytes([sdes[2], sdes[3]])) * 4 + 4,
        sdes.len()
    );
}

#[test]
fn once_we_have_sent_audio_the_report_is_a_sender_report() {
    let mut rtcp = Rtcp::new(US);
    for n in 0..3u32 {
        rtcp.sent(160, 1000 + n * 160);
    }
    let wire = rtcp.report(&RxStats::default(), Instant::now(), wall(500));
    assert_eq!(wire[..4], [0x80, SENDER_REPORT, 0, 6]);
    let seconds = word(&wire, 8);
    assert_eq!(u64::from(seconds), 1_800_000_000 + NTP_UNIX_OFFSET);
    assert_eq!(word(&wire, 12), 1 << 31, "half a second");
    assert_eq!(word(&wire, 16), 1000 + 2 * 160);
    assert_eq!(word(&wire, 20), 3, "packets");
    assert_eq!(word(&wire, 24), 480, "octets");
}

#[test]
fn half_the_packets_missing_is_reported_as_half() {
    let mut rtcp = Rtcp::new(US);
    let rx = rx_of(THEM, (0..100).step_by(2));
    let wire = rtcp.report(&rx, Instant::now(), wall(0));
    let block = &wire[8..32];
    // 49 of the 99 numbers up to the last one never came: 49 * 256 / 99.
    assert_eq!(block[4], 126, "fraction of 256");
    assert_eq!(block[5..8], [0, 0, 49], "cumulative loss");
}

#[test]
fn the_fraction_only_covers_the_time_since_the_last_report() {
    let mut rtcp = Rtcp::new(US);
    let mut rx = rx_of(THEM, (0..40).step_by(2));
    rtcp.report(&rx, Instant::now(), wall(0));
    for seq in 39..100 {
        rx.update(
            (THEM, true),
            seq,
            u32::from(seq) * 160,
            u32::from(seq) * 160,
        );
    }
    let wire = rtcp.report(&rx, Instant::now(), wall(5000));
    assert_eq!(wire[8 + 4], 0, "the second interval was clean");
}

#[test]
fn the_round_trip_comes_from_the_reports_that_cross() {
    let (mut a, mut b) = (Rtcp::new(US), Rtcp::new(THEM));
    let t0 = Instant::now();
    a.sent(160, 0);
    b.sent(160, 0);
    let a_stats = rx_of(THEM, 0..10);
    let b_stats = rx_of(US, 0..10);

    // A sends at 0 ms; B has it at 40 ms and answers at 140 ms (holding it for 100 ms).
    let from_a = a.report(&a_stats, t0, wall(0));
    let heard = b
        .read(&from_a, t0 + Duration::from_millis(40), wall(40))
        .expect("a's report is about b's stream");
    assert_eq!(
        heard.round_trip, None,
        "b has sent no report of its own yet"
    );
    let from_b = b.report(&b_stats, t0 + Duration::from_millis(140), wall(140));
    // It is back at A at 100 + 80 ms of travel: 180 ms after the start.
    let feedback = a
        .read(&from_b, t0 + Duration::from_millis(180), wall(180))
        .expect("a report about our stream");
    let trip = feedback.round_trip.expect("a round trip");
    // 180 ms in all, minus the 100 ms B held it: 80 ms on the wire (two ways).
    let error = trip.as_secs_f64() - 0.080;
    assert!(error.abs() < 0.001, "{trip:?}");
    assert_eq!(feedback.far_loss_permille, Some(0));
    assert_eq!(feedback.far_lost, Some(0));
}

#[test]
fn a_report_that_never_saw_our_sender_report_gives_no_round_trip() {
    let (mut a, mut b) = (Rtcp::new(US), Rtcp::new(THEM));
    let from_b = b.report(&rx_of(US, 0..10), Instant::now(), wall(0));
    let feedback = a.read(&from_b, Instant::now(), wall(10)).unwrap();
    assert_eq!(feedback.round_trip, None);
    assert_eq!(feedback.far_loss_permille, Some(0));
    assert_eq!(feedback.far_lost, Some(0));
}

#[test]
fn what_the_far_end_missed_is_reported_in_tenths_of_a_percent() {
    let mut a = Rtcp::new(US);
    let mut b = Rtcp::new(THEM);
    // B heard every fourth packet of A's stream.
    let from_b = b.report(&rx_of(US, (0..100).step_by(4)), Instant::now(), wall(0));
    let feedback = a.read(&from_b, Instant::now(), wall(0)).unwrap();
    assert_eq!(
        feedback.far_loss_permille,
        // 72 of 97 missing: 190 / 256 of the interval.
        Some(742)
    );
    assert_eq!(feedback.far_lost, Some(72));

    // Negative 24-bit cumulative lost (RFC 3550 §6.4.1, e.g. duplicate packets) clamps to 0.
    let mut neg = from_b.clone();
    // B has not sent RTP yet, so it emits a Receiver Report: block starts at offset 8, cumulative lost is [5..8].
    neg[8 + 5..8 + 8].copy_from_slice(&[0xff, 0xff, 0xfe]);
    let neg_fb = a.read(&neg, Instant::now(), wall(0)).unwrap();
    assert_eq!(neg_fb.far_lost, Some(0));
}

#[test]
fn reports_about_other_streams_are_not_ours() {
    let mut a = Rtcp::new(US);
    let mut b = Rtcp::new(THEM);
    let from_b = b.report(&rx_of(0x9999, 0..10), Instant::now(), wall(0));
    assert_eq!(a.read(&from_b, Instant::now(), wall(0)), None);
}

#[test]
fn a_clock_that_ran_backwards_is_not_a_round_trip() {
    let (mut a, mut b) = (Rtcp::new(US), Rtcp::new(THEM));
    let t0 = Instant::now();
    a.sent(160, 0);
    let from_a = a.report(&rx_of(THEM, 0..10), t0, wall(1000));
    b.read(&from_a, t0, wall(1000));
    let from_b = b.report(&rx_of(US, 0..10), t0, wall(1000));
    // Our clock now reads before we sent the report.
    let feedback = a.read(&from_b, t0, wall(0)).unwrap();
    assert_eq!(feedback.round_trip, None);
}

#[test]
fn goodbye_adds_a_bye_for_our_stream() {
    let mut rtcp = Rtcp::new(US);
    let wire = rtcp.goodbye(&RxStats::default(), Instant::now(), wall(0));
    let tail = &wire[wire.len() - 8..];
    assert_eq!(tail[..4], [0x81, GOODBYE, 0, 1]);
    assert_eq!(word(tail, 4), US);
}

#[test]
fn damaged_packets_are_ignored_without_a_panic() {
    let mut a = Rtcp::new(US);
    let mut b = Rtcp::new(THEM);
    let good = b.report(&rx_of(US, 0..10), Instant::now(), wall(0));
    let now = Instant::now();
    assert_eq!(a.read(&[], now, wall(0)), None);
    assert_eq!(a.read(&[0x81], now, wall(0)), None);
    // Wrong version.
    let mut bad = good.clone();
    bad[0] = 0x41;
    assert_eq!(a.read(&bad, now, wall(0)), None);
    // A length that runs past the datagram.
    let mut bad = good.clone();
    bad[3] = 200;
    assert_eq!(a.read(&bad, now, wall(0)), None);
    // Every truncation of a good packet, and every single-byte change, must be survived.
    for cut in 0..good.len() {
        a.read(&good[..cut], now, wall(0));
    }
    for at in 0..good.len() {
        let mut bad = good.clone();
        bad[at] ^= 0xff;
        a.read(&bad, now, wall(0));
    }
    assert!(a.read(&good, now, wall(0)).is_some());
}

#[test]
fn the_cumulative_loss_field_stays_inside_24_signed_bits() {
    let mut rtcp = Rtcp::new(US);
    // Far more packets than expected: loss goes negative but must not wrap.
    let mut rx = RxStats::default();
    for _ in 0..3 {
        rx.update((THEM, true), 5, 0, 0);
    }
    let wire = rtcp.report(&rx, Instant::now(), wall(0));
    assert_eq!(wire[13..16], [0xff, 0xff, 0xfe], "-2");
}

#[test]
fn xr_voip_metrics_round_trips_loss_and_rtt() {
    let mut sender = Rtcp::new(THEM);
    sender.feedback.round_trip = Some(Duration::from_millis(42));
    // rx_of(US, [0, 1, 2, 4]) -> 4 received of 5 expected (~20% loss).
    let wire = sender.report(&rx_of(US, [0, 1, 2, 4]), Instant::now(), wall(0));
    // Verify PT=207 (Extended Report) is appended in the compound packet.
    assert!(wire.windows(2).any(|w| w[1] == EXTENDED_REPORT));

    let mut receiver = Rtcp::new(US);
    let fb = receiver
        .read(&wire, Instant::now(), wall(0))
        .expect("XR parsed");
    assert_eq!(fb.round_trip, Some(Duration::from_millis(42)));
    assert!(fb.far_loss_permille.unwrap_or(0) >= 190);
}
