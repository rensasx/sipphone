//! Preferences, TOML persistence, and selective export/import mapping for `AppState`.

use super::lines::name_if_unnamed;
use super::{
    AppPreferences, AppState, BackupSelection, ExportBundle, ExportedPassword, ImportRisks,
    PersistedConfig, PersistedLines, SipLine, now_epoch_secs,
};

use crate::models::{CONFIG_VERSION, LINES_VERSION};
use sip_core::MAX_VOLUME_PERCENT;

impl AppState {
    /// Captures live preferences into the unified serializable struct.
    pub fn to_preferences(&self) -> AppPreferences {
        AppPreferences {
            language: self.language,
            theme_mode: self.theme_mode,
            surface_opacity: self.surface_opacity,
            call_stats: self.call_stats,
            expert_mode: self.expert_mode,
            accent: self.accent,
            separate_console_window: self.separate_console_window,
            dock_console: self.dock_console,
            always_on_top: self.always_on_top,
            compact_keypad: self.compact_keypad,
            show_keypad_letters: self.show_keypad_letters,
            show_domain_on_display: self.show_domain_on_display,
            show_blf: self.show_blf,
            blf_timers: self.blf_timers,
            call_waiting: self.call_waiting,
            dnd_at_start: self.dnd_at_start,
            dnd: self.dnd,
            dnd_until: self.dnd_until,
            dnd_minutes: self.dnd_minutes,
            statuses: self.statuses.clone(),
            status: self.status.clone(),
            mic_device: self.audio_codecs.mic_device.clone(),
            speaker_device: self.audio_codecs.speaker_device.clone(),
            prefer_headset: self.audio_codecs.prefer_headset,
            switch_to_new_headset: self.audio_codecs.switch_to_new_headset,
            log_headset_signals: self.audio_codecs.log_headset_signals,
            loudspeaker_device: self.audio_codecs.loudspeaker_device.clone(),
            ring_device: self.audio_codecs.ring_device.clone(),
            ring_on_call_device: self.audio_codecs.ring_on_call_device,
            ringtone: self.audio_codecs.ringtone,
            echo_cancellation: self.audio_codecs.echo_cancellation,
            microphone_volume: self.audio_codecs.microphone_volume,
            speaker_volume: self.audio_codecs.speaker_volume,
            noise_suppression: self.audio_codecs.noise_suppression,
            automatic_gain: self.audio_codecs.automatic_gain,
            auto_answer: self.audio_codecs.auto_answer,
            recording_dir: self.recording_dir.clone(),
            recording_beep: self.recording_beep,
            history_retention: self.history_retention,
            lock_retention_settings: self.lock_retention_settings,
            sip_request_timeout_secs: self.sip_request_timeout_secs,
            max_calls: self.max_calls,
            max_conference_calls: self.max_conference_calls,
            statistics_interval_secs: self.statistics_interval_secs,
            media_timeout_secs: self.media_timeout_secs,
            session_timer_secs: self.session_timer_secs,
            server_check_secs: self.server_check_secs,
            backup_days: self.backup_days,
            tls_ca_path: self.tls_ca_path.clone(),
            tls_client_cert_path: self.tls_client_cert_path.clone(),
            tls_client_key_path: self.tls_client_key_path.clone(),
            tls_spki_pins: self.tls_spki_pins.clone(),
        }
    }

    /// Applies unified preferences into live state.
    pub fn apply_preferences(&mut self, prefs: AppPreferences) {
        self.language = prefs.language;
        self.theme_mode = prefs.theme_mode;
        self.surface_opacity = prefs.surface_opacity;
        self.call_stats = prefs.call_stats;
        self.set_expert_mode(prefs.expert_mode);
        self.accent = prefs.accent;
        self.separate_console_window = prefs.separate_console_window;
        self.dock_console = prefs.dock_console;
        self.always_on_top = prefs.always_on_top;
        self.compact_keypad = prefs.compact_keypad;
        self.show_keypad_letters = prefs.show_keypad_letters;
        self.show_domain_on_display = prefs.show_domain_on_display;
        self.show_blf = prefs.show_blf;
        self.blf_timers = prefs.blf_timers;
        self.call_waiting = prefs.call_waiting;
        self.call_waiting_now = prefs.call_waiting;
        self.dnd_at_start = prefs.dnd_at_start;
        self.dnd_minutes = prefs.dnd_minutes;
        self.statuses = prefs.statuses;
        self.audio_codecs.mic_device = prefs.mic_device;
        self.audio_codecs.speaker_device = prefs.speaker_device;
        self.audio_codecs.prefer_headset = prefs.prefer_headset;
        self.audio_codecs.switch_to_new_headset = prefs.switch_to_new_headset;
        self.audio_codecs.log_headset_signals = prefs.log_headset_signals;
        self.audio_codecs.loudspeaker_device = prefs.loudspeaker_device;
        self.audio_codecs.ring_device = prefs.ring_device;
        self.audio_codecs.ring_on_call_device = prefs.ring_on_call_device;
        self.audio_codecs.ringtone = prefs.ringtone;
        self.audio_codecs.echo_cancellation = prefs.echo_cancellation;
        self.audio_codecs.microphone_volume = prefs.microphone_volume.min(MAX_VOLUME_PERCENT);
        self.audio_codecs.speaker_volume = prefs.speaker_volume.min(MAX_VOLUME_PERCENT);
        self.audio_codecs.noise_suppression = prefs.noise_suppression;
        self.audio_codecs.automatic_gain = prefs.automatic_gain;
        self.audio_codecs.auto_answer = prefs.auto_answer;
        self.recording_dir = prefs.recording_dir;
        self.recording_beep = prefs.recording_beep;
        self.history_retention = prefs.history_retention;
        self.lock_retention_settings = prefs.lock_retention_settings;
        self.sip_request_timeout_secs = prefs.sip_request_timeout_secs;
        self.max_calls = prefs.max_calls;
        self.max_conference_calls = prefs.max_conference_calls;
        self.statistics_interval_secs = prefs.statistics_interval_secs;
        self.media_timeout_secs = prefs.media_timeout_secs;
        self.session_timer_secs = prefs.session_timer_secs;
        self.server_check_secs = prefs.server_check_secs;
        self.backup_days = prefs.backup_days;
        self.tls_ca_path = prefs.tls_ca_path;
        self.tls_client_cert_path = prefs.tls_client_cert_path;
        self.tls_client_key_path = prefs.tls_client_key_path;
        self.tls_spki_pins = prefs.tls_spki_pins;
    }

    /// Builds a selective `ExportBundle` with the chosen parts.
    pub fn to_export_bundle(&self, selection: BackupSelection) -> ExportBundle {
        let settings = selection.settings.then(|| self.to_preferences());
        let lines = selection.sip_lines.then(|| self.lines.clone());
        let of_lines = |password: fn(&SipLine) -> &String| {
            let wanted = selection.sip_lines && selection.passwords;
            let lines = self.lines.iter().filter(|_| wanted);
            lines
                .filter(|line| !password(line).is_empty())
                .map(|line| ExportedPassword {
                    line_id: line.id,
                    password: password(line).clone(),
                })
                .collect()
        };
        let contacts = selection.contacts.then(|| self.own_contacts());

        ExportBundle {
            version: 1,
            settings,
            lines,
            passwords: of_lines(|line| &line.password),
            turn_passwords: of_lines(|line| &line.turn.password),
            contacts,
        }
    }

    /// What the user has to agree to before the chosen parts of `bundle` are applied.
    pub fn import_risks(&self, bundle: &ExportBundle, selection: BackupSelection) -> ImportRisks {
        let settings = bundle.settings.as_ref().filter(|_| selection.settings);
        settings.map_or_else(ImportRisks::default, |new| ImportRisks {
            auto_answer: new.auto_answer && !self.audio_codecs.auto_answer,
            certificates: new.tls_spki_pins != self.tls_spki_pins,
            shorter_retention: Some(new.history_retention)
                .filter(|kept| kept.removes_more_than(self.history_retention)),
        })
    }

    /// Applies an imported `ExportBundle` as far as its parts are chosen.
    pub fn apply_export_bundle(&mut self, bundle: ExportBundle, selection: BackupSelection) {
        if selection.settings
            && let Some(prefs) = bundle.settings
        {
            self.apply_preferences(AppPreferences {
                // Paths mean something only on the computer they come from, and somebody else's
                // file must not choose which certificates are trusted.
                tls_ca_path: self.tls_ca_path.clone(),
                tls_client_cert_path: self.tls_client_cert_path.clone(),
                tls_client_key_path: self.tls_client_key_path.clone(),
                recording_dir: self.recording_dir.clone(),
                ..prefs
            });
        }
        if selection.sip_lines
            && let Some(mut lines) = bundle.lines
        {
            // The choice of passwords is for the export: what a file holds is always taken.
            for p in &bundle.passwords {
                if let Some(line) = lines.iter_mut().find(|l| l.id == p.line_id) {
                    line.password = p.password.clone();
                }
            }
            for p in &bundle.turn_passwords {
                if let Some(line) = lines.iter_mut().find(|l| l.id == p.line_id) {
                    line.turn.password = p.password.clone();
                }
            }
            for line in &mut lines {
                self.keep_passwords(line);
                line.reset_registration();
                name_if_unnamed(line);
            }
            self.lines = lines;
            self.active_line = if self.lines.is_empty() {
                0
            } else {
                self.active_line.min(self.lines.len() - 1)
            };
        }
        if selection.contacts
            && let Some(contacts) = bundle.contacts
        {
            self.set_own_contacts(contacts);
        }
    }

    /// Gives an imported line that came without its passwords the ones it has here, unless the file
    /// sends them to another server or for another user.
    fn keep_passwords(&self, line: &mut SipLine) {
        // Without this the next start would read the old password for the new server.
        line.has_password = !line.password.is_empty();
        line.turn.has_password = !line.turn.password.is_empty();
        let Some(own) = self.lines.iter().find(|own| own.id == line.id) else {
            return;
        };
        if !line.has_password && same_account(own, line) {
            line.password.clone_from(&own.password);
            line.has_password = own.has_password;
        }
        let user = |line: &SipLine| (line.turn.server.clone(), line.turn.username.clone());
        if !line.turn.has_password && user(own) == user(line) {
            line.turn.password.clone_from(&own.turn.password);
            line.turn.has_password = own.turn.has_password;
        }
    }

    /// Exports current preferences for `config.toml` (without SIP lines).
    pub fn to_persisted(&self) -> PersistedConfig {
        PersistedConfig {
            version: CONFIG_VERSION,
            prefs: self.to_preferences(),
        }
    }

    /// Exports current SIP lines for `lines.toml` (passwords excluded).
    pub fn to_persisted_lines(&self) -> PersistedLines {
        PersistedLines {
            version: LINES_VERSION,
            active_line: self.active_line,
            lines: self.lines.clone(),
        }
    }

    /// Applies a loaded `PersistedConfig` into live state.
    pub fn apply_persisted(&mut self, cfg: PersistedConfig) {
        let dnd = (cfg.prefs.dnd, cfg.prefs.dnd_until);
        let status = cfg.prefs.status.clone();
        self.apply_preferences(cfg.prefs);
        // Only at the start: a backup that is brought in switches nothing on or off.
        self.begin_with(dnd, status, now_epoch_secs());
    }

    /// Applies loaded `PersistedLines` into live state.
    pub fn apply_persisted_lines(&mut self, data: PersistedLines) {
        self.lines = data.lines;
        self.lines.iter_mut().for_each(SipLine::reset_registration);
        self.lines.iter_mut().for_each(name_if_unnamed);
        self.active_line = if self.lines.is_empty() {
            0
        } else {
            data.active_line.min(self.lines.len() - 1)
        };
    }
}

/// Whether both lines sign in as the same user, at the same servers and in the same way.
pub(super) fn same_account(a: &SipLine, b: &SipLine) -> bool {
    let account = |line: &SipLine| {
        (
            [
                line.extension.clone(),
                line.username.clone(),
                line.auth_id.clone(),
                line.domain.clone(),
                line.sip_server.clone(),
                line.backup_server.clone(),
                line.outbound_proxy.clone(),
                line.inbound_proxy.clone(),
            ],
            line.port,
            line.backup_port,
            line.transport,
        )
    };
    account(a) == account(b)
}
