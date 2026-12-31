//! The softphone without a user interface: lines, contacts, call history and preferences, how they
//! change, and where they are kept. A shell (`desktop-ui` today) only draws this and sends actions.

mod audio;
mod calls_db;
mod effect;
mod error;
mod headset_log;
mod models;
mod old_copies;
mod outside_file;
mod private_file;
mod recording;
mod runtime;
mod state;
mod storage;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;
mod tls_files;
mod upgrade;

pub use error::{AppError, AppResult};
pub use models::{
    AccentColor, AudioCodecSettings, BackupSelection, BlfTimerStates, CallDirection, CallEntry,
    CallLogEntry, CallNotice, CallState, CallStatistics, CallStatsMode, Callback, CallsDbStats,
    Codec, Contact, CurrentStatus, DURATION_CHOICES, DndAtStart, DtlsCertificate, DtmfMode,
    ExportBundle, Failure, FollowUp, HeadsetSignal, HistoryFilter, HistoryRetention, ImportRisks,
    Language, LineCodec, LineStatus, MEDIA_TIMEOUT_CHOICES, MediaQuality, MediaStatistics, Notice,
    ParkingPlace, Participant, PersistedConfig, PersistedLines, Presence, QualityLevel, Ringtone,
    SavedStatus, Seconds, SipLine, SrtpMode, StoredFile, SurfaceOpacity, ThemeMode, TlsMaterial,
    TransferMethod, Transport, change_transport, device_itself, is_connected, quality_level,
    user_of,
};
pub use runtime::{AppCore, Job};
pub use sip_core::{
    APP_NAME, AudioChoice, AudioEncryption, AudioLevels, CallEvent, DEFAULT_REGISTER_EXPIRES_SECS,
    DndAnswer, DtlsParties, IceCandidate, IceState, Inbound, KeyExchange, LineId, MAX_STATUS_CHARS,
    MAX_VOLUME_PERCENT, OutsideAddress, Reach, RecordedAudio, SeenBy, SessionRefresh, SipEvent,
    SpeakerphoneState, TurnTransport, UserActivity, UserStatus,
};
pub use state::{AppAction, AppState, format_duration, now_epoch_secs};
pub use storage::{default_data_dir, read_bundle, write_bundle};
