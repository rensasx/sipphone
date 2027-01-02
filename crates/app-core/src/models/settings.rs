//! Navigation, UI theme, audio, persisted config, and selective `.toml` backup models.

use crate::LineId;
use serde::{Deserialize, Serialize};

use sip_core::{
    DEFAULT_MAX_CALLS, DEFAULT_MEDIA_TIMEOUT_SECS, DEFAULT_SERVER_CHECK_SECS,
    DEFAULT_SESSION_TIMER_SECS, DEFAULT_SIP_REQUEST_TIMEOUT_SECS, DEFAULT_STATISTICS_INTERVAL_SECS,
};

use super::{Contact, CurrentStatus, DndAtStart, HistoryRetention, Presence, SavedStatus, SipLine};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Language {
    #[default]
    En,
    Lt,
}

impl Language {
    pub const ALL: [Self; 2] = [Self::En, Self::Lt];

    pub fn label(self) -> &'static str {
        match self {
            Self::En => "English",
            Self::Lt => "Lietuvių",
        }
    }
}

impl std::fmt::Display for Language {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

/// Surface brightness mode (`System` follows OS Light/Dark automatically).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ThemeMode {
    #[default]
    System,
    DarkGlass,
    LightFrost,
}

/// Glass transparency preset for window & card surfaces.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SurfaceOpacity {
    Frosted,
    #[default]
    Balanced,
    Solid,
}

impl SurfaceOpacity {
    pub const ALL: [Self; 3] = [Self::Frosted, Self::Balanced, Self::Solid];
}

/// How much of the running call's connection quality the call screen shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CallStatsMode {
    Off,
    /// Signal bars and one word: good, fair or poor.
    #[default]
    Compact,
    /// The bars, the word, and the measured loss and jitter.
    Detailed,
}

impl CallStatsMode {
    pub const ALL: [Self; 3] = [Self::Off, Self::Compact, Self::Detailed];
}

/// User-selectable accent color.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum AccentColor {
    #[default]
    Azure,
    Violet,
    Emerald,
    Amber,
    Coral,
    /// Blue skies: colours the surfaces too and has a yellow call button.
    Sky,
}

impl AccentColor {
    pub const ALL: [Self; 6] = [
        Self::Azure,
        Self::Violet,
        Self::Emerald,
        Self::Amber,
        Self::Coral,
        Self::Sky,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Azure => "Azure",
            Self::Violet => "Violet",
            Self::Emerald => "Emerald",
            Self::Amber => "Amber",
            Self::Coral => "Coral",
            Self::Sky => "Sky",
        }
    }
}

/// Automatic retention window for SQLite call history (`calls.db`).

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Ringtone {
    #[default]
    ApexPulse,
    ClassicBell,
    MinimalChime,
    SoftMarimba,
}

impl Ringtone {
    pub const ALL: [Self; 4] = [
        Self::ApexPulse,
        Self::ClassicBell,
        Self::MinimalChime,
        Self::SoftMarimba,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::ApexPulse => "Apex Pulse",
            Self::ClassicBell => "Classic SIP Bell",
            Self::MinimalChime => "Minimal Chime",
            Self::SoftMarimba => "Soft Marimba",
        }
    }
}

impl std::fmt::Display for Ringtone {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.label())
    }
}

/// Audio & routing preferences.
#[derive(Debug, Clone)]
pub struct AudioCodecSettings {
    pub mic_device: String,
    pub speaker_device: String,
    pub mic_options: Vec<String>,
    pub speaker_options: Vec<String>,
    pub mobile_audio_routing: bool,
    /// What the engine said calls use now.
    pub in_use: Option<sip_core::DeviceNames>,
    /// A connected headset is used for calls instead of the chosen devices.
    pub prefer_headset: bool,
    /// One that is connected takes over from the headset in use.
    pub switch_to_new_headset: bool,
    /// What a USB headset sends and the shell does not understand is kept in a file.
    pub log_headset_signals: bool,
    /// Where the Speaker button takes a call; `None`: the engine finds a loudspeaker.
    pub loudspeaker_device: Option<String>,
    /// Where incoming calls ring; `None` is the chosen speaker.
    pub ring_device: Option<String>,
    /// They ring on the chosen speaker as well.
    pub ring_on_call_device: bool,
    pub ringtone: Ringtone,
    pub echo_cancellation: bool,
    /// Percent; 100 leaves the sound as it is.
    pub microphone_volume: u16,
    pub speaker_volume: u16,
    pub noise_suppression: bool,
    pub automatic_gain: bool,
    pub auto_answer: bool,
}

/// The volume that leaves the sound as it is.
pub const NORMAL_VOLUME_PERCENT: u16 = 100;

fn default_volume() -> u16 {
    NORMAL_VOLUME_PERCENT
}

fn default_true() -> bool {
    true
}

fn default_media_timeout_secs() -> u32 {
    DEFAULT_MEDIA_TIMEOUT_SECS
}

fn default_server_check_secs() -> u32 {
    DEFAULT_SERVER_CHECK_SECS
}

fn default_session_timer_secs() -> u32 {
    DEFAULT_SESSION_TIMER_SECS
}

/// A number of seconds shown in a drop-down: `0` reads "Off", whole minutes read "N min".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seconds(pub u32);

impl std::fmt::Display for Seconds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.0 {
            0 => write!(f, "Off"),
            n if n % 60 == 0 => write!(f, "{} min", n / 60),
            n => write!(f, "{n} s"),
        }
    }
}

/// Offered silence limits for a running call.
pub const MEDIA_TIMEOUT_CHOICES: [Seconds; 6] = [
    Seconds(5),
    Seconds(10),
    Seconds(15),
    Seconds(30),
    Seconds(60),
    Seconds(120),
];

fn default_sip_request_timeout_secs() -> u32 {
    DEFAULT_SIP_REQUEST_TIMEOUT_SECS
}

fn default_statistics_interval_secs() -> f64 {
    DEFAULT_STATISTICS_INTERVAL_SECS
}

fn default_max_conference_calls() -> u32 {
    sip_core::DEFAULT_MAX_CONFERENCE_CALLS
}

pub(crate) const DEFAULT_BACKUP_DAYS: u32 = 30;

fn default_backup_days() -> u32 {
    DEFAULT_BACKUP_DAYS
}

fn default_max_calls() -> u32 {
    DEFAULT_MAX_CALLS
}

/// Which BLF contact states display an elapsed timer (saved in `config.toml` and backups).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlfTimerStates {
    #[serde(default = "default_true")]
    pub ringing: bool,
    #[serde(default = "default_true")]
    pub busy: bool,
    #[serde(default)]
    pub available: bool,
}

impl Default for BlfTimerStates {
    fn default() -> Self {
        Self {
            ringing: true,
            busy: true,
            available: false,
        }
    }
}

impl BlfTimerStates {
    pub const fn tracks(self, presence: Presence) -> bool {
        match presence {
            Presence::Ringing => self.ringing,
            Presence::Busy | Presence::Calling | Presence::OnHold => self.busy,
            Presence::Available => self.available,
            Presence::Unknown => false,
        }
    }
}

/// Unified serializable application preferences shared by `config.toml` and `.toml` backups.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppPreferences {
    pub language: Language,
    pub theme_mode: ThemeMode,
    pub surface_opacity: SurfaceOpacity,
    pub accent: AccentColor,
    #[serde(default = "default_true")]
    pub separate_console_window: bool,
    pub dock_console: bool,
    pub always_on_top: bool,
    pub compact_keypad: bool,
    pub show_keypad_letters: bool,
    pub show_domain_on_display: bool,
    #[serde(default = "default_true")]
    pub show_blf: bool,
    #[serde(default)]
    pub blf_timers: BlfTimerStates,
    #[serde(default)]
    pub call_stats: CallStatsMode,
    /// Shows the tools for finding faults, such as the button of the statistics window.
    #[serde(default)]
    pub expert_mode: bool,
    /// A second incoming call rings while one is running; off answers it busy.
    #[serde(default = "default_true")]
    pub call_waiting: bool,
    #[serde(default)]
    pub dnd_at_start: DndAtStart,
    /// How Do Not Disturb was left, for [`DndAtStart::AsLeft`].
    #[serde(default)]
    pub dnd: bool,
    #[serde(default)]
    pub dnd_until: Option<u64>,
    #[serde(default)]
    pub dnd_minutes: u32,
    #[serde(default = "SavedStatus::first_ones")]
    pub statuses: Vec<SavedStatus>,
    /// How the status was left.
    #[serde(default)]
    pub status: Option<CurrentStatus>,
    pub mic_device: String,
    pub speaker_device: String,
    #[serde(default = "default_true")]
    pub prefer_headset: bool,
    #[serde(default = "default_true")]
    pub switch_to_new_headset: bool,
    /// Hidden setting: what a USB headset sends and the shell does not understand is kept in
    /// `headset.log`.
    #[serde(default = "default_true")]
    pub log_headset_signals: bool,
    #[serde(default)]
    pub loudspeaker_device: Option<String>,
    #[serde(default)]
    pub ring_device: Option<String>,
    #[serde(default)]
    pub ring_on_call_device: bool,
    pub ringtone: Ringtone,
    #[serde(default)]
    pub echo_cancellation: bool,
    #[serde(default = "default_volume")]
    pub microphone_volume: u16,
    #[serde(default = "default_volume")]
    pub speaker_volume: u16,
    #[serde(default)]
    pub noise_suppression: bool,
    #[serde(default)]
    pub automatic_gain: bool,
    #[serde(default)]
    pub auto_answer: bool,
    /// Custom folder for call recording WAV files; empty uses the default app data folder.
    #[serde(default)]
    pub recording_dir: String,
    /// Play a short beep heard by both parties when call recording starts.
    #[serde(default = "default_true")]
    pub recording_beep: bool,
    #[serde(default)]
    pub history_retention: HistoryRetention,
    /// Hidden setting: provisioning sets it in `config.toml` so that the user cannot change how
    /// long calls are kept.
    #[serde(default)]
    pub lock_retention_settings: bool,
    /// Hidden setting: edit `config.toml` (`sip_request_timeout_secs`) and restart. No UI control.
    #[serde(default = "default_sip_request_timeout_secs")]
    pub sip_request_timeout_secs: u32,
    /// Hidden setting: edit `config.toml` (`max_calls`) and restart. No UI control. Missing: 8.
    #[serde(default = "default_max_calls")]
    pub max_calls: u32,
    /// Hidden setting: edit `config.toml` (`max_conference_calls`) and restart. No UI control.
    /// Missing: 3, not counting the user.
    #[serde(default = "default_max_conference_calls")]
    pub max_conference_calls: u32,
    /// Hidden setting: edit `config.toml` (`statistics_interval_secs`, for example 0.5) and
    /// restart. How often the statistics window is refreshed. Missing: 1.0.
    #[serde(default = "default_statistics_interval_secs")]
    pub statistics_interval_secs: f64,
    /// Silence from the far end after which a running call is ended (Settings → Audio).
    #[serde(default = "default_media_timeout_secs")]
    pub media_timeout_secs: u32,
    /// Hidden setting: edit `config.toml` (`session_timer_secs`) and restart. How often a call is
    /// refreshed (RFC 4028), 90 seconds at least; 0 is off. Missing: 300.
    #[serde(default = "default_session_timer_secs")]
    pub session_timer_secs: u32,
    /// Hidden setting: edit `config.toml` (`server_check_secs`) and restart. How often a line asks
    /// its server whether it is still there, 10 seconds at least. Missing: 25.
    #[serde(default = "default_server_check_secs")]
    pub server_check_secs: u32,
    /// Hidden setting: edit `config.toml` (`backup_days`) and restart. How many days the copy of a
    /// file that another version wrote is kept; 0 makes none. Missing: 30.
    #[serde(default = "default_backup_days")]
    pub backup_days: u32,
    /// Optional custom TLS CA bundle path (PEM).
    #[serde(default)]
    pub tls_ca_path: String,
    /// Optional mTLS client certificate path (PEM).
    #[serde(default)]
    pub tls_client_cert_path: String,
    /// Optional mTLS client private key path (PEM).
    #[serde(default)]
    pub tls_client_key_path: String,
    /// Optional SHA-256 SPKI certificate pins (`sha256/<base64>` or 64-char hex).
    #[serde(default)]
    pub tls_spki_pins: Vec<String>,
}

/// Password entry included only in explicit user-triggered `.toml` export bundles.
/// `Debug` is written by hand so the password never reaches a log.
#[derive(Clone, Serialize, Deserialize)]
pub struct ExportedPassword {
    pub line_id: LineId,
    pub password: String,
}

impl std::fmt::Debug for ExportedPassword {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ExportedPassword")
            .field("line_id", &self.line_id)
            .field("password", &"<redacted>")
            .finish()
    }
}

/// Selective toggles for Export or Import in the Backup tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackupSelection {
    pub settings: bool,
    pub sip_lines: bool,
    /// For the export only: an import takes the passwords its file holds.
    pub passwords: bool,
    pub contacts: bool,
}

impl Default for BackupSelection {
    fn default() -> Self {
        Self {
            settings: true,
            sip_lines: true,
            // Backups are plaintext TOML: passwords go in only when the user asks for them.
            passwords: false,
            contacts: true,
        }
    }
}

/// What a backup file would change about who is trusted; the user is asked first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ImportRisks {
    /// It turns automatic answer on: a caller would hear the room at once.
    pub auto_answer: bool,
    /// It changes the pinned certificates of the servers.
    pub certificates: bool,
    /// It keeps calls for this shorter time: older ones are deleted.
    pub shorter_retention: Option<HistoryRetention>,
}

impl ImportRisks {
    pub fn any(self) -> bool {
        self.auto_answer || self.certificates || self.shorter_retention.is_some()
    }
}

/// Complete `.toml` backup/transfer bundle with optional selective sections.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ExportBundle {
    pub version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub settings: Option<AppPreferences>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lines: Option<Vec<SipLine>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub passwords: Vec<ExportedPassword>,
    /// Of the TURN servers. Apart from the others: an older version would take them for SIP passwords.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub turn_passwords: Vec<ExportedPassword>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contacts: Option<Vec<Contact>>,
}
