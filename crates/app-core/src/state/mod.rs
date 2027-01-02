//! Pure application state and deterministic action reducer.
//!
//! `AppState::apply` hands each `AppAction` to the submodule that owns its area; every handler
//! returns the action back when it is not its own.

use crate::LineId;
use std::collections::{BTreeMap, HashMap};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::effect::{Effect, JobKind, Sound};
use crate::models::*;
use sip_core::{
    AudioLevels, CallEnd, CallEvent, CallStatus, CallsState, Codec, Inbound, KeyExchange,
    MediaQuality, Reach, Refusal, RegistrationState, SipCommand, SipEvent, SpeakerphoneState,
    TransferTarget,
};

mod action;
mod call_events;
mod calls;
mod contacts;
mod dnd;
mod events;
mod lines;
mod pbx_lists;
mod persistence;
mod preferences;
mod running_calls;
mod statistics;
mod status;
#[cfg(test)]
mod tests;

pub use action::AppAction;

/// How many address-book entries the transfer panel lists at once.
pub const TRANSFER_CONTACT_LIMIT: usize = 5;

/// Everything the application knows and keeps. How a screen looks (open menus, tabs, typed text) is
/// the shell's own state.
pub struct AppState {
    pub theme_mode: ThemeMode,
    pub language: Language,
    pub separate_console_window: bool,
    pub dock_console: bool,
    pub always_on_top: bool,
    pub accent: AccentColor,
    pub surface_opacity: SurfaceOpacity,
    pub compact_keypad: bool,
    pub show_keypad_letters: bool,
    pub show_domain_on_display: bool,
    pub show_blf: bool,
    pub blf_timers: BlfTimerStates,
    /// Preference: whether call waiting is on when the app starts (saved).
    pub call_waiting: bool,
    /// Whether call waiting is on right now; the display chip flips only this (not saved).
    pub call_waiting_now: bool,
    /// Do Not Disturb of the whole phone; a line can have its own.
    pub dnd: bool,
    /// When it ends by itself, in seconds since the Unix epoch.
    pub dnd_until: Option<u64>,
    pub dnd_at_start: DndAtStart,
    /// How long it lasts once it is switched on; 0: until it is switched off.
    pub dnd_minutes: u32,
    dnd_at_pbx: dnd::AtPbx,
    /// The statuses that the user may choose from.
    pub statuses: Vec<SavedStatus>,
    /// The chosen one, told to everybody who watches a line of this phone.
    pub status: Option<CurrentStatus>,
    pub lines: Vec<SipLine>,
    pub active_line: usize,
    pub call_stats: CallStatsMode,
    pub active_call_note: String,
    /// Id the engine gave the call on screen.
    pub call_id: Option<u64>,
    /// Calls whose audio the engine reported as encrypted, and where their keys come from.
    pub encrypted_calls: HashMap<u64, KeyExchange>,
    /// The codec of each running call.
    pub call_codecs: HashMap<u64, Codec>,
    /// The latest quality report of each running call.
    pub rtp_quality: HashMap<u64, MediaQuality>,
    pub expert_mode: bool,
    /// Calls whose statistics window is open, with the latest figures once there are any.
    statistics: BTreeMap<u64, Option<CallStatistics>>,
    /// Calls beside the one on screen (waiting or on hold).
    pub other_calls: Vec<CallEntry>,
    /// What the engine last said about its calls. Which call is on screen, held, muted or
    /// recorded is only ever read from here.
    engine_calls: CallsState,
    /// The dialer is open for a second call, so the current one stays in the background.
    adding_call: bool,
    /// Line the current call runs on (the dialing line, or the line an incoming call arrived on).
    call_line: Option<LineId>,
    /// Why the last call did not happen or ended badly; shown on the phone screen until the next call.
    pub call_notice: Option<CallNotice>,
    /// Whom the call is transferred to, as shown, and optional sipfrag 1xx code while a REFER transfer is in progress.
    pub transferring_to: Option<(String, Option<u16>)>,
    /// Custom directory for call recordings; empty uses `default_recording_dir`.
    pub recording_dir: String,
    /// The OS default recordings folder (Music/sipPhone), shown when `recording_dir` is empty.
    pub default_recording_dir: String,
    /// Play a short beep to both parties when recording starts.
    pub recording_beep: bool,
    /// History row id whose recording is currently playing.
    pub playing_recording_id: Option<u64>,
    pub call_state: CallState,
    pub contacts: Vec<Contact>,
    /// Whether the PBX names its extensions, and the line that was asked.
    extension_list: ExtensionList,
    lists_line: Option<LineId>,
    /// The places for parked calls, when the PBX lists them.
    parking: Option<Vec<ParkingPlace>>,
    next_contact_id: u64,
    pub history: Vec<CallLogEntry>,
    next_history_id: u64,
    pub audio_codecs: AudioCodecSettings,
    /// How loud the call is right now.
    pub audio_levels: AudioLevels,
    /// Whether call audio is routed to the loudspeaker, and whether switching is possible.
    pub speakerphone: SpeakerphoneState,
    pub history_retention: HistoryRetention,
    pub lock_retention_settings: bool,
    pub sip_request_timeout_secs: u32,
    pub max_calls: u32,
    /// How many calls one conference may join (`config.toml` only).
    pub max_conference_calls: u32,
    pub statistics_interval_secs: f64,
    pub media_timeout_secs: u32,
    pub session_timer_secs: u32,
    pub server_check_secs: u32,
    /// Days a copy of a file that another version wrote is kept.
    pub backup_days: u32,
    pub tls_ca_path: String,
    pub tls_client_cert_path: String,
    pub tls_client_key_path: String,
    pub tls_spki_pins: Vec<String>,
    pub calls_db_stats: CallsDbStats,
    pub settings_notice: Option<Notice>,
    /// Voicemail waiting status per line `(waiting, new_messages, old_messages)` from MWI (RFC 3842).
    pub mwi: HashMap<LineId, (bool, u32, u32)>,
    pub unreadable_files: Vec<StoredFile>,
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

impl AppState {
    /// Creates initial softphone state with empty lines, contacts, and history (loaded from storage).
    pub fn new() -> Self {
        let lines = Vec::new();
        let contacts = Vec::new();
        let history = Vec::new();

        Self {
            theme_mode: ThemeMode::System,
            language: Language::En,
            separate_console_window: true,
            dock_console: true,
            always_on_top: false,
            accent: AccentColor::Azure,
            surface_opacity: SurfaceOpacity::Balanced,
            compact_keypad: false,
            show_keypad_letters: true,
            show_domain_on_display: true,
            show_blf: true,
            blf_timers: BlfTimerStates::default(),
            call_waiting: true,
            call_waiting_now: true,
            other_calls: Vec::new(),
            dnd: false,
            dnd_until: None,
            dnd_at_start: DndAtStart::default(),
            dnd_minutes: 0,
            dnd_at_pbx: dnd::AtPbx::default(),
            statuses: SavedStatus::first_ones(),
            status: None,
            lines,
            active_line: 0,
            call_stats: CallStatsMode::default(),
            active_call_note: String::new(),
            call_id: None,
            encrypted_calls: HashMap::new(),
            call_codecs: HashMap::new(),
            rtp_quality: HashMap::new(),
            expert_mode: false,
            statistics: BTreeMap::new(),
            engine_calls: CallsState::default(),
            adding_call: false,
            call_line: None,
            call_notice: None,
            transferring_to: None,
            recording_dir: String::new(),
            default_recording_dir: String::new(),
            recording_beep: true,
            playing_recording_id: None,
            call_state: CallState::Idle,
            contacts,
            extension_list: ExtensionList::default(),
            lists_line: None,
            parking: None,
            next_contact_id: 1,
            history,
            next_history_id: 1,
            audio_levels: AudioLevels::default(),
            speakerphone: SpeakerphoneState::default(),
            audio_codecs: AudioCodecSettings {
                mic_device: String::from("System Default"),
                speaker_device: String::from("System Default"),
                mic_options: vec![String::from("System Default")],
                speaker_options: vec![String::from("System Default")],
                in_use: None,
                prefer_headset: true,
                switch_to_new_headset: true,
                log_headset_signals: true,
                loudspeaker_device: None,
                ring_device: None,
                ring_on_call_device: false,
                mobile_audio_routing: cfg!(any(target_os = "android", target_os = "ios")),
                ringtone: Ringtone::ApexPulse,
                echo_cancellation: false,
                microphone_volume: NORMAL_VOLUME_PERCENT,
                speaker_volume: NORMAL_VOLUME_PERCENT,
                noise_suppression: false,
                automatic_gain: false,
                auto_answer: false,
            },
            history_retention: HistoryRetention::default(),
            lock_retention_settings: false,
            sip_request_timeout_secs: DEFAULT_SIP_REQUEST_TIMEOUT_SECS,
            max_calls: DEFAULT_MAX_CALLS,
            max_conference_calls: sip_core::DEFAULT_MAX_CONFERENCE_CALLS,
            statistics_interval_secs: DEFAULT_STATISTICS_INTERVAL_SECS,
            media_timeout_secs: DEFAULT_MEDIA_TIMEOUT_SECS,
            session_timer_secs: DEFAULT_SESSION_TIMER_SECS,
            server_check_secs: DEFAULT_SERVER_CHECK_SECS,
            backup_days: crate::models::DEFAULT_BACKUP_DAYS,
            tls_ca_path: String::new(),
            tls_client_cert_path: String::new(),
            tls_client_key_path: String::new(),
            tls_spki_pins: Vec::new(),
            calls_db_stats: CallsDbStats::default(),
            settings_notice: None,
            mwi: HashMap::new(),
            unreadable_files: Vec::new(),
        }
    }

    pub fn current_line(&self) -> Option<&SipLine> {
        self.lines.get(self.active_line)
    }

    /// The line the call on screen runs on. Selecting another line does not change it.
    pub fn line_of_call(&self) -> Option<&SipLine> {
        self.line_by_id(self.call_line)
    }

    /// The line a call behind the one on screen runs on.
    pub fn line_of_entry(&self, call: &CallEntry) -> Option<&SipLine> {
        self.line_by_id(call.line_id)
    }

    fn line_by_id(&self, id: Option<LineId>) -> Option<&SipLine> {
        self.lines.iter().find(|line| Some(line.id) == id)
    }

    /// There is a call, so the selected line is only the one the next call goes out on.
    pub fn has_calls(&self) -> bool {
        !matches!(self.call_state, CallState::Idle) || !self.other_calls.is_empty()
    }

    /// The address book as searched for by name, number or role.
    pub fn contacts_matching(&self, query: &str, favorites_only: bool) -> Vec<&Contact> {
        let q = query.trim().to_lowercase();
        self.contacts
            .iter()
            .filter(|c| !favorites_only || c.favorite)
            .filter(|c| {
                q.is_empty()
                    || c.name.to_lowercase().contains(&q)
                    || c.number.to_lowercase().contains(&q)
                    || c.role.to_lowercase().contains(&q)
            })
            .collect()
    }

    /// Loss in percent and jitter in milliseconds of the running call's incoming audio.
    pub fn rtp_summary(&self) -> Option<(f64, f64)> {
        self.call_quality().map(|quality| {
            let (jitter, loss) = call_events::summarize(quality);
            (loss, jitter)
        })
    }

    /// The latest quality report of the running call (never another call's).
    pub fn call_quality(&self) -> Option<MediaQuality> {
        self.rtp_quality.get(&self.call_id?).copied()
    }

    /// The codec of the running call; `None` until it is answered.
    pub fn call_codec(&self) -> Option<Codec> {
        self.call_codecs.get(&self.call_id?).copied()
    }

    /// How the running call's audio is encrypted; `None` while it is not.
    pub fn call_encryption(&self) -> Option<KeyExchange> {
        self.encrypted_calls.get(&self.call_id?).copied()
    }

    /// True when the contacts and history live in a side window (desktop, separate console on).
    pub fn console_beside(&self) -> bool {
        !cfg!(any(target_os = "ios", target_os = "android")) && self.separate_console_window
    }

    /// Address-book entries offered while transferring a call: those matching what is typed
    /// (name or number), favorites first.
    pub fn transfer_matches(&self, typed: &str) -> Vec<&Contact> {
        let query = typed.trim().to_lowercase();
        let mut found: Vec<&Contact> = self
            .contacts
            .iter()
            .filter(|c| {
                query.is_empty()
                    || c.name.to_lowercase().contains(&query)
                    || c.number.to_lowercase().contains(&query)
            })
            .collect();
        found.sort_by_key(|c| !c.favorite);
        found.truncate(TRANSFER_CONTACT_LIMIT);
        found
    }

    /// The history entry of engine call `call_id`, if it was made since the app started.
    fn recorded_entry(&mut self, call_id: u64) -> Option<&mut CallLogEntry> {
        self.history
            .iter_mut()
            .find(|entry| entry.call_id == Some(call_id))
    }

    /// Greys the lamp of every BLF contact except those whose number is in `keep`.
    pub fn reset_blf_except(&mut self, keep: &[&str]) {
        for contact in &mut self.contacts {
            let kept = keep.iter().any(|n| n.eq_ignore_ascii_case(&contact.number));
            if !kept
                && (contact.presence != Presence::Unknown
                    || contact.presence_since.is_some()
                    || contact.blf_note.is_some()
                    || contact.reach != Reach::default())
            {
                contact.forget_state();
            }
        }
    }

    /// True when at least one watched, online BLF contact is in a tracked timer state.
    pub fn has_active_blf_timers(&self) -> bool {
        self.show_blf
            && self
                .contacts
                .iter()
                .any(|c| c.blf_subscribe && c.blf_timer_secs(self.blf_timers).is_some())
    }

    /// Changes the state as `action` says and returns what else has to happen because of it.
    pub fn apply(&mut self, action: AppAction) -> Vec<Effect> {
        let mut out = Vec::new();
        let unknown = self
            .apply_calls(action, &mut out)
            .and_then(|action| self.apply_statistics(action))
            .and_then(|action| self.apply_contacts(action, &mut out))
            .and_then(|action| self.apply_history(action, &mut out))
            .and_then(|action| self.apply_lines(action, &mut out))
            .and_then(|action| self.apply_dnd(action, &mut out))
            .and_then(|action| self.apply_status(action, &mut out))
            .and_then(|action| self.apply_preference_action(action, &mut out))
            .and_then(|action| self.apply_events(action, &mut out));
        if let Some(action) = unknown {
            tracing::warn!(?action, "action not handled by any reducer area");
        }
        self.tell_pbx_of_dnd(&mut out);
        self.show_own_lines();
        out
    }
}

/// Returns the current Unix time in seconds.
pub fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Formats seconds as `MM:SS`.
pub fn format_duration(secs: u64) -> String {
    let mins = secs / 60;
    let rem = secs % 60;
    format!("{mins:02}:{rem:02}")
}
