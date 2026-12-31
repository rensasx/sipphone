//! Lines, their registration, and what is loaded at the start.

use super::*;
use crate::models::is_connected;

/// A line as an editor would hand it over, with `edit` applied to the template.
fn draft(edit: impl FnOnce(&mut SipLine)) -> Box<SipLine> {
    let mut line = SipLine::new_template(LineId::now_v7(), 1);
    edit(&mut line);
    Box::new(line)
}

#[test]
fn a_line_is_created_edited_and_deleted() {
    let mut state = AppState::new();
    let initial_len = state.lines.len();
    state.apply(AppAction::SaveLine {
        index: None,
        draft: draft(|line| {
            line.label = String::from("Branch");
            line.domain = String::from("sip.branch.example");
            line.username = String::from("777");
            change_transport(line, Transport::Tls);
            line.srtp = SrtpMode::Mandatory;
        }),
    });
    assert_eq!(state.lines.len(), initial_len + 1);
    let created = state.lines[state.active_line].clone();
    assert_eq!(created.label, "Branch");
    assert_eq!(created.sip_server, "sip.branch.example");
    assert_eq!(created.extension, "777");
    assert_eq!(created.port, None);
    assert_eq!(created.srtp, SrtpMode::Mandatory);

    let mut renamed = created.clone();
    renamed.label = String::from("Office");
    state.apply(AppAction::SaveLine {
        index: Some(state.active_line),
        draft: Box::new(renamed),
    });
    assert_eq!(state.lines.len(), initial_len + 1);
    assert_eq!(state.lines[state.active_line].label, "Office");
    assert_eq!(state.lines[state.active_line].id, created.id);

    state.apply(AppAction::SaveLine {
        index: None,
        draft: draft(|line| line.outbound_proxy = String::from("out.company.example:5061")),
    });
    assert_eq!(
        state.lines[state.active_line].inbound_proxy,
        "out.company.example:5061"
    );
    let second_idx = state.active_line;
    state.apply(AppAction::ToggleLineEnabled(second_idx));
    assert!(!state.lines[second_idx].enabled);
    assert_eq!(state.lines[second_idx].status, LineStatus::Offline);
    state.apply(AppAction::ToggleLineEnabled(second_idx));
    assert!(state.lines[second_idx].enabled);
    assert_eq!(state.lines[second_idx].status, LineStatus::Connecting);

    state.apply(AppAction::DeleteLine(second_idx));
    state.apply(AppAction::DeleteLine(initial_len));
    assert_eq!(state.lines.len(), initial_len);
}

#[test]
fn line_status_only_follows_engine_events() {
    let mut state = state_with_line();
    let id = state.lines[0].id;
    assert_ne!(
        state.lines[0].status,
        LineStatus::Registered,
        "never assumed"
    );

    state.apply(registration(id, RegistrationState::Registering));
    assert_eq!(state.lines[0].status, LineStatus::Connecting);

    state.apply(registration(id, RegistrationState::Registered));
    assert_eq!(state.lines[0].status, LineStatus::Registered);
    assert_eq!(state.lines[0].registration_error, None);

    let reason = String::from("registrar answered 403 Forbidden");
    state.apply(registration(
        id,
        RegistrationState::Failed {
            reason: reason.clone(),
        },
    ));
    assert_eq!(state.lines[0].status, LineStatus::Offline);
    assert_eq!(state.lines[0].registration_error, Some(reason));

    state.apply(registration(id, RegistrationState::Registered));
    assert_eq!(
        state.lines[0].registration_error, None,
        "success clears the error"
    );
}

#[test]
fn the_transport_that_was_found_is_shown_while_the_line_is_registered() {
    let mut state = state_with_line();
    let id = state.lines[0].id;
    state.lines[0].transport = Transport::Auto;
    let found = AppAction::SipEvent(SipEvent::TransportFound {
        line_id: id,
        transport: Transport::Tls,
    });
    state.apply(found.clone());
    state.apply(registration(id, RegistrationState::Registered));
    let line = &state.lines[0];
    assert_eq!(line.transport_in_use(), Transport::Tls);
    assert_eq!(line.transport_label(), "Auto: TLS");
    // The search goes on, but until it has another one this is the last that is known.
    state.apply(registration(id, RegistrationState::Registering));
    assert_eq!(state.lines[0].transport_in_use(), Transport::Tls);

    let reason = String::from("the server does not answer");
    state.apply(registration(id, RegistrationState::Failed { reason }));
    assert_eq!(state.lines[0].transport_label(), "Auto");

    state.apply(AppAction::ToggleLineEnabled(0));
    state.apply(found);
    assert_eq!(state.lines[0].transport_label(), "Auto", "it is off");
}

#[test]
fn late_events_do_not_revive_a_disabled_line() {
    let mut state = state_with_line();
    let id = state.lines[0].id;
    state.apply(AppAction::ToggleLineEnabled(0));
    assert!(!state.lines[0].enabled);
    assert_eq!(state.lines[0].status, LineStatus::Offline);

    state.apply(registration(id, RegistrationState::Registered));
    assert_eq!(state.lines[0].status, LineStatus::Offline);

    state.apply(AppAction::ToggleLineEnabled(0));
    assert_eq!(
        state.lines[0].status,
        LineStatus::Connecting,
        "waits for the engine"
    );
}

#[test]
fn switching_lines_on_and_off_keeps_an_enabled_one_active() {
    let mut state = AppState::new();
    state
        .lines
        .push(SipLine::new_template(LineId::from_u128(1), 1));
    state
        .lines
        .push(SipLine::new_template(LineId::from_u128(2), 2));
    state.active_line = 0;

    state.apply(AppAction::ToggleLineEnabled(0));
    assert_eq!(state.lines.len(), 2, "a disabled line stays listed");
    assert_eq!(
        state.active_line, 1,
        "the active line moves to an enabled one"
    );

    state.apply(AppAction::ToggleLineEnabled(1));
    state.apply(AppAction::ToggleLineEnabled(0));
    assert_eq!(
        state.active_line, 0,
        "enabling a line while all are off makes it active"
    );

    // The same when the line is switched off in its editor.
    state.apply(AppAction::ToggleLineEnabled(1));
    let mut off = state.lines[0].clone();
    off.enabled = false;
    state.apply(AppAction::SaveLine {
        index: Some(0),
        draft: Box::new(off),
    });
    assert!(!state.lines[0].enabled);
    assert_eq!(state.active_line, 1);
}

#[test]
fn events_for_unknown_lines_are_ignored() {
    let mut state = state_with_line();
    let before = state.lines[0].status;
    state.apply(registration(
        LineId::from_u128(9_999),
        RegistrationState::Registered,
    ));
    assert_eq!(state.lines[0].status, before);
}

#[test]
fn registration_status_is_not_saved_and_old_files_cannot_fake_it() {
    let mut state = state_with_line();
    let id = state.lines[0].id;
    state.apply(registration(id, RegistrationState::Registered));

    let saved = toml::to_string_pretty(&state.to_persisted_lines()).expect("serialize");
    assert!(
        !saved.contains("status"),
        "runtime status must not be persisted:\n{saved}"
    );

    // A lines.toml written by an older version still carries `status = "Registered"`.
    let old = saved.replacen("[[lines]]", "[[lines]]\nstatus = \"Registered\"", 1);
    let loaded: PersistedLines = toml::from_str(&old).expect("deserialize");
    let mut fresh = AppState::new();
    fresh.apply(AppAction::LinesLoaded(loaded));
    assert!(
        fresh
            .lines
            .iter()
            .all(|l| l.status == LineStatus::Connecting && l.registration_error.is_none())
    );
}

#[test]
fn unreadable_file_alert_clears_after_reload() {
    let mut state = AppState::new();
    state.apply(AppAction::FileUnreadable(StoredFile::Contacts));
    state.apply(AppAction::FileUnreadable(StoredFile::Contacts));
    state.apply(AppAction::FileUnreadable(StoredFile::Lines));
    assert_eq!(
        state.unreadable_files,
        [StoredFile::Contacts, StoredFile::Lines]
    );

    state.apply(AppAction::ContactsLoaded(Vec::new()));
    state.apply(AppAction::FileMissing(StoredFile::Lines));
    assert!(state.unreadable_files.is_empty());
}

#[test]
fn a_chosen_audio_device_stays_chosen_while_it_is_not_connected() {
    let mut state = AppState::new();
    state.apply(AppAction::SelectMicDevice(String::from("USB Headset")));
    state.apply(AppAction::SelectSpeakerDevice(String::from("USB Headset")));
    state.apply(AppAction::SetAudioInventory {
        inputs: vec![String::from("System Default (Built-in Mic)")],
        outputs: vec![
            String::from("System Default (Speakers)"),
            String::from("USB Headset"),
        ],
        mobile_routing: false,
    });
    let audio = &state.audio_codecs;
    assert_eq!(audio.mic_device, "USB Headset");
    assert!(!is_connected(&audio.mic_device, &audio.mic_options));
    assert_eq!(audio.speaker_device, "USB Headset");
    assert!(is_connected(&audio.speaker_device, &audio.speaker_options));
}

#[test]
fn the_system_default_goes_by_the_name_of_the_device_it_is_now() {
    let mut state = AppState::new();
    for name in ["System Default (Speakers)", "System Default (AirPods)"] {
        state.apply(AppAction::SetAudioInventory {
            inputs: Vec::new(),
            outputs: vec![name.to_owned()],
            mobile_routing: false,
        });
        assert_eq!(state.audio_codecs.speaker_device, name);
    }
}

#[test]
fn mwi_event_updates_line_voicemail_state() {
    let mut state = AppState::new();
    let line_id = LineId::from_u128(1);
    state.apply(AppAction::SipEvent(SipEvent::Mwi {
        line_id,
        waiting: true,
        new_messages: 3,
        old_messages: 1,
    }));
    assert_eq!(state.mwi.get(&line_id).copied(), Some((true, 3, 1)));
    state.apply(AppAction::SipEvent(SipEvent::Mwi {
        line_id,
        waiting: false,
        new_messages: 0,
        old_messages: 4,
    }));
    assert_eq!(state.mwi.get(&line_id).copied(), Some((false, 0, 4)));
}

#[test]
fn the_device_for_ringing_is_saved_and_an_older_file_has_none() {
    let mut state = AppState::new();
    let older = toml::to_string(&state.to_persisted()).expect("saved");
    assert!(!older.contains("ring_device"), "{older}");
    state.apply(AppAction::SelectRingDevice(Some(String::from("Speakers"))));
    state.apply(AppAction::ToggleRingOnCallDevice);
    let saved = toml::to_string(&state.to_persisted()).expect("saved");

    let mut later = AppState::new();
    let read = |text: &str| toml::from_str::<PersistedConfig>(text).expect("read");
    later.apply_preferences(read(&saved).prefs);
    assert_eq!(later.audio_codecs.ring_device.as_deref(), Some("Speakers"));
    assert!(later.audio_codecs.ring_on_call_device);
    later.apply_preferences(read(&older).prefs);
    assert_eq!(later.audio_codecs.ring_device, None);
}

#[test]
fn the_loudspeaker_of_the_user_is_saved_and_reaches_the_engine() {
    let mut state = AppState::new();
    assert_eq!(state.audio_choice().loudspeaker, None);
    let older = toml::to_string(&state.to_persisted()).expect("saved");
    assert!(!older.contains("loudspeaker_device"), "{older}");
    state.apply(AppAction::SelectLoudspeaker(Some(String::from("Desk"))));
    let saved = toml::to_string(&state.to_persisted()).expect("saved");

    let mut later = AppState::new();
    let read = |text: &str| toml::from_str::<PersistedConfig>(text).expect("read");
    later.apply_preferences(read(&saved).prefs);
    assert_eq!(later.audio_choice().loudspeaker.as_deref(), Some("Desk"));
    later.apply_preferences(read(&older).prefs);
    assert_eq!(later.audio_choice().loudspeaker, None);
}

#[test]
fn the_devices_the_engine_names_are_shown_but_not_chosen() {
    let mut state = AppState::new();
    let headset = sip_core::DeviceNames {
        microphone: String::from("Headset"),
        speaker: String::from("Headset"),
    };
    let found = SipEvent::AudioDevices(Some(headset.clone()));
    state.apply(AppAction::SipEvent(found));
    assert_eq!(state.audio_codecs.in_use, Some(headset));
    assert_eq!(state.audio_codecs.speaker_device, "System Default");
}
