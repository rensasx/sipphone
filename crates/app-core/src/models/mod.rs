//! Pure domain data types split by concern (`sip`, `call`, `contacts`, `settings`).

mod call;
mod callback;
mod contacts;
mod dnd;
mod files;
mod headset_signal;
mod notice;
mod pbx;
mod settings;
mod sip;
mod sound_devices;
mod status;
mod tls;

pub use call::{
    CallDirection, CallEntry, CallLogEntry, CallNotice, CallState, CallsDbStats, HistoryFilter,
    HistoryRetention, Participant, QualityLevel, quality_level,
};
pub(crate) use callback::callbacks;
pub use callback::{Callback, FollowUp};
pub use contacts::Contact;
pub(crate) use contacts::OwnState;
pub use dnd::DndAtStart;
pub(crate) use files::{CONFIG_VERSION, LINES_VERSION};
pub use files::{PersistedConfig, PersistedLines, StoredFile};
pub use headset_signal::HeadsetSignal;
pub use notice::{Failure, Notice};
pub(crate) use pbx::ExtensionList;
pub use pbx::ParkingPlace;
pub(crate) use settings::DEFAULT_BACKUP_DAYS;
pub use settings::{
    AccentColor, AppPreferences, AudioCodecSettings, BackupSelection, BlfTimerStates,
    CallStatsMode, ExportBundle, ExportedPassword, ImportRisks, Language, MEDIA_TIMEOUT_CHOICES,
    NORMAL_VOLUME_PERCENT, Ringtone, Seconds, SurfaceOpacity, ThemeMode,
};
pub use sip::change_transport;
pub use sip::user_of;
pub(crate) use sip::{address_on, line_owns, line_serves};
pub use sip_core::{
    CallStatistics, Codec, DEFAULT_MAX_CALLS, DEFAULT_MEDIA_TIMEOUT_SECS,
    DEFAULT_SERVER_CHECK_SECS, DEFAULT_SESSION_TIMER_SECS, DEFAULT_SIP_REQUEST_TIMEOUT_SECS,
    DEFAULT_STATISTICS_INTERVAL_SECS, DtlsCertificate, DtmfMode, LineCodec, LineStatus,
    MediaQuality, MediaStatistics, Presence, SipLine, SrtpMode, TransferMethod, Transport,
};
pub(crate) use sound_devices::{RingPlaces, SYSTEM_DEFAULT, is_system_default};
pub use sound_devices::{device_itself, is_connected};
pub(crate) use status::end_after;
pub use status::{CurrentStatus, DURATION_CHOICES, SavedStatus};
pub use tls::TlsMaterial;
