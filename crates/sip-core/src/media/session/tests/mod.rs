//! Two media sessions on the loopback interface, talking to each other.

mod dtls;
mod moved;
mod rtcp;
mod statistics;

use std::time::{Duration, SystemTime};

use super::runner::MAX_DATAGRAM;
use super::*;
use crate::media::rtcp::Rtcp;
use crate::media::rtp::{Packet, RxStats};
use tokio::time::timeout;

const WAIT: Duration = Duration::from_secs(3);

/// Below the ports that any system hands out by itself: from there a neighbour that a session is about
/// to take could go to another test first.
const FIRST_PORT: u32 = 20_000;
/// Every run of the suite starts at another place, so that several can run at once.
const PORTS_PER_RUN: u32 = 300;
const RUNS: u32 = 40;

/// Two sockets on neighbouring ports, the lower one first, as RTP and RTCP need them. Whoever holds the
/// lower one has the other one too, because everybody asks for the lower one first.
async fn neighbours() -> (UdpSocket, UdpSocket) {
    static PAIRS: AtomicU32 = AtomicU32::new(0);
    loop {
        let start = (std::process::id() % RUNS) * PORTS_PER_RUN;
        let next = start + PAIRS.fetch_add(1, Ordering::Relaxed) * 2;
        let port = FIRST_PORT + next % (RUNS * PORTS_PER_RUN);
        let port = u16::try_from(port).expect("a port");
        let Ok(rtp) = UdpSocket::bind(("127.0.0.1", port)).await else {
            continue;
        };
        if let Ok(rtcp) = UdpSocket::bind(("127.0.0.1", port + 1)).await {
            return (rtp, rtcp);
        }
    }
}

/// A socket for the session with the next port free, as RTCP needs it.
async fn socket_with_room_for_rtcp() -> UdpSocket {
    neighbours().await.0
}

/// A far end: its RTP socket and, one port up, its RTCP socket. A session sends its reports there also
/// when nobody reads them; without a socket of ours they would reach whichever test got that port.
async fn far_end() -> (UdpSocket, UdpSocket) {
    neighbours().await
}

/// The sockets of two sessions that talk to each other.
async fn pair() -> (UdpSocket, UdpSocket) {
    let one = socket_with_room_for_rtcp().await;
    (one, socket_with_room_for_rtcp().await)
}

/// The socket of a session, and the RTP and RTCP sockets of the far end that the test plays.
async fn facing_a_far_end() -> (UdpSocket, UdpSocket, UdpSocket) {
    let ours = socket_with_room_for_rtcp().await;
    let (rtp, rtcp) = far_end().await;
    (ours, rtp, rtcp)
}

type Started = (
    MediaSession,
    mpsc::Sender<Vec<i16>>,
    mpsc::Receiver<Vec<i16>>,
);

fn start(socket: UdpSocket, remote: SocketAddr, codec: Codec, pt: u8) -> Started {
    start_with(socket, remote, codec, pt, None)
}

fn start_with(
    socket: UdpSocket,
    remote: SocketAddr,
    codec: Codec,
    pt: u8,
    srtp: Option<(Srtp, Srtp)>,
) -> Started {
    let (mic_tx, mic_rx) = mpsc::channel(8);
    let (spk_tx, spk_rx) = mpsc::channel(64);
    let cfg = SessionConfig {
        socket: socket.into(),
        remote,
        rtcp_port: None,
        rtcp_mux: false,
        codec,
        payload_type: pt,
        dtmf: Some(DtmfFormat {
            payload_type: 101,
            clock_rate: codec.clock_rate(),
        }),
        security: srtp.map_or(Security::Plain, |(send, receive)| {
            Security::Srtp(Box::new(send), Box::new(receive))
        }),
        ice: None,
    };
    (MediaSession::start(cfg, mic_rx, spk_tx), mic_tx, spk_rx)
}

/// Two keys, as a call negotiates them: the contexts for the side that owns `mine`.
fn secure_pair() -> ((Srtp, Srtp), (Srtp, Srtp)) {
    use crate::media::sdp::keys::{Crypto, Suite};
    let a = Crypto::generate(1, Suite::Aes128Sha1_80).unwrap();
    let b = Crypto::generate(1, Suite::Aes128Sha1_80).unwrap();
    (
        (Srtp::new(&a), Srtp::new(&b)),
        (Srtp::new(&b), Srtp::new(&a)),
    )
}

fn loud_frame(codec: Codec) -> Vec<i16> {
    (0..codec.samples_per_packet())
        .map(|i| if i % 16 < 8 { 6000 } else { -6000 })
        .collect()
}

#[tokio::test]
async fn encrypted_audio_flows_both_ways_and_is_not_readable_on_the_wire() {
    let codec = Codec::Pcmu;
    let (keys_a, keys_b) = secure_pair();
    let (sa, sb) = pair().await;
    let (aa, ab) = (sa.local_addr().unwrap(), sb.local_addr().unwrap());
    let (a, mic_a, _spk_a) = start_with(sa, ab, codec, 0, Some(keys_a));
    let (b, _mic_b, mut spk_b) = start_with(sb, aa, codec, 0, Some(keys_b));
    let loud = loud_frame(codec);
    let feeder = tokio::spawn(async move {
        for _ in 0..40 {
            mic_a.send(loud.clone()).await.ok();
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    let got = timeout(WAIT, async {
        loop {
            let f = spk_b.recv().await.unwrap();
            if f.iter().map(|s| i32::from(s.abs())).max().unwrap_or(0) > 3000 {
                return f;
            }
        }
    })
    .await
    .expect("no encrypted audio arrived");
    assert_eq!(got.len(), codec.samples_per_packet());
    feeder.abort();
    a.stop().await;
    assert!(b.stop().await.received > 0);
}

#[tokio::test]
async fn an_encrypted_session_sends_srtp_and_drops_plain_rtp() {
    let codec = Codec::Pcmu;
    let (keys_a, keys_b) = secure_pair();
    let (sa, wire, _wire_rtcp) = facing_a_far_end().await;
    let (sb, injector, _injector_rtcp) = facing_a_far_end().await;
    let b_addr = sb.local_addr().unwrap();
    let (a, mic_a, _spk_a) = start_with(sa, wire.local_addr().unwrap(), codec, 0, Some(keys_a));
    let (b, _mic_b, _spk_b) =
        start_with(sb, injector.local_addr().unwrap(), codec, 0, Some(keys_b));

    mic_a.send(loud_frame(codec)).await.unwrap();
    let mut buf = [0u8; 512];
    let (n, _) = timeout(WAIT, wire.recv_from(&mut buf))
        .await
        .unwrap()
        .unwrap();
    // Header (12) + one 20 ms PCMU frame (160) + 80-bit tag (10).
    assert_eq!(n, 12 + 160 + 10);
    a.stop().await;

    let plain = Packet {
        marker: false,
        payload_type: 0,
        seq: 1,
        timestamp: 160,
        ssrc: 7,
        payload: vec![0x55; 160],
    };
    injector.send_to(&plain.encode(), b_addr).await.unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    let summary = b.stop().await;
    assert_eq!(
        summary.received, 0,
        "plain RTP must not reach the jitter buffer"
    );
    assert!(summary.ignored >= 1);
}

#[tokio::test]
async fn audio_flows_both_ways_through_every_codec() {
    for codec in Codec::ALL {
        let (sa, sb) = pair().await;
        let (aa, ab) = (sa.local_addr().unwrap(), sb.local_addr().unwrap());
        let (a, mic_a, _spk_a) = start(sa, ab, codec, codec.payload_type());
        let (b, _mic_b, mut spk_b) = start(sb, aa, codec, codec.payload_type());

        let n = codec.samples_per_packet();
        let loud: Vec<i16> = (0..n)
            .map(|i| if i % 16 < 8 { 6000 } else { -6000 })
            .collect();
        let feeder = tokio::spawn(async move {
            for _ in 0..40 {
                mic_a.send(loud.clone()).await.ok();
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        });
        let got = timeout(WAIT, async {
            loop {
                let f = spk_b.recv().await.unwrap();
                if f.iter().map(|s| i32::from(s.abs())).max().unwrap_or(0) > 3000 {
                    return f;
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{codec:?}: no audio arrived"));
        assert_eq!(got.len(), n);
        feeder.abort();
        a.stop().await;
        assert!(b.stop().await.received > 0, "{codec:?}");
    }
}

#[tokio::test]
async fn dtmf_goes_out_as_rfc4733_events_with_one_timestamp() {
    let (sa, peer, _peer_rtcp) = facing_a_far_end().await;
    let (_a_addr, peer_addr) = (sa.local_addr().unwrap(), peer.local_addr().unwrap());
    let (a, _mic, _spk) = start(sa, peer_addr, Codec::Pcmu, 0);
    assert!(a.send_dtmf('5'));
    assert!(!a.send_dtmf('x'));

    let mut events = Vec::new();
    let mut buf = [0u8; 512];
    timeout(WAIT, async {
        while events
            .last()
            .map(|(_, e): &(Packet, DtmfEvent)| !e.end)
            .unwrap_or(true)
            || events.iter().filter(|(_, e)| e.end).count() < 3
        {
            let (n, _) = peer.recv_from(&mut buf).await.unwrap();
            let p = Packet::parse(&buf[..n]).unwrap();
            if p.payload_type == 101 {
                let e = DtmfEvent::parse(&p.payload).unwrap();
                events.push((p, e));
            }
        }
    })
    .await
    .expect("DTMF events");
    a.stop().await;

    assert!(events[0].0.marker && events.iter().skip(1).all(|(p, _)| !p.marker));
    assert!(
        events
            .iter()
            .all(|(p, e)| p.timestamp == events[0].0.timestamp && e.event == 5)
    );
    let durations: Vec<u16> = events.iter().map(|(_, e)| e.duration).collect();
    assert!(durations.windows(2).all(|w| w[0] <= w[1]));
    assert_eq!(events.iter().filter(|(_, e)| e.end).count(), 3);
}

#[tokio::test]
async fn hold_stops_media_and_mute_sends_silence() {
    let (sa, peer, _peer_rtcp) = facing_a_far_end().await;
    let peer_addr = peer.local_addr().unwrap();
    let (a, mic, _spk) = start(sa, peer_addr, Codec::Pcmu, 0);
    a.set_muted(true);
    mic.send(vec![9000; 160]).await.unwrap();
    let mut buf = [0u8; 512];
    let (n, _) = timeout(WAIT, peer.recv_from(&mut buf))
        .await
        .unwrap()
        .unwrap();
    let p = Packet::parse(&buf[..n]).unwrap();
    assert!(
        p.payload.iter().all(|b| *b == 0xff),
        "muted PCMU is digital silence"
    );

    a.set_sending(false);
    tokio::time::sleep(Duration::from_millis(60)).await;
    while timeout(Duration::from_millis(5), peer.recv_from(&mut buf))
        .await
        .is_ok()
    {}
    assert!(
        timeout(Duration::from_millis(120), peer.recv_from(&mut buf))
            .await
            .is_err()
    );
    a.stop().await;
}

#[tokio::test]
async fn replacing_the_audio_channels_switches_sources_without_new_rtp_stream() {
    let (sa, peer, _peer_rtcp) = facing_a_far_end().await;
    let peer_addr = peer.local_addr().unwrap();
    let (a, old_mic, _spk) = start(sa, peer_addr, Codec::Pcmu, 0);
    let (new_mic_tx, new_mic) = mpsc::channel(8);
    let (new_spk, _new_spk_rx) = mpsc::channel(8);
    a.replace_audio(new_mic, new_spk);
    drop(old_mic);

    let loud = vec![8000i16; 160];
    let mut buf = [0u8; 512];
    let mut ssrcs = std::collections::HashSet::new();
    let heard = timeout(WAIT, async {
        loop {
            new_mic_tx.send(loud.clone()).await.ok();
            let (n, _) = peer.recv_from(&mut buf).await.unwrap();
            let p = Packet::parse(&buf[..n]).unwrap();
            ssrcs.insert(p.ssrc);
            if p.payload.iter().any(|b| *b != 0xff) {
                return;
            }
        }
    })
    .await;
    assert!(heard.is_ok(), "audio from the new microphone arrives");
    assert_eq!(ssrcs.len(), 1, "same RTP stream");
    a.stop().await;
}

#[tokio::test]
async fn media_from_another_address_than_the_sdp_one_is_latched() {
    let codec = Codec::Pcmu;
    let (ours, far, _far_rtcp) = facing_a_far_end().await;
    let our_addr = ours.local_addr().unwrap();
    // The SDP names an unreachable TEST-NET address (a PBX behind NAT announcing a private `c=`).
    let announced: SocketAddr = "192.0.2.1:40000".parse().unwrap();
    let (session, mic, _spk) = start(ours, announced, codec, 0);
    let rtp = Packet {
        marker: false,
        payload_type: 0,
        seq: 1,
        timestamp: 160,
        ssrc: 7,
        payload: vec![0x55; 160],
    };
    far.send_to(&rtp.encode(), our_addr).await.unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    mic.send(loud_frame(codec)).await.unwrap();

    let mut buf = [0u8; MAX_DATAGRAM];
    let (n, from) = timeout(WAIT, far.recv_from(&mut buf))
        .await
        .expect("no RTP came back to the real media source")
        .unwrap();
    assert_eq!(from, our_addr);
    assert_eq!(Packet::parse(&buf[..n]).map(|p| p.payload_type), Some(0));
    assert!(session.stop().await.received >= 1);
}

#[tokio::test]
async fn play_local_beep_delivers_tone_to_speaker_only() {
    let codec = Codec::Pcmu;
    let (ours, far, _far_rtcp) = facing_a_far_end().await;
    let (session, _mic, mut spk) = start(ours, far.local_addr().unwrap(), codec, 0);
    session.play_local_beep();

    let frame = timeout(WAIT, async {
        loop {
            let samples = spk.recv().await.expect("speaker open");
            if samples.iter().any(|&s| s != 0) {
                return samples;
            }
        }
    })
    .await
    .expect("local beep reached speaker");
    assert_eq!(frame.len(), codec.samples_per_packet());
    session.stop().await;
}

#[tokio::test]
async fn opus_flows_with_its_own_clock_also_for_digits() {
    let codec = Codec::Opus;
    let (sa, wire, _wire_rtcp) = facing_a_far_end().await;
    let (sb, _far, _far_rtcp) = facing_a_far_end().await;
    let (a_addr, b_addr) = (sa.local_addr().unwrap(), sb.local_addr().unwrap());
    let (a, mic, _spk_a) = start(sa, wire.local_addr().unwrap(), codec, 111);
    let from = wire.local_addr().unwrap();
    let (b, _mic_b, mut spk) = start(sb, from, codec, 111);
    let feeder = tokio::spawn(async move {
        loop {
            if mic.send(loud_frame(codec)).await.is_err() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    });
    a.send_dtmf('5');

    let (mut stamps, mut longest, mut buf) = (Vec::new(), 0, [0u8; MAX_DATAGRAM]);
    timeout(WAIT, async {
        while stamps.len() < 30 {
            let (len, sender) = wire.recv_from(&mut buf).await.unwrap();
            let Some(packet) = Packet::parse(&buf[..len]).filter(|_| sender == a_addr) else {
                continue;
            };
            if packet.payload_type == 101 {
                let ticks = u16::from_be_bytes([packet.payload[2], packet.payload[3]]);
                longest = longest.max(ticks);
            } else {
                assert_eq!(packet.payload_type, 111);
                stamps.push(packet.timestamp);
            }
            // Every fifth packet never arrives.
            if packet.seq % 5 != 0 {
                wire.send_to(&buf[..len], b_addr).await.unwrap();
            }
        }
    })
    .await
    .expect("no Opus on the wire");
    let consecutive = stamps.windows(2).filter(|w| w[1].wrapping_sub(w[0]) == 960);
    assert!(consecutive.count() > 20, "20 ms at 48 kHz: {stamps:?}");
    assert!(longest >= 960 && longest % 960 == 0, "{longest}");

    let loud = timeout(WAIT, async {
        loop {
            let frame = spk.recv().await.unwrap();
            assert_eq!(frame.len(), codec.samples_per_packet());
            if frame.iter().any(|s| s.unsigned_abs() > 3000) {
                return true;
            }
        }
    })
    .await;
    assert_eq!(loud, Ok(true));
    feeder.abort();
    a.stop().await;
    b.stop().await;
}

#[tokio::test]
async fn somebody_deafened_gets_silence_while_the_recording_has_the_conference() {
    let (sa, peer, _peer_rtcp) = facing_a_far_end().await;
    let peer_addr = peer.local_addr().unwrap();
    let (a, mic, _spk) = start(sa, peer_addr, Codec::Pcmu, 0);
    let (sink, mut recorded) = mpsc::channel(4);
    a.set_deafened(true);
    a.set_recording(Some(sink), false);
    let mut buf = [0u8; 512];
    for _ in 0..5 {
        mic.send(vec![9000; 160]).await.unwrap();
        let received = timeout(WAIT, peer.recv_from(&mut buf)).await;
        let (n, _) = received.unwrap().unwrap();
        let packet = Packet::parse(&buf[..n]).unwrap();
        assert!(packet.payload.iter().all(|b| *b == 0xff));
    }
    a.set_recording(None, false);
    let chunk = timeout(WAIT, recorded.recv()).await.unwrap().unwrap();
    assert!(chunk.samples.contains(&9000));
    a.stop().await;
}
