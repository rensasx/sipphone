//! RTCP between two sessions: reports, round trip and goodbye.

use super::*;
use crate::media::rtp::socket::hear;

async fn ssrc_heard_on(rtp: &UdpSocket) -> u32 {
    let mut buf = [0u8; MAX_DATAGRAM];
    loop {
        let (len, _) = timeout(WAIT, hear(rtp, &mut buf))
            .await
            .expect("the session sends audio")
            .unwrap();
        if let Some(packet) = Packet::parse(&buf[..len]) {
            return packet.ssrc;
        }
    }
}

/// What a far end that heard `ssrc` for a while would say about it.
fn report_about(far_end: &mut Rtcp, ssrc: u32) -> Vec<u8> {
    let mut heard = RxStats::default();
    for seq in 0..20u16 {
        heard.update(
            (ssrc, true),
            seq,
            u32::from(seq) * 160,
            u32::from(seq) * 160,
        );
    }
    far_end.report(&heard, std::time::Instant::now(), SystemTime::now())
}

async fn wait_for_round_trip(session: &MediaSession) -> MediaQuality {
    timeout(WAIT, async {
        loop {
            let quality = session.quality();
            if quality.round_trip_us.is_some() {
                return quality;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("the far end's report arrives")
}

#[tokio::test]
async fn rtcp_reports_cross_and_give_the_round_trip() {
    let socket = socket_with_room_for_rtcp().await;
    let session_ip = socket.local_addr().unwrap();
    let (far_rtp, far_rtcp) = far_end().await;
    let (session, _mic, _spk) = start(socket, far_rtp.local_addr().unwrap(), Codec::Pcmu, 0);
    let ssrc = ssrc_heard_on(&far_rtp).await;

    // The session's own report comes to the RTCP port next to the far end's RTP port.
    let mut buf = [0u8; MAX_DATAGRAM];
    let (len, _) = timeout(WAIT, hear(&far_rtcp, &mut buf))
        .await
        .expect("a report")
        .unwrap();
    let mut far = Rtcp::new(0x5151);
    far.read(&buf[..len], std::time::Instant::now(), SystemTime::now());
    assert_eq!(buf[1], 200, "we have been sending, so a sender report");

    let answer = report_about(&mut far, ssrc);
    far_rtcp
        .send_to(&answer, ("127.0.0.1", session_ip.port() + 1))
        .await
        .unwrap();
    let quality = wait_for_round_trip(&session).await;
    assert!(quality.round_trip_us.unwrap() < 1_000_000, "{quality:?}");
    assert_eq!(quality.far_loss_permille, Some(0));
    assert_eq!(quality.far_lost, Some(0));
    assert!(quality.sent > 0, "{quality:?}");
    session.stop().await;
}

#[tokio::test]
async fn stopping_says_goodbye() {
    let socket = socket_with_room_for_rtcp().await;
    let (far_rtp, far_rtcp) = far_end().await;
    let (session, _mic, _spk) = start(socket, far_rtp.local_addr().unwrap(), Codec::Pcmu, 0);
    ssrc_heard_on(&far_rtp).await;
    session.stop().await;
    let mut buf = [0u8; MAX_DATAGRAM];
    let mut last = Vec::new();
    while let Ok(Ok((len, _))) =
        timeout(Duration::from_millis(300), hear(&far_rtcp, &mut buf)).await
    {
        last = buf[..len].to_vec();
    }
    assert!(last.len() > 8, "something came");
    assert_eq!(last[last.len() - 8..][..2], [0x81, 203], "a BYE closes it");
}

#[tokio::test]
async fn an_encrypted_call_sends_and_accepts_only_srtcp() {
    let socket = socket_with_room_for_rtcp().await;
    let session_port = socket.local_addr().unwrap().port();
    let (far_rtp, far_rtcp) = far_end().await;
    let (ours, mut theirs) = secure_pair();
    let (session, _mic, _spk) = start_with(
        socket,
        far_rtp.local_addr().unwrap(),
        Codec::Pcmu,
        0,
        Some(ours),
    );
    let ssrc = ssrc_heard_on(&far_rtp).await;

    let mut buf = [0u8; MAX_DATAGRAM];
    let (len, _) = timeout(WAIT, hear(&far_rtcp, &mut buf))
        .await
        .expect("a report")
        .unwrap();
    // What went on the wire is not RTCP any more, but it opens with the far end's key.
    let plain = theirs.1.unprotect_rtcp(&buf[..len]).expect("valid SRTCP");
    assert_eq!(plain[1], 200);
    let mut far = Rtcp::new(0x5151);
    far.read(&plain, std::time::Instant::now(), SystemTime::now());

    // A plain report is refused: it says nothing about the call.
    let answer = report_about(&mut far, ssrc);
    let to = ("127.0.0.1", session_port + 1);
    far_rtcp.send_to(&answer, to).await.unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(session.quality().round_trip_us, None);

    // The same report protected is taken.
    let sealed = theirs.0.protect_rtcp(&answer).unwrap();
    far_rtcp.send_to(&sealed, to).await.unwrap();
    let quality = wait_for_round_trip(&session).await;
    assert_eq!(quality.far_loss_permille, Some(0));
    session.stop().await;
}
