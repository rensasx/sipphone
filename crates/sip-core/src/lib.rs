//! sipPhone SIP core: registration, keep-alive, call state machine, SDP/RTP and call audio.
//!
//! No UI and no persistence. A shell (desktop, later iOS/Android) starts the engine with
//! [`SipHandle::start`], sends [`SipCommand`]s through [`SipHandle::send`] and reads
//! [`SipEvent`]s from the receiver it got back.

mod config;
mod contract;
mod error;
mod line;
mod line_id;
mod media;
mod sip;

pub use config::{
    APP_NAME, AudioBackend, DEFAULT_MAX_CALLS, DEFAULT_MAX_CONFERENCE_CALLS,
    DEFAULT_MEDIA_TIMEOUT_SECS, DEFAULT_REGISTER_EXPIRES_SECS, DEFAULT_SERVER_CHECK_SECS,
    DEFAULT_SESSION_TIMER_SECS, DEFAULT_SIP_REQUEST_TIMEOUT_SECS, DEFAULT_STATISTICS_INTERVAL_SECS,
    EngineConfig, NetworkBackend, TlsTrust,
};
pub use contract::{
    AudioChoice, AudioEncryption, AudioLevels, AudioStatistics, AudioTuning, BufferStatistics,
    CallEnd, CallEvent, CallStatistics, CallStatus, CallsState, DeviceNames, DndSpan, DoNotDisturb,
    DtlsParties, ErrorStatistics, IceCandidate, IceState, KeyExchange, ListMember, ListUpdate,
    MAX_STATUS_CHARS, MAX_VOLUME_PERCENT, MediaPath, MediaQuality, MediaStatistics, NoPbxDnd,
    OutsideAddress, PbxList, Presence, Reach, ReceivedStatistics, RecordedAudio, RecordingSink,
    Refusal, RegistrationState, ReportStatistics, SeenBy, SentStatistics, SessionRefresh,
    SipCommand, SipEvent, SpeakerphoneState, TransferTarget, UserActivity, UserStatus,
};
pub use error::{SipError, SipResult};
pub use line::{
    Codec, DndAnswer, DndSettings, DtlsCertificate, DtmfMode, Inbound, LineCodec, LineStatus,
    SipLine, SrtpMode, TRANSFER_NUMBER_PLACEHOLDER, TransferMethod, Transport, TurnSettings,
    TurnTransport,
};
pub use line_id::LineId;
pub use sip::SipHandle;
