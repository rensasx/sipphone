//! One call's RTP stream: sends microphone frames, plays received ones, sends RFC 4733 DTMF.
//!
//! The session is driven by a single 20 ms clock. Audio devices talk to it through channels of
//! mono PCM frames at the codec's sample rate, so the device layer owns all rate conversion.

use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use tokio::net::UdpSocket;
use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;

use super::audio::tones;
use super::nat::ice::{IceTerms, SelectedPair};
use super::nat::lease::Lease;
use super::nat::socket::AudioSocket;
use super::nat::stun;
use super::rtp::{DtmfEvent, DtmfFormat};
use super::security::dtls::Handshake;
use super::security::srtp::Srtp;
use crate::contract::{MediaQuality, MediaStatistics, RecordingSink};
use crate::line::Codec;
use crate::media::sdp::candidates::IceDescription;

mod beep;
mod incoming;
mod link;
mod outgoing;
mod recorder;
mod rtcp_io;
mod runner;
mod statistics;
#[cfg(test)]
mod tests;
mod wire;

use runner::{Runner, Shared};

/// What the session counted, reported when it ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaSummary {
    pub sent: u64,
    pub received: u64,
    pub lost: u64,
    pub ignored: u64,
}

#[derive(Debug, Default)]
pub(super) struct MediaStats {
    pub packets_sent: AtomicU64,
    pub packets_received: AtomicU64,
    pub packets_lost: AtomicU64,
    pub packets_ignored: AtomicU64,
    /// Packets expected by sequence number, and interarrival jitter in microseconds.
    pub packets_expected: AtomicU64,
    pub packets_lost_in_network: AtomicU64,
    pub jitter_us: AtomicU64,
    /// From the far end's RTCP reports, stored plus one so that zero means "not reported yet".
    pub round_trip_us: AtomicU64,
    pub far_loss_permille: AtomicU32,
    pub far_lost: AtomicU64,
}

/// What protects the audio of a session.
pub enum Security {
    Plain,
    /// The context protecting what we send, and the one checking what we receive.
    Srtp(Box<Srtp>, Box<Srtp>),
    /// The handshake that makes both; there is no audio before it is done.
    Dtls(Box<Handshake>),
}

pub struct SessionConfig {
    pub socket: AudioSocket,
    pub remote: SocketAddr,
    pub rtcp_port: Option<u16>,
    pub rtcp_mux: bool,
    pub codec: Codec,
    pub payload_type: u8,
    pub dtmf: Option<DtmfFormat>,
    pub security: Security,
    /// Both sides want to find the path of the audio with ICE.
    pub ice: Option<IceTerms>,
}

/// The RTP payload types agreed for the call.
#[derive(Debug, Clone, Copy)]
struct PayloadTypes {
    audio: u8,
    dtmf: Option<DtmfFormat>,
}

impl PayloadTypes {
    fn contains(self, payload_type: u8) -> bool {
        payload_type == self.audio || self.is_dtmf(payload_type)
    }

    fn is_dtmf(self, payload_type: u8) -> bool {
        self.dtmf
            .is_some_and(|dtmf| dtmf.payload_type == payload_type)
    }
}

enum Command {
    Dtmf(char),
    /// A DTMF digit sent as audio tones instead of RTP events.
    Tone(char),
    /// New audio devices: frames now come from `mic` and go to `speaker`.
    Audio(mpsc::Receiver<Vec<i16>>, mpsc::Sender<Vec<i16>>),
    /// The final answer moved the media (another address or DTMF payload type).
    Remote(SocketAddr, Option<DtmfFormat>),
    /// We have moved to a network that the old socket does not reach.
    Socket(UdpSocket),
    /// The far end sent a new key (re-INVITE): check incoming packets with it from now on.
    Rekey(Srtp),
    /// The far end has switched the audio off, or on again.
    Close(bool),
    /// One side has started ICE anew, as after a change of the network.
    Ice(IceTerms),
    /// Asks this STUN server for the public address of our socket.
    PublicAddress(SocketAddr, oneshot::Sender<SocketAddr>),
    /// Our addresses on a TURN server from now on; the ones we have had are given back.
    Relay(Option<Box<Lease>>),
    /// Records into the sink, or stops recording (`None`). When the flag is set, both sides hear
    /// a short beep as the recording starts.
    Record(Option<RecordingSink>, bool),
    /// Plays a short local-only alert tone to the speaker (e.g. when auto-answering).
    LocalBeep,
    /// Everything measured so far, for the detailed statistics.
    Statistics(oneshot::Sender<MediaStatistics>),
    Stop,
}

/// Handle to a running session.
pub struct MediaSession {
    commands: mpsc::UnboundedSender<Command>,
    shared: Shared,
    task: JoinHandle<()>,
}

impl MediaSession {
    /// Starts the session. `mic` yields frames of `codec.samples_per_packet()` samples;
    /// decoded frames of the same size go to `speaker`.
    pub fn start(
        config: SessionConfig,
        mic: mpsc::Receiver<Vec<i16>>,
        speaker: mpsc::Sender<Vec<i16>>,
    ) -> Self {
        let (commands, command_rx) = mpsc::unbounded_channel();
        let shared = Shared {
            muted: Arc::new(AtomicBool::new(false)),
            silenced: Arc::new(AtomicBool::new(false)),
            deafened: Arc::new(AtomicBool::new(false)),
            sending: Arc::new(AtomicBool::new(true)),
            stats: Arc::new(MediaStats::default()),
            encrypted: Arc::new(AtomicBool::new(matches!(
                config.security,
                Security::Srtp(..)
            ))),
            failure: Arc::new(OnceLock::new()),
            pair: Arc::new(Mutex::new(None)),
            relay_lost: Arc::default(),
        };
        let runner = Runner::new(config, mic, speaker, shared.clone());
        Self {
            commands,
            shared,
            task: tokio::spawn(runner.run(command_rx)),
        }
    }

    pub fn set_muted(&self, muted: bool) {
        self.shared.muted.store(muted, Ordering::Relaxed);
    }

    /// Drops what the far end says: neither we, the recording nor a conference hear it.
    pub fn set_silenced(&self, silenced: bool) {
        self.shared.silenced.store(silenced, Ordering::Relaxed);
    }

    /// Sends silence in place of the conference; the recording still has all of it.
    pub fn set_deafened(&self, deafened: bool) {
        self.shared.deafened.store(deafened, Ordering::Relaxed);
    }

    /// Whether the audio is encrypted, with keys that both sides have.
    pub fn is_encrypted(&self) -> bool {
        self.shared.encrypted.load(Ordering::Relaxed)
    }

    /// Why the call cannot have audio, once that is certain.
    pub fn failure(&self) -> Option<&str> {
        self.shared.failure.get().map(String::as_str)
    }

    /// RTP packets that arrived from the far end so far.
    pub fn packets_received(&self) -> u64 {
        self.shared.stats.packets_received.load(Ordering::Relaxed)
    }

    /// How the incoming stream is doing so far.
    pub fn quality(&self) -> MediaQuality {
        let expected = self.shared.stats.packets_expected.load(Ordering::Relaxed);
        let lost = self
            .shared
            .stats
            .packets_lost_in_network
            .load(Ordering::Relaxed);
        MediaQuality {
            received: expected.saturating_sub(lost),
            lost,
            sent: self.shared.stats.packets_sent.load(Ordering::Relaxed),
            jitter_us: self.shared.stats.jitter_us.load(Ordering::Relaxed),
            round_trip_us: self
                .shared
                .stats
                .round_trip_us
                .load(Ordering::Relaxed)
                .checked_sub(1),
            far_loss_permille: self
                .shared
                .stats
                .far_loss_permille
                .load(Ordering::Relaxed)
                .checked_sub(1)
                .map(|permille| permille as u16),
            far_lost: self
                .shared
                .stats
                .far_lost
                .load(Ordering::Relaxed)
                .checked_sub(1),
        }
    }

    /// Everything measured so far; `None` when the session is over. Its "recent" values cover the
    /// time since the previous call of this function.
    pub async fn statistics(&self) -> Option<MediaStatistics> {
        let (reply, statistics) = oneshot::channel();
        self.commands.send(Command::Statistics(reply)).ok()?;
        statistics.await.ok()
    }

    /// False while the far end has put the call on hold and we stop sending.
    pub fn is_sending(&self) -> bool {
        self.shared.sending.load(Ordering::Relaxed)
    }

    /// Stops sending media altogether (call on hold).
    pub fn set_sending(&self, sending: bool) {
        self.shared.sending.store(sending, Ordering::Relaxed);
    }

    /// Switches to other audio channels without touching the RTP stream.
    pub fn replace_audio(&self, mic: mpsc::Receiver<Vec<i16>>, speaker: mpsc::Sender<Vec<i16>>) {
        if self.commands.send(Command::Audio(mic, speaker)).is_err() {
            tracing::debug!("media session already ended");
        }
    }

    /// Points the stream at another address (the final answer after early media).
    pub fn set_remote(&self, remote: SocketAddr, dtmf: Option<DtmfFormat>) {
        if self.commands.send(Command::Remote(remote, dtmf)).is_err() {
            tracing::debug!("media session already ended");
        }
    }

    /// Goes on with the same stream and the same keys on another socket.
    pub fn replace_socket(&self, socket: UdpSocket) {
        if self.commands.send(Command::Socket(socket)).is_err() {
            tracing::debug!("media session already ended");
        }
    }

    /// Switches the key incoming packets are checked with; our own sending key stays.
    pub fn rekey_receive(&self, receive: Srtp) {
        if self.commands.send(Command::Rekey(receive)).is_err() {
            tracing::debug!("media session already ended");
        }
    }

    /// The far end has switched the audio off (`true`), or on again.
    pub fn set_closed(&self, closed: bool) {
        if self.commands.send(Command::Close(closed)).is_err() {
            tracing::debug!("media session already ended");
        }
    }

    /// The two addresses that the checks of this description of ours have chosen, once they have.
    pub fn selected_pair(&self, ours: &IceDescription) -> Option<SelectedPair> {
        let pair = self.shared.pair.lock();
        let pair = pair.unwrap_or_else(PoisonError::into_inner).clone();
        pair.filter(|pair| pair.ufrag == ours.ufrag)
    }

    /// Starts the ICE checks anew.
    pub fn restart_ice(&self, terms: IceTerms) {
        if self.commands.send(Command::Ice(terms)).is_err() {
            tracing::debug!("media session already ended");
        }
    }

    /// The address under which this STUN server sees our socket.
    pub fn public_address(
        &self,
        server: SocketAddr,
    ) -> impl Future<Output = Option<SocketAddr>> + use<> {
        let commands = self.commands.clone();
        async move {
            for _ in 0..stun::ATTEMPTS {
                let (reply, address) = oneshot::channel();
                commands.send(Command::PublicAddress(server, reply)).ok()?;
                if let Ok(Ok(address)) = tokio::time::timeout(stun::ATTEMPT_WAIT, address).await {
                    return Some(address);
                }
            }
            None
        }
    }

    /// Goes on with these addresses on a TURN server, or without any.
    pub fn set_lease(&self, lease: Option<Lease>) {
        // Until the session has it, nothing is lost.
        self.shared.relay_lost.store(false, Ordering::Relaxed);
        let lease = lease.map(Box::new);
        if self.commands.send(Command::Relay(lease)).is_err() {
            tracing::debug!("media session already ended");
        }
    }

    /// The TURN server has taken our addresses back, or cannot be reached any more.
    pub fn has_lost_relay(&self) -> bool {
        self.shared.relay_lost.load(Ordering::Relaxed)
    }

    /// Starts (`Some`) or stops (`None`) recording mixed mono PCM audio from this session.
    pub fn set_recording(&self, sink: Option<RecordingSink>, beep: bool) {
        if self.commands.send(Command::Record(sink, beep)).is_err() {
            tracing::debug!("media session already ended");
        }
    }

    /// Plays a short local-only alert tone to the speaker.
    pub fn play_local_beep(&self) {
        if self.commands.send(Command::LocalBeep).is_err() {
            tracing::debug!("media session already ended");
        }
    }

    /// Queues a digit to be played into the audio stream (lines set to inband DTMF).
    pub fn send_tone(&self, digit: char) -> bool {
        tones::frequencies(digit).is_some() && self.commands.send(Command::Tone(digit)).is_ok()
    }

    /// Queues a DTMF digit; returns false for characters without an RFC 4733 event.
    pub fn send_dtmf(&self, digit: char) -> bool {
        DtmfEvent::code_of(digit).is_some() && self.commands.send(Command::Dtmf(digit)).is_ok()
    }

    /// Ends the session and returns what it counted.
    pub async fn stop(self) -> MediaSummary {
        // A closed channel means the task already ended.
        if self.commands.send(Command::Stop).is_err() {
            tracing::debug!("media session already ended");
        }
        if let Err(err) = self.task.await {
            tracing::warn!(%err, "media task failed");
        }
        let count = |c: &AtomicU64| c.load(Ordering::Relaxed);
        MediaSummary {
            sent: count(&self.shared.stats.packets_sent),
            received: count(&self.shared.stats.packets_received),
            lost: count(&self.shared.stats.packets_lost),
            ignored: count(&self.shared.stats.packets_ignored),
        }
    }
}
