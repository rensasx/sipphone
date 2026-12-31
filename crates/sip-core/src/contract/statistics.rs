//! Everything the engine can measure about a running call, for a detailed statistics view.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use super::encryption::{AudioEncryption, DtlsParties};
use crate::line::Transport;

/// One call at one moment. Counters run from the start of the call's media; values named "recent"
/// cover the time since the previous report (in the first one, since the start).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallStatistics {
    /// They called us.
    pub incoming: bool,
    /// The number the call is with; empty when the far end hides it.
    pub number: String,
    /// Since the answer.
    pub lasted: Duration,
    /// What the far end, or the PBX in between, says it runs on (`Server`, `User-Agent`).
    pub far_end_software: Option<String>,
    /// `None` when the call has no session timer (RFC 4028).
    pub session_refresh: Option<SessionRefresh>,
    pub transport: Transport,
    pub sip_server: String,
    /// The `Call-ID` header: finds this call in the logs of a PBX.
    pub sip_call_id: String,
    /// Our audio socket on this device.
    pub local_media: SocketAddr,
    /// Where our SDP told the far end to send its audio; differs from `local_media` behind NAT.
    pub announced_local: SocketAddr,
    /// Our address as it is seen from outside; `None` while nobody has told it.
    pub outside: Option<OutsideAddress>,
    /// The media profile agreed in the SDP, such as `RTP/SAVP`.
    pub sdp_profile: &'static str,
    /// Only in a call whose keys a DTLS handshake makes.
    pub dtls: Option<DtlsParties>,
    pub media: MediaStatistics,
}

/// Our address on the far side of a NAT. Without a NAT it is the one on this device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutsideAddress {
    pub ip: IpAddr,
    /// Of our audio. `None` when only the SIP server has seen us, which does not see the audio.
    pub port: Option<u16>,
    pub seen_by: SeenBy,
}

/// Who has told us our address outside.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SeenBy {
    /// The far end itself, in the ICE checks.
    Ice,
    /// The STUN server of the line.
    Stun,
    /// The TURN server of a line without a STUN server.
    Turn,
    /// The SIP server, in its answers (`received`, RFC 3581).
    Sip,
}

impl SeenBy {
    /// The same in every language.
    pub fn label(self) -> &'static str {
        match self {
            Self::Ice => "ICE",
            Self::Stun => "STUN",
            Self::Turn => "TURN",
            Self::Sip => "SIP",
        }
    }
}

/// The session timer of a call: how often it is refreshed, and by whom.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SessionRefresh {
    /// The call ends when this time has passed without a refresh.
    pub expires: Duration,
    pub by_us: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaStatistics {
    pub path: MediaPath,
    pub sent: SentStatistics,
    pub received: ReceivedStatistics,
    pub buffer: BufferStatistics,
    pub reports: ReportStatistics,
    pub audio: AudioStatistics,
    pub errors: ErrorStatistics,
}

/// How the audio travels: addresses, codec and encryption.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MediaPath {
    /// Where we send audio now.
    pub remote: SocketAddr,
    /// Where the far end's SDP said to send it; differs from `remote` behind NAT.
    pub announced_remote: SocketAddr,
    /// `None` when RTCP shares the RTP port or its port could not be opened.
    pub local_rtcp_port: Option<u16>,
    pub remote_rtcp: Option<SocketAddr>,
    pub rtcp_mux: bool,
    pub codec: &'static str,
    pub payload_type: u8,
    pub dtmf_payload_type: Option<u8>,
    pub sample_rate: u32,
    /// Audio in one packet.
    pub packet_ms: u32,
    pub encryption: AudioEncryption,
    pub ice: IceState,
}

/// Whether ICE looks for the way of the audio (RFC 8445), and what it has found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IceState {
    /// The far end does not use it, or the line does not.
    Off,
    Checking,
    /// The audio has its way. `ours` is unknown while the checks run anew, and when that address was
    /// never announced.
    Connected {
        ours: Option<IceCandidate>,
    },
}

/// One of our addresses, as ICE names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IceCandidate {
    /// `host`, `srflx`, `prflx` or `relay`.
    pub kind: String,
    pub address: SocketAddr,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SentStatistics {
    pub packets: u64,
    /// UDP payload, with RTP headers and encryption.
    pub bytes: u64,
    pub recent_bits_per_sec: u64,
    pub ssrc: u32,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReceivedStatistics {
    pub packets: u64,
    pub bytes: u64,
    pub recent_bits_per_sec: u64,
    /// The stream being received; `None` before its first packet.
    pub ssrc: Option<u32>,
    pub lost: u64,
    /// Lost share of the whole call and of the recent time, in tenths of a percent.
    pub lost_permille: u16,
    pub recent_lost_permille: u16,
    /// Packets that came after a newer one.
    pub out_of_order: u64,
    /// How many times the far end started a new stream (another SSRC).
    pub stream_changes: u64,
    pub jitter: Duration,
    pub max_jitter: Duration,
    /// Since the last packet; `None` before the first one.
    pub silent_for: Option<Duration>,
    pub longest_silence: Duration,
}

/// The jitter buffer, which trades delay for smooth sound.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct BufferStatistics {
    pub buffered: Duration,
    /// The delay the buffer aims for; it follows the jitter.
    pub target: Duration,
    /// Frames made up because their packet was missing.
    pub concealed: u64,
    /// Packets that came too late to be played.
    pub late: u64,
    pub duplicates: u64,
    /// Packets thrown away because too many were waiting.
    pub overflowed: u64,
    /// Jumps in the stream that made the buffer start over.
    pub restarts: u64,
}

/// RTCP: what the far end says about our audio.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReportStatistics {
    pub sent: u64,
    pub received: u64,
    /// Since the last report from the far end.
    pub last_received: Option<Duration>,
    pub round_trip: Option<Duration>,
    pub min_round_trip: Option<Duration>,
    pub max_round_trip: Option<Duration>,
    /// Share of our packets lost in the far end's latest interval, in tenths of a percent.
    pub far_lost_permille: Option<u16>,
    pub far_lost: Option<u64>,
    pub far_jitter: Option<Duration>,
}

/// The sound itself, on our side.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AudioStatistics {
    /// Loudest recent sample (0 to 32768) of what we send and of what we play.
    pub sent_peak: u16,
    pub played_peak: u16,
    /// Frames sent as silence because the microphone had nothing ready.
    pub microphone_gaps: u64,
    /// Frames the speaker did not take in time.
    pub speaker_drops: u64,
}

/// Datagrams that did not make it, by reason.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ErrorStatistics {
    pub send_failed: u64,
    pub receive_failed: u64,
    /// From an address that is not the far end's.
    pub foreign_source: u64,
    /// Failed the SRTP check: wrong key, damaged or replayed.
    pub decrypt_failed: u64,
    /// Not RTP at all.
    pub malformed: u64,
    /// RTP with a payload type that was not agreed.
    pub unknown_payload: u64,
    /// The latest network error, as the OS worded it.
    pub last_network_error: Option<String>,
}
