//! Engine settings and the defaults shared with the shells' preferences.

use std::fmt;
#[cfg(test)]
use std::sync::Arc;
use std::time::Duration;

/// Product name: the one source for the SIP `User-Agent`, SDP session name and every shell's
/// window titles, folders and keychain service.
pub const APP_NAME: &str = "sipPhone";

/// Default REGISTER lifetime in seconds when a line does not set one.
pub const DEFAULT_REGISTER_EXPIRES_SECS: u32 = 300;
/// Seconds a SIP request waits for an answer before it counts as failed (RFC 3261 uses 32).
pub const DEFAULT_SIP_REQUEST_TIMEOUT_SECS: u32 = 5;
/// Seconds of silence from the far end after which a running call is ended.
pub const DEFAULT_MEDIA_TIMEOUT_SECS: u32 = 15;
/// Seconds between the session refreshes of RFC 4028 that a call asks for; 0 switches them off.
/// Short, so that the PBX soon ends a call whose phone is gone without a BYE.
pub const DEFAULT_SESSION_TIMER_SECS: u32 = 300;

/// Seconds between two detailed statistics reports of a running call; may be a fraction.
pub const DEFAULT_STATISTICS_INTERVAL_SECS: f64 = 1.0;
/// Accepted range: a packet comes every 20 ms, so a shorter interval would measure only noise.
const MIN_STATISTICS_INTERVAL: Duration = Duration::from_millis(100);
const MAX_STATISTICS_INTERVAL: Duration = Duration::from_secs(60);

/// Calls the engine can hold at once (one running, the rest on hold or ringing).
pub const DEFAULT_MAX_CALLS: u32 = 8;
/// Accepted range for `max_calls`: below one no call could start, above this the audio hub and
/// the phone screen are not meant to cope.
const MIN_MAX_CALLS: u32 = 1;
const MAX_MAX_CALLS: u32 = 32;

/// Calls that one conference on this phone may join, not counting ourselves.
pub const DEFAULT_MAX_CONFERENCE_CALLS: u32 = 3;
/// A conference joins at least two calls.
const MIN_MAX_CONFERENCE_CALLS: u32 = 2;

/// Seconds a line gets to send its `expires=0` REGISTER when it is disabled, removed, or the app quits.
const DEFAULT_UNREGISTER_TIMEOUT: Duration = Duration::from_secs(3);
/// Range accepted for `media_timeout_secs`: shorter would cut calls at a hiccup, longer is no watch.
const MIN_MEDIA_TIMEOUT_SECS: u32 = 5;
/// The shortest session a call may have (RFC 4028 section 4).
pub(crate) const MIN_SESSION_SECS: u32 = 90;
const MAX_MEDIA_TIMEOUT_SECS: u32 = 300;
/// How often a registered line asks its server whether it is still there. The question keeps the NAT
/// binding open, too (RFC 5626 section 4.4.1 advises 24 to 29 seconds).
pub const DEFAULT_SERVER_CHECK_SECS: u32 = 25;
/// Range accepted for `server_check_secs`: more often would burden the server.
const MIN_SERVER_CHECK_SECS: u32 = 10;
const MAX_SERVER_CHECK_SECS: u32 = 300;
/// Time for the NOTIFY that must follow an accepted SUBSCRIBE at once (RFC 6665 section 4.2.1.2).
const DEFAULT_NOTIFY_WAIT: Duration = Duration::from_secs(5);

/// Accepted range for the request timeout; values outside it are clamped. 64 s is the RFC 3261 ceiling.
const MIN_REQUEST_TIMEOUT_SECS: u32 = 1;
const MAX_REQUEST_TIMEOUT_SECS: u32 = 64;

/// Worker threads for the SIP runtime; signaling is light, so two are plenty.
pub(crate) const RUNTIME_THREADS: usize = 2;

/// Where the engine takes its TLS trust anchors from.
#[derive(Debug, Clone)]
pub enum TlsTrust {
    /// The operating system's certificate store.
    System,
    /// The operating system's certificate store plus an additional custom CA PEM bundle.
    SystemPlusPem(Vec<u8>),
    /// An explicit PEM bundle; tests trust their own certificate authority this way.
    #[cfg(test)]
    Pem(Vec<u8>),
}

#[cfg(test)]
pub(crate) mod simulated_network;

/// What tells the engine which of our addresses leads to a server.
#[derive(Debug, Clone, Default)]
pub enum NetworkBackend {
    /// The routing table and the DNS of the device.
    #[default]
    System,
    /// A network that a test changes while the engine runs.
    #[cfg(test)]
    Simulated(Arc<simulated_network::SimulatedNetwork>),
}

#[cfg(test)]
pub(crate) mod simulated_audio;

/// Where call audio comes from and goes to.
#[derive(Debug, Clone, Copy, Default)]
pub enum AudioBackend {
    /// The operating system's sound devices.
    #[default]
    System,
    /// No devices: silence in, output discarded. Wire tests use it on machines without sound hardware.
    #[cfg(test)]
    Silent,
    /// Simulates a sound device that cannot be opened (for testing failure paths).
    #[cfg(test)]
    Failing,
    /// Devices that behave as the test wants; it gets the wanted ones.
    #[cfg(test)]
    Stub {
        open: simulated_audio::Open,
        names: simulated_audio::Names,
        keeps_loudspeaker: simulated_audio::KeepsLoudspeaker,
    },
}

/// Engine settings, passed in so tests and future preferences can change them.
#[derive(Clone)]
pub struct EngineConfig {
    pub unregister_timeout: Duration,
    /// How often a registered line asks its server whether it is still there; zero is never.
    pub server_check_interval: Duration,
    /// The lines notice by themselves that the network has changed or the device has slept. Off for
    /// a shell that hears of both from the OS (mobile, to save the battery) and sends
    /// `NetworkChanged` itself.
    pub watch_network: bool,
    /// How long an accepted subscription may stay silent before the line counts as unreachable.
    pub notify_wait: Duration,
    /// A running call that hears nothing from the far end for this long is ended.
    pub media_timeout: Duration,
    /// Session timer interval (RFC 4028) outgoing calls ask for; 0 is off.
    pub session_timer_secs: u32,
    /// How long a SIP request waits for an answer before the line is reported as failed.
    pub request_timeout: Duration,
    /// How many calls may run at once; a further call is refused as busy.
    pub max_calls: usize,
    /// How many calls one conference may join; each needs its own decoding, mixing and encoding.
    pub max_conference_calls: usize,
    pub tls_trust: TlsTrust,
    /// Optional SHA-256 SPKI certificate pins (`sha256/<base64>` or 64-char hex).
    pub tls_spki_pins: Vec<String>,
    /// Optional client certificate and private key (PEM) for mutual TLS (mTLS).
    pub tls_client_identity: Option<(Vec<u8>, Vec<u8>)>,
    /// Where call audio goes; only tests choose anything but the system devices.
    pub audio: AudioBackend,
    /// The engine opens the audio devices when a call is answered and closes them when it ends.
    /// Off for a shell that owns the audio session and sends `StartAudio`/`StopAudio` itself.
    pub manage_audio: bool,
    /// The network of the device; only tests choose anything but the one it has.
    pub network: NetworkBackend,
}

/// The private key of the client certificate stays out of every log.
impl fmt::Debug for EngineConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let identity = self.tls_client_identity.as_ref().map(|_| "<redacted>");
        f.debug_struct("EngineConfig")
            .field("watch_network", &self.watch_network)
            .field("request_timeout", &self.request_timeout)
            .field("max_calls", &self.max_calls)
            .field("tls_trust", &self.tls_trust)
            .field("tls_spki_pins", &self.tls_spki_pins.len())
            .field("tls_client_identity", &identity)
            .finish_non_exhaustive()
    }
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            unregister_timeout: DEFAULT_UNREGISTER_TIMEOUT,
            server_check_interval: Duration::from_secs(u64::from(DEFAULT_SERVER_CHECK_SECS)),
            watch_network: true,
            notify_wait: DEFAULT_NOTIFY_WAIT,
            media_timeout: Duration::from_secs(u64::from(DEFAULT_MEDIA_TIMEOUT_SECS)),
            session_timer_secs: DEFAULT_SESSION_TIMER_SECS,
            request_timeout: Duration::from_secs(u64::from(DEFAULT_SIP_REQUEST_TIMEOUT_SECS)),
            max_calls: DEFAULT_MAX_CALLS as usize,
            max_conference_calls: DEFAULT_MAX_CONFERENCE_CALLS as usize,
            tls_trust: TlsTrust::System,
            tls_spki_pins: Vec::new(),
            tls_client_identity: None,
            audio: AudioBackend::System,
            manage_audio: true,
            network: NetworkBackend::System,
        }
    }
}

impl EngineConfig {
    /// Sets the request timeout from the user preference, clamped to the supported range.
    pub fn with_request_timeout_secs(mut self, secs: u32) -> Self {
        let clamped = secs.clamp(MIN_REQUEST_TIMEOUT_SECS, MAX_REQUEST_TIMEOUT_SECS);
        if clamped != secs {
            tracing::warn!(secs, clamped, "sip_request_timeout_secs is out of range");
        }
        self.request_timeout = Duration::from_secs(u64::from(clamped));
        self
    }

    /// Sets the interval of the session timers, zero for none; not shorter than the shortest one.
    pub fn with_session_timer_secs(mut self, secs: u32) -> Self {
        self.session_timer_secs = clamp_session_timer_secs(secs);
        self
    }

    /// Sets how often a line asks its server whether it is there, clamped to the supported range.
    pub fn with_server_check_secs(mut self, secs: u32) -> Self {
        let clamped = secs.clamp(MIN_SERVER_CHECK_SECS, MAX_SERVER_CHECK_SECS);
        if clamped != secs {
            tracing::warn!(secs, clamped, "server_check_secs is out of range");
        }
        self.server_check_interval = Duration::from_secs(u64::from(clamped));
        self
    }

    /// Sets how many calls may run at once, clamped to the supported range.
    pub fn with_max_calls(mut self, calls: u32) -> Self {
        let clamped = calls.clamp(MIN_MAX_CALLS, MAX_MAX_CALLS);
        if clamped != calls {
            tracing::warn!(calls, clamped, "max_calls is out of range");
        }
        self.max_calls = clamped as usize;
        self
    }

    /// Sets how many calls one conference may join, clamped to the supported range.
    pub fn with_max_conference_calls(mut self, calls: u32) -> Self {
        let clamped = calls.clamp(MIN_MAX_CONFERENCE_CALLS, MAX_MAX_CALLS);
        if clamped != calls {
            tracing::warn!(calls, clamped, "max_conference_calls is out of range");
        }
        self.max_conference_calls = clamped as usize;
        self
    }

    /// Sets how long a call may hear nothing before it is ended, clamped to the supported range.
    pub fn with_media_timeout_secs(mut self, secs: u32) -> Self {
        self.media_timeout = Duration::from_secs(u64::from(clamp_media_timeout_secs(secs)));
        self
    }
}

/// The statistics interval within the supported range.
pub(crate) fn clamp_statistics_interval(every: Duration) -> Duration {
    let clamped = every.clamp(MIN_STATISTICS_INTERVAL, MAX_STATISTICS_INTERVAL);
    if clamped != every {
        tracing::warn!(?every, ?clamped, "the statistics interval is out of range");
    }
    clamped
}

/// Zero switches session timers off.
pub(crate) fn clamp_session_timer_secs(secs: u32) -> u32 {
    if secs == 0 || secs >= MIN_SESSION_SECS {
        return secs;
    }
    tracing::warn!(
        secs,
        clamped = MIN_SESSION_SECS,
        "session_timer_secs is out of range"
    );
    MIN_SESSION_SECS
}

/// The silence limit within the supported range.
pub(crate) fn clamp_media_timeout_secs(secs: u32) -> u32 {
    let clamped = secs.clamp(MIN_MEDIA_TIMEOUT_SECS, MAX_MEDIA_TIMEOUT_SECS);
    if clamped != secs {
        tracing::warn!(secs, clamped, "media_timeout_secs is out of range");
    }
    clamped
}

#[cfg(test)]
mod tests;
