//! The task of a session: one loop with a 20 ms clock. The parts it drives have a file each:
//! [`Wire`] (network), [`Incoming`], [`Outgoing`], [`Recorder`] and [`Beep`].

use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, SystemTime};

use tokio::sync::mpsc;
use tokio::time::{Instant, MissedTickBehavior, interval};

use super::beep::Beep;
use super::incoming::Incoming;
use super::link::Kind;
use super::outgoing::Outgoing;
use super::recorder::{Recorder, mix_into};
use super::rtcp_io::{RTCP_FIRST_REPORT, RTCP_INTERVAL, publish, report_due};
use super::statistics::Meter;
use super::wire::Wire;
use super::{Command, MediaStats, PayloadTypes, SessionConfig};
use crate::contract::AudioEncryption;
use crate::line::Codec;
use crate::media::nat::ice::SelectedPair;
use crate::media::nat::socket::Arrival;
use crate::media::rtcp::Rtcp;
use crate::media::rtp::PTIME_MS;
use crate::media::rtp::Packet;

/// Largest UDP datagram we expect.
pub(super) const MAX_DATAGRAM: usize = 2048;

/// Switches and counters the session's handle shares with its task.
#[derive(Clone)]
pub(super) struct Shared {
    pub muted: Arc<AtomicBool>,
    pub silenced: Arc<AtomicBool>,
    pub deafened: Arc<AtomicBool>,
    pub sending: Arc<AtomicBool>,
    pub stats: Arc<MediaStats>,
    pub encrypted: Arc<AtomicBool>,
    pub failure: Arc<OnceLock<String>>,
    /// The two addresses ICE has chosen for the audio.
    pub pair: Arc<Mutex<Option<SelectedPair>>>,
    pub relay_lost: Arc<AtomicBool>,
}

pub(super) struct Runner {
    wire: Wire,
    incoming: Incoming,
    outgoing: Outgoing,
    rtcp: Rtcp,
    recorder: Recorder,
    beep: Beep,
    local_beep: Beep,
    meter: Meter,
    codec: Codec,
    types: PayloadTypes,
    /// Samples in one frame.
    frame: usize,
    mic: mpsc::Receiver<Vec<i16>>,
    speaker: mpsc::Sender<Vec<i16>>,
    shared: Shared,
}

impl Runner {
    pub fn new(
        config: SessionConfig,
        mic: mpsc::Receiver<Vec<i16>>,
        speaker: mpsc::Sender<Vec<i16>>,
        shared: Shared,
    ) -> Self {
        let codec = config.codec;
        let outgoing = Outgoing::new(codec);
        Self {
            wire: Wire::new(
                config.socket,
                config.remote,
                config.rtcp_port,
                config.rtcp_mux,
                config.security,
                config.ice.as_ref(),
            ),
            incoming: Incoming::new(codec),
            rtcp: Rtcp::new(outgoing.ssrc()),
            outgoing,
            recorder: Recorder::new(codec.sample_rate()),
            beep: Beep::new(codec.sample_rate()),
            local_beep: Beep::new(codec.sample_rate()),
            meter: Meter::new(),
            codec,
            types: PayloadTypes {
                audio: config.payload_type,
                dtmf: config.dtmf,
            },
            frame: codec.samples_per_packet(),
            mic,
            speaker,
            shared,
        }
    }

    pub async fn run(mut self, mut commands: mpsc::UnboundedReceiver<Command>) {
        let mut buf = vec![0u8; MAX_DATAGRAM];
        let mut rtcp_buf = vec![0u8; MAX_DATAGRAM];
        let mut rtcp_due = Instant::now() + RTCP_FIRST_REPORT;
        let mut clock = interval(Duration::from_millis(u64::from(PTIME_MS)));
        clock.set_missed_tick_behavior(MissedTickBehavior::Skip);

        loop {
            let link_due = Instant::from_std(self.wire.due());
            tokio::select! {
                command = commands.recv() => {
                    if self.on_command(command).await.is_break() {
                        break;
                    }
                }
                received = self.wire.receive(&mut buf) => match received {
                    Ok((len, arrival)) => self.on_datagram(&buf[..len], &arrival).await,
                    // ICMP port-unreachable surfaces here on some OSes while the peer is switching.
                    Err(err) => {
                        tracing::debug!(%err, "RTP receive error");
                        self.wire.receive_failed(&err);
                    }
                },
                received = self.wire.receive_rtcp(&mut rtcp_buf) => match received {
                    // Only the far end's own address may report on the call.
                    Ok((len, from)) if self.wire.is_remote(from) => self.on_rtcp(&rtcp_buf[..len]),
                    Ok(_) => {}
                    Err(err) => tracing::debug!(%err, "RTCP receive error"),
                },
                () = tokio::time::sleep_until(link_due) => {
                    self.wire.advance().await;
                    self.tell_relay();
                    self.tell_link();
                    if self.wire.needs_filler() {
                        let filler = self.outgoing.filler(self.types);
                        self.transmit(filler).await;
                    }
                }
                () = report_due(self.wire.has_rtcp(), rtcp_due) => {
                    rtcp_due += RTCP_INTERVAL;
                    let rx = &self.incoming.rx_stats;
                    let report = self.rtcp.report(rx, std::time::Instant::now(), SystemTime::now());
                    if self.wire.send_rtcp(report).await {
                        self.meter.report_sent();
                    }
                }
                _ = clock.tick() => self.on_tick().await,
            }
        }

        self.recorder.set_sink(None);
        // Last word to the far end: a final report and a goodbye (RFC 3550 §6.6).
        let rx = &self.incoming.rx_stats;
        let goodbye = self
            .rtcp
            .goodbye(rx, std::time::Instant::now(), SystemTime::now());
        self.wire.send_rtcp(goodbye).await;
    }

    /// Lets the call know whether we still have our addresses on the TURN server.
    fn tell_relay(&self) {
        let is_lost = self.wire.has_lost_relay();
        self.shared.relay_lost.store(is_lost, Ordering::Relaxed);
    }

    /// Lets the call know how the encryption came out.
    fn tell_link(&self) {
        if matches!(self.wire.encryption(), AudioEncryption::On { .. }) {
            self.shared.encrypted.store(true, Ordering::Relaxed);
        }
        if let Some(why) = self.wire.failure() {
            self.shared.failure.get_or_init(|| why.to_owned());
        }
        if let Some(pair) = self.wire.selected() {
            let mut known = self
                .shared
                .pair
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            *known = Some(pair);
        }
    }

    async fn on_command(&mut self, command: Option<Command>) -> ControlFlow<()> {
        match command {
            Some(Command::Dtmf(digit)) => self.outgoing.queue_event(digit),
            Some(Command::Tone(digit)) => self.outgoing.queue_tone(digit),
            Some(Command::Audio(mic, speaker)) => {
                self.mic = mic;
                self.speaker = speaker;
            }
            Some(Command::Ice(terms)) => self.wire.use_ice(&terms),
            Some(Command::PublicAddress(server, reply)) => {
                self.wire.ask_address(server, reply).await;
            }
            Some(Command::Relay(lease)) => {
                self.wire.set_lease(lease.map(|lease| *lease));
                self.tell_relay();
            }
            Some(Command::Socket(socket)) => self.wire.replace_socket(socket),
            Some(Command::Close(closed)) => self.wire.set_closed(closed),
            Some(Command::Rekey(receive)) => self.wire.rekey_receive(receive),
            Some(Command::Remote(remote, dtmf)) => {
                self.wire.move_to(remote);
                self.types.dtmf = dtmf;
            }
            Some(Command::Record(sink, beep)) => {
                if sink.is_some() && beep {
                    self.beep.start();
                }
                self.recorder.set_sink(sink);
            }
            Some(Command::LocalBeep) => self.local_beep.start(),
            Some(Command::Statistics(reply)) => {
                let statistics = self.meter.snapshot(
                    self.codec,
                    self.types,
                    &self.wire,
                    &self.incoming,
                    &self.outgoing,
                );
                if reply.send(statistics).is_err() {
                    tracing::debug!("nobody waits for the statistics any more");
                }
            }
            Some(Command::Stop) | None => return ControlFlow::Break(()),
        }
        ControlFlow::Continue(())
    }

    /// Something arrived on the RTP socket.
    async fn on_datagram(&mut self, data: &[u8], arrival: &Arrival) {
        let unwrapped = self.wire.unwrap(data, arrival);
        self.tell_relay();
        let Some((data, route)) = unwrapped else {
            return;
        };
        if self.wire.closed {
            return;
        }
        if self.wire.signal(Kind::of(data), data, route).await {
            self.tell_link();
            return;
        }
        let from = route.far;
        let stats = Arc::clone(&self.shared.stats);
        if self.wire.accepts(from) {
            if self.wire.is_muxed_rtcp(data) {
                self.on_rtcp(data);
                return;
            }
            let plain = self.wire.open(data);
            let opened = plain.is_some();
            let packet = plain.as_deref().and_then(Packet::parse);
            let errors = &mut self.wire.errors;
            match &packet {
                None if !opened => errors.decrypt_failed += 1,
                None => errors.malformed += 1,
                Some(packet) if !self.types.contains(packet.payload_type) => {
                    errors.unknown_payload += 1;
                }
                Some(_) => {}
            }
            if let Some(packet) = packet.filter(|p| self.types.contains(p.payload_type)) {
                self.wire.received_bytes += data.len() as u64;
                let is_digit = self.types.is_dtmf(packet.payload_type);
                let is_audio = packet.payload_type == self.types.audio;
                self.incoming.count(&packet, is_audio, &stats);
                if !is_digit {
                    self.wire.latch(from);
                    self.incoming.queue(packet, &stats);
                }
                return;
            }
        } else {
            self.wire.errors.foreign_source += 1;
        }
        stats.packets_ignored.fetch_add(1, Ordering::Relaxed);
    }

    fn on_rtcp(&mut self, data: &[u8]) {
        let Some(plain) = self.wire.open_rtcp(data) else {
            return;
        };
        self.meter.report_received();
        let feedback = self
            .rtcp
            .read(&plain, std::time::Instant::now(), SystemTime::now());
        if let Some(feedback) = feedback {
            publish(&self.shared.stats, feedback);
            self.meter.heard_back(feedback);
            if let Some(permille) = feedback.far_loss_permille {
                self.outgoing.set_loss(permille);
            }
        }
    }

    /// One frame each way.
    async fn on_tick(&mut self) {
        let beep = self.beep.next_frame(self.frame);

        // Decoded even when nobody is to hear it, so that the stream goes on in step.
        let mut heard = self.incoming.next_frame(&self.shared.stats);
        if self.shared.silenced.load(Ordering::Relaxed) {
            heard = None;
        }
        if let Some(beep) = &beep {
            mix_into(heard.get_or_insert_with(|| vec![0; self.frame]), beep);
        }

        let mut said = match self.mic.try_recv() {
            Ok(samples) if samples.len() == self.frame => samples,
            _ => {
                self.meter.microphone_gap();
                vec![0; self.frame]
            }
        };
        if self.shared.muted.load(Ordering::Relaxed) {
            said.fill(0);
        }
        if let Some(beep) = &beep {
            mix_into(&mut said, beep);
        }

        self.recorder.record(&said, heard.as_deref());
        if self.shared.deafened.load(Ordering::Relaxed) {
            said.fill(0);
        }
        if let Some(tone) = self.local_beep.next_frame(self.frame) {
            mix_into(heard.get_or_insert_with(|| vec![0; self.frame]), &tone);
        }
        if let Some(heard) = heard {
            self.meter.playing(&heard);
            if self.speaker.try_send(heard).is_err() {
                self.meter.speaker_drop();
                tracing::trace!("speaker queue full; frame dropped");
            }
        }
        self.outgoing.play_tone(&mut said);
        if self.shared.sending.load(Ordering::Relaxed) {
            self.meter.sending(&said);
            self.send(&said).await;
        }
        self.outgoing.advance();
    }

    async fn send(&mut self, samples: &[i16]) {
        let packet = self.outgoing.next_packet(samples, self.types);
        self.transmit(packet).await;
    }

    async fn transmit(&mut self, packet: Packet) {
        if self.wire.send(packet.encode()).await {
            self.shared
                .stats
                .packets_sent
                .fetch_add(1, Ordering::Relaxed);
            self.rtcp.sent(packet.payload.len(), packet.timestamp);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::net::SocketAddr;

    use super::*;
    use crate::media::session::Security;

    /// Loopback tests have one address only, so the stranger's datagram is handed over directly.
    #[tokio::test]
    async fn a_datagram_from_another_host_is_counted_as_foreign_once_the_source_is_known() {
        let config = SessionConfig {
            socket: tokio::net::UdpSocket::bind("127.0.0.1:0")
                .await
                .unwrap()
                .into(),
            remote: "192.0.2.1:4000".parse().unwrap(),
            rtcp_port: None,
            rtcp_mux: false,
            codec: Codec::Pcmu,
            payload_type: 0,
            dtmf: None,
            security: Security::Plain,
            ice: None,
        };
        let (_mic, mic) = mpsc::channel(1);
        let (speaker, _speaker) = mpsc::channel(1);
        let shared = Shared {
            muted: Arc::default(),
            silenced: Arc::default(),
            deafened: Arc::default(),
            sending: Arc::default(),
            stats: Arc::default(),
            encrypted: Arc::default(),
            failure: Arc::default(),
            pair: Arc::default(),
            relay_lost: Arc::default(),
        };
        let from = |text: &str| Arrival::Direct(text.parse().unwrap());
        let mut runner = Runner::new(config, mic, speaker, shared);
        let packet = Packet {
            marker: false,
            payload_type: 0,
            seq: 1,
            timestamp: 160,
            ssrc: 9,
            payload: vec![0xFF; 160],
        };
        runner
            .on_datagram(&packet.encode(), &from("192.0.2.7:5000"))
            .await;
        assert_eq!(
            runner.wire.errors.foreign_source, 0,
            "the first one latches"
        );
        runner
            .on_datagram(&packet.encode(), &from("192.0.2.8:5000"))
            .await;
        assert_eq!(runner.wire.errors.foreign_source, 1);
        assert_eq!(runner.incoming.rx_stats.received(), 1);
        assert_eq!(runner.wire.remote(), "192.0.2.7:5000".parse().unwrap());
        assert_eq!(
            runner.wire.announced_remote(),
            "192.0.2.1:4000".parse().unwrap()
        );
    }

    /// On a plain call the first packet may be a stranger's: the address of the SDP takes the audio
    /// back, and nobody else gets it again.
    #[test]
    fn the_announced_address_takes_the_audio_back_from_a_stranger() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let _guard = runtime.enter();
        let socket = runtime
            .block_on(tokio::net::UdpSocket::bind("127.0.0.1:0"))
            .unwrap();
        let addr = |text: &str| text.parse::<SocketAddr>().unwrap();
        let (pbx, stranger) = (addr("192.0.2.1:4000"), addr("192.0.2.7:5000"));
        let mut wire = Wire::new(socket.into(), pbx, None, true, Security::Plain, None);
        wire.latch(stranger);
        assert_eq!(wire.remote(), stranger, "a PBX behind NAT looks like this");
        assert!(!wire.accepts(addr("192.0.2.8:5000")));

        assert!(wire.accepts(pbx));
        wire.latch(pbx);
        assert_eq!(wire.remote(), pbx);
        assert!(!wire.accepts(stranger));
        wire.latch(addr("192.0.2.1:9999"));
        assert_eq!(wire.remote(), pbx, "another port changes nothing");
    }
}
