//! Compile-time checked localization (`en` / `lt`) with zero runtime overhead.

mod delete;
mod dnd;
pub mod en;
mod loudspeaker;
pub mod lt;
mod signaling;
mod statistics;
mod status;
mod turn;

use std::borrow::Cow;

use app_core::{Failure, Language, Notice};

pub use app_core::APP_NAME;
pub use delete::DeleteStrings;
pub use dnd::DndStrings;
pub use loudspeaker::LoudspeakerStrings;
pub use signaling::SignalingStrings;
pub use statistics::StatisticsStrings;
pub use status::StatusStrings;
pub use turn::TurnStrings;

/// Complete localized UI string catalog.
pub struct Strings {
    // Status & Top Bar
    pub select_active_line: &'static str,
    /// The same heading during a call, which stays on its own line.
    pub select_next_call_line: &'static str,
    pub no_enabled_lines: &'static str,
    pub tip_last_call: &'static str,
    pub tip_switch_line: &'static str,
    pub tip_theme_auto: &'static str,
    pub tip_theme_dark: &'static str,
    pub tip_theme_light: &'static str,

    // Bottom Navigation
    pub nav_phone: &'static str,
    pub nav_contacts: &'static str,
    pub nav_history: &'static str,
    pub nav_parking: &'static str,
    pub nav_settings: &'static str,
    pub tip_nav_phone: &'static str,
    pub tip_nav_contacts: &'static str,
    pub tip_nav_history: &'static str,
    pub tip_nav_parking: &'static str,
    pub tip_nav_settings: &'static str,

    // Dialer & Display
    pub dialer_placeholder: &'static str,
    pub call_btn: &'static str,
    pub ready_to_call: &'static str,

    // Context Menu
    pub menu_paste: &'static str,
    pub menu_paste_call: &'static str,
    pub menu_copy: &'static str,
    pub menu_clear: &'static str,
    pub menu_edit: &'static str,
    pub menu_window: &'static str,
    /// Asked by the installer while the app runs.
    pub setup_close_question: &'static str,
    pub menu_quit: &'static str,
    pub menu_version: &'static str,
    pub tip_app_menu: &'static str,
    pub menu_active_line: &'static str,
    pub menu_lines_toggle: &'static str,
    pub files_unreadable: &'static str,

    // In-Call
    pub dialing_label: &'static str,
    pub ringing_label: &'static str,
    pub ctrl_transfer: &'static str,
    pub ctrl_park: &'static str,
    pub ctrl_statistics: &'static str,
    pub transfer_placeholder: &'static str,
    pub transfer_btn: &'static str,
    pub transfer_book: &'static str,
    pub transfer_no_contacts: &'static str,
    pub transfer_pick_hint: &'static str,
    pub field_transfer: &'static str,
    pub desc_transfer: &'static str,
    pub tip_transfer_refer: &'static str,
    pub tip_transfer_dtmf: &'static str,
    pub field_transfer_dtmf: &'static str,
    pub field_park_target: &'static str,
    pub field_pickup_prefix: &'static str,
    pub field_extension_list: &'static str,
    pub field_parking_list: &'static str,
    pub tip_speaker_on: &'static str,
    pub tip_speaker_off: &'static str,
    pub tip_speaker_unavailable: &'static str,
    pub incoming_call_label: &'static str,
    pub active_call_label: &'static str,
    pub on_hold_label: &'static str,
    pub accept_btn: &'static str,
    pub decline_btn: &'static str,
    pub hangup_btn: &'static str,
    pub no_sip_line: &'static str,
    pub ringer_silenced: &'static str,
    pub call_note_placeholder: &'static str,
    pub ctrl_silence: &'static str,
    pub ctrl_keypad: &'static str,
    pub ctrl_hide_keypad: &'static str,
    pub ctrl_mute: &'static str,
    pub ctrl_unmute: &'static str,
    pub ctrl_speaker: &'static str,
    pub ctrl_hold: &'static str,
    pub ctrl_resume: &'static str,
    pub ctrl_record: &'static str,
    pub ctrl_stop_record: &'static str,
    pub ctrl_add_call: &'static str,
    pub ctrl_conference: &'static str,
    pub tip_conference: &'static str,
    pub tip_silence_participant: &'static str,
    pub tip_hear_participant: &'static str,
    pub tip_deafen_participant: &'static str,
    pub tip_undeafen_participant: &'static str,
    pub organizer_label: &'static str,
    pub tip_organizer_hears: &'static str,
    pub tip_end_participant: &'static str,
    pub ctrl_switch: &'static str,
    pub ctrl_return: &'static str,
    pub ctrl_complete_transfer: &'static str,
    pub transferring_to: &'static str,
    pub call_stats_title: &'static str,
    pub call_stats_off: &'static str,
    pub call_stats_compact: &'static str,
    pub call_stats_detailed: &'static str,
    pub quality_good: &'static str,
    pub quality_fair: &'static str,
    pub quality_poor: &'static str,
    pub detail_loss_in: &'static str,
    pub detail_loss_out: &'static str,
    pub detail_jitter: &'static str,
    pub detail_round_trip: &'static str,
    pub forwarded_from: &'static str,

    // Contacts & BLF
    pub contacts_title: &'static str,
    pub contacts_add_btn: &'static str,
    pub contacts_search_ph: &'static str,
    pub contacts_name_ph: &'static str,
    pub contacts_number_ph: &'static str,
    pub contacts_save_btn: &'static str,
    pub contacts_edit_tip: &'static str,
    pub contacts_delete_btn: &'static str,
    pub contacts_locked_tip: &'static str,
    pub contacts_from_pbx_tip: &'static str,
    pub tip_pickup_blf: &'static str,
    pub contacts_empty: &'static str,

    // History
    pub history_title: &'static str,
    pub parking_title: &'static str,
    pub parking_taken: &'static str,
    pub parking_empty: &'static str,
    pub parking_not_offered: &'static str,
    pub parking_take: &'static str,
    pub filter_all: &'static str,
    pub filter_missed: &'static str,
    pub filter_unreturned: &'static str,
    pub filter_outgoing: &'static str,
    pub filter_incoming: &'static str,
    pub history_empty: &'static str,
    pub call_status_answered: &'static str,
    pub call_status_missed: &'static str,
    pub call_status_elsewhere: &'static str,
    pub called_back: &'static str,
    pub called_back_no_answer: &'static str,
    pub called_again: &'static str,
    pub call_status_declined: &'static str,
    pub call_status_busy: &'static str,
    pub call_status_not_disturbed: &'static str,
    pub call_status_cancelled: &'static str,
    pub call_status_failed: &'static str,

    // Settings
    pub settings_title: &'static str,
    pub settings_tab_lines: &'static str,
    pub settings_tab_audio: &'static str,
    pub settings_tab_calls: &'static str,
    pub settings_tab_display: &'static str,
    pub settings_tab_appearance: &'static str,
    pub settings_tab_data: &'static str,
    pub settings_tab_about: &'static str,
    pub about_support: &'static str,
    pub about_support_info: &'static str,
    pub desc_about_support_info: &'static str,
    pub btn_copy: &'static str,
    pub btn_copied: &'static str,

    // SIP Lines List & Editor
    pub btn_create: &'static str,
    pub tip_create_line: &'static str,
    pub btn_edit: &'static str,
    pub tip_edit_line: &'static str,
    pub tip_delete_line: &'static str,
    pub tip_enable_line: &'static str,
    pub tip_disable_line: &'static str,
    pub badge_active: &'static str,
    pub label_disabled: &'static str,
    pub create_line_title: &'static str,
    pub edit_line_prefix: &'static str,
    pub btn_back: &'static str,
    pub tip_back: &'static str,
    pub btn_cancel: &'static str,
    pub btn_create_line: &'static str,
    pub btn_save_changes: &'static str,
    pub btn_advanced: &'static str,
    pub btn_simple: &'static str,
    pub simple_transport_hint: &'static str,
    pub tab_auth: &'static str,
    pub tab_transport: &'static str,
    pub tab_codecs_nat: &'static str,
    pub section_line: &'static str,
    pub section_server: &'static str,
    pub section_login: &'static str,
    pub section_pbx: &'static str,
    pub tip_tab_auth: &'static str,
    pub tip_tab_transport: &'static str,
    pub tip_tab_codecs_nat: &'static str,
    pub field_line_name: &'static str,
    pub field_line_enabled: &'static str,
    pub field_extension: &'static str,
    pub field_display_name: &'static str,
    pub field_sip_server: &'static str,
    pub field_backup_server: &'static str,
    pub field_port: &'static str,
    pub field_backup_port: &'static str,
    pub field_sip_domain: &'static str,
    pub field_outbound_proxy: &'static str,
    pub field_inbound_proxy: &'static str,
    pub field_username: &'static str,
    pub field_auth_id: &'static str,
    pub field_password: &'static str,
    pub field_expires: &'static str,
    pub field_transport: &'static str,
    pub desc_transport: &'static str,
    pub field_ws_path: &'static str,
    pub field_srtp: &'static str,
    pub desc_srtp: &'static str,
    pub field_dtls_certificate: &'static str,
    pub desc_dtls_certificate: &'static str,
    pub tip_dtls_ecdsa: &'static str,
    pub tip_dtls_rsa: &'static str,
    pub field_dtmf: &'static str,
    pub desc_dtmf: &'static str,
    pub tip_dtmf_auto: &'static str,
    pub tip_dtmf_events: &'static str,
    pub tip_dtmf_info: &'static str,
    pub tip_dtmf_inband: &'static str,
    pub section_push_proxy: &'static str,
    pub toggle_push_enabled: &'static str,
    pub field_push_proxy: &'static str,
    pub field_push_param: &'static str,
    pub section_nat: &'static str,
    pub toggle_ice: &'static str,
    pub desc_ice: &'static str,
    pub toggle_stun: &'static str,
    pub desc_stun: &'static str,
    pub field_stun_server: &'static str,
    pub turn: TurnStrings,
    pub signaling: SignalingStrings,
    pub not_available_yet: &'static str,
    pub section_line_codecs: &'static str,
    pub desc_line_codecs: &'static str,
    pub tip_codec_up: &'static str,
    pub tip_codec_down: &'static str,

    // Audio
    pub audio_mic: &'static str,
    pub audio_device: &'static str,
    pub audio_volume: &'static str,
    pub audio_input_control: &'static str,
    pub audio_speaker: &'static str,
    pub audio_output_route: &'static str,
    pub toggle_prefer_headset: &'static str,
    pub desc_prefer_headset: &'static str,
    pub toggle_new_headset: &'static str,
    pub desc_new_headset: &'static str,
    /// Under a chosen device while calls use another one; `{device}` is that one.
    pub audio_in_use: &'static str,
    /// Under a chosen device that is not connected.
    pub audio_not_connected: &'static str,
    pub loudspeaker: LoudspeakerStrings,
    pub audio_ring_device: &'static str,
    pub section_ringing: &'static str,
    pub audio_ring_same: &'static str,
    pub toggle_ring_both: &'static str,
    pub desc_ring_both: &'static str,
    pub audio_ringtone: &'static str,
    pub btn_test_ringtone: &'static str,
    pub tip_test_ringtone: &'static str,
    pub toggle_echo: &'static str,
    pub desc_echo: &'static str,
    pub microphone_volume: &'static str,
    pub speaker_volume: &'static str,
    pub toggle_noise: &'static str,
    pub desc_noise: &'static str,
    pub toggle_gain: &'static str,
    pub desc_gain: &'static str,
    pub toggle_auto_answer: &'static str,
    pub field_recording_dir: &'static str,
    pub recording_dir_default: &'static str,
    pub btn_browse: &'static str,
    pub btn_clear: &'static str,
    pub toggle_recording_beep: &'static str,
    pub btn_play_recording: &'static str,
    pub btn_stop_recording: &'static str,
    pub toggle_call_waiting: &'static str,
    pub desc_call_waiting: &'static str,
    pub section_answering: &'static str,
    pub section_recording: &'static str,
    pub section_quality: &'static str,
    pub blf_offline: &'static str,
    pub field_media_timeout: &'static str,
    pub desc_media_timeout: &'static str,
    pub call_waiting_short: &'static str,
    pub tip_call_waiting: &'static str,
    pub waiting_call_label: &'static str,

    // Appearance
    pub appearance_surface: &'static str,
    pub theme_auto: &'static str,
    pub theme_dark: &'static str,
    pub theme_light: &'static str,
    pub appearance_opacity: &'static str,
    pub opacity_frosted: &'static str,
    pub opacity_balanced: &'static str,
    pub opacity_solid: &'static str,
    pub appearance_accent: &'static str,
    pub appearance_language: &'static str,
    pub appearance_layout: &'static str,
    pub toggle_compact_keypad: &'static str,
    pub toggle_keypad_letters: &'static str,
    pub toggle_show_domain: &'static str,
    pub toggle_show_blf: &'static str,
    pub blf_timers_label: &'static str,
    pub blf_timer_ringing: &'static str,
    pub blf_timer_busy: &'static str,
    pub blf_timer_available: &'static str,
    pub blf_no_data: &'static str,
    pub blf_idle: &'static str,
    pub blf_ringing: &'static str,
    pub blf_calling: &'static str,
    pub blf_busy: &'static str,
    /// How many contacts are free and in use: `{free}` and `{active}` are the numbers.
    pub blf_summary: &'static str,
    pub blf_from_line: &'static str,
    pub appearance_window: &'static str,
    pub toggle_always_on_top: &'static str,
    pub toggle_separate_console_window: &'static str,
    pub toggle_dock_console: &'static str,
    pub toggle_expert_mode: &'static str,
    pub desc_expert_mode: &'static str,

    // Backup & Transfer
    pub backup_scope_settings: &'static str,
    pub backup_scope_lines: &'static str,
    pub backup_scope_passwords: &'static str,
    pub backup_passwords_tip: &'static str,
    pub backup_scope_contacts: &'static str,
    pub section_backup: &'static str,
    pub section_history: &'static str,
    pub btn_export: &'static str,
    pub backup_export: &'static str,
    pub btn_import: &'static str,
    pub backup_import: &'static str,
    pub import_question: &'static str,
    pub import_auto_answer: &'static str,
    pub import_certificates: &'static str,
    pub delete: DeleteStrings,
    pub quit_question: &'static str,
    pub data_retention_title: &'static str,
    pub retention_7d: &'static str,
    pub retention_30d: &'static str,
    pub retention_90d: &'static str,
    pub retention_365d: &'static str,
    pub retention_forever: &'static str,
    pub data_older_than_days: &'static str,
    pub btn_prune_calls: &'static str,
    pub btn_clear_all_calls: &'static str,
    pub data_clear_all: &'static str,
    pub data_db_stats_label: &'static str,

    // Onboarding & security warnings
    pub dnd: DndStrings,
    pub status: StatusStrings,
    pub statistics: StatisticsStrings,
    pub notices: NoticeStrings,
}

/// What `notice_text` says about the outcome of an action.
pub struct NoticeStrings {
    pub line_created: &'static str,
    pub line_updated: &'static str,
    pub line_removed: &'static str,
    pub backup_exported: &'static str,
    pub backup_imported: &'static str,
    pub support_info_copied: &'static str,
    /// `{file}`.
    pub values_reset: &'static str,
    pub old_file: &'static str,
    pub save_settings_failed: &'static str,
    pub save_lines_failed: &'static str,
    pub save_contacts_failed: &'static str,
    pub save_call_failed: &'static str,
    pub prune_calls_failed: &'static str,
    pub record_call_failed: &'static str,
    pub use_engine_failed: &'static str,
    pub export_backup_failed: &'static str,
    pub import_backup_failed: &'static str,
}

/// Returns the static string catalog for the active language.
pub fn strings(lang: Language) -> &'static Strings {
    match lang {
        Language::En => &en::EN,
        Language::Lt => &lt::LT,
    }
}

/// The words for a notice; a failure is followed by its technical reason.
pub fn notice_text(notice: &Notice, s: &'static Strings) -> Cow<'static, str> {
    let n = &s.notices;
    let text = match notice {
        Notice::LineCreated => n.line_created,
        Notice::LineUpdated => n.line_updated,
        Notice::LineRemoved => n.line_removed,
        Notice::BackupExported => n.backup_exported,
        Notice::BackupImported => n.backup_imported,
        Notice::SupportInfoCopied => n.support_info_copied,
        Notice::ValuesReset { file, backup } => {
            let text = n.values_reset.replace("{file}", file.file_name());
            return Cow::Owned(match backup {
                Some(backup) => format!("{text}. {}: {backup}", n.old_file),
                None => text,
            });
        }
        Notice::Failed { failure, reason } => {
            return Cow::Owned(format!("{}: {reason}", failure_text(*failure, n)));
        }
    };
    Cow::Borrowed(text)
}

fn failure_text(failure: Failure, n: &NoticeStrings) -> &'static str {
    match failure {
        Failure::SaveSettings => n.save_settings_failed,
        Failure::SaveLines => n.save_lines_failed,
        Failure::SaveContacts => n.save_contacts_failed,
        Failure::SaveCall => n.save_call_failed,
        Failure::PruneCalls => n.prune_calls_failed,
        Failure::RecordCall => n.record_call_failed,
        Failure::UseEngine => n.use_engine_failed,
        Failure::ExportBackup => n.export_backup_failed,
        Failure::ImportBackup => n.import_backup_failed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_notice_is_in_the_language_of_the_user_and_keeps_the_technical_reason() {
        let (en, lt) = (strings(Language::En), strings(Language::Lt));
        for notice in [
            Notice::LineCreated,
            Notice::LineUpdated,
            Notice::LineRemoved,
            Notice::BackupExported,
            Notice::BackupImported,
            Notice::SupportInfoCopied,
        ] {
            assert_ne!(notice_text(&notice, en), notice_text(&notice, lt));
        }
        let mut reset = Notice::ValuesReset {
            file: app_core::StoredFile::Lines,
            backup: Some(String::from("lines.toml.old-1")),
        };
        let text = "Unknown values in lines.toml were set to their defaults";
        let with_copy = format!("{text}. The old file: lines.toml.old-1");
        assert_eq!(notice_text(&reset, en), with_copy);
        if let Notice::ValuesReset { backup, .. } = &mut reset {
            *backup = None;
        }
        assert_eq!(notice_text(&reset, en), text);
        let failed = Notice::failed(Failure::SaveLines, "disk full");
        assert_eq!(notice_text(&failed, en), "Lines not saved: disk full");
        assert_eq!(
            notice_text(&failed, lt),
            "Linijų išsaugoti nepavyko: disk full"
        );
    }
}
