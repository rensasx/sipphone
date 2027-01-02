//! The engine dies.

use std::time::{Duration, Instant};

use super::*;
use crate::state::AppState;

#[test]
fn engine_stopped_does_not_restart_when_short_lived() {
    let mut core = AppCore::new(None).0;
    let mut line = SipLine::new_template(LineId::from_u128(1), 1);
    line.enabled = true;
    line.status = LineStatus::Registered;
    core.state.lines = vec![line];
    core.engine_started = Some(Instant::now());
    core.watching = Some(LineId::from_u128(1));

    send_event(
        &mut core,
        SipEvent::Stopped {
            reason: String::from("crash"),
        },
    );

    assert!(core.sip.is_none());
    assert!(core.sip_start_failed);
    assert!(core.watching.is_none());
    assert!(core.recordings.is_empty());
}

#[test]
fn engine_stopped_restarts_after_running_long_enough() {
    let mut core = AppCore::new(None).0;
    core.engine_started = Some(Instant::now() - Duration::from_secs(31));

    send_event(
        &mut core,
        SipEvent::Stopped {
            reason: String::from("unexpected exit"),
        },
    );

    assert!(!core.sip_start_failed);
    assert!(core.sip.is_some());
    // Shut down the restarted engine cleanly right away.
    let handle = core.sip.take().expect("restarted engine");
    drop(handle);
}

#[test]
fn engine_stopped_restarts_and_resends_auto_answer() {
    let mut core = AppCore::new(None).0;
    core.state.audio_codecs.auto_answer = true;
    core.engine_started = Some(Instant::now() - Duration::from_secs(31));

    send_event(
        &mut core,
        SipEvent::Stopped {
            reason: String::from("unexpected exit"),
        },
    );

    assert!(core.sip.is_some());
    assert!(
        core.command_log
            .iter()
            .any(|cmd| matches!(cmd, SipCommand::SetAutoAnswer { audio: Some(_) }))
    );
    drop(core.sip.take());
}

/// It knows nothing of what the one before it was told.
#[test]
fn a_new_engine_is_told_what_the_old_one_knew() {
    let mut core = phone();
    drop(core.handle(AppAction::SetSpeakerVolume(44)));
    core.engine_started = Some(Instant::now() - Duration::from_secs(31));
    core.command_log.clear();
    send_event(
        &mut core,
        SipEvent::Stopped {
            reason: String::from("unexpected exit"),
        },
    );
    let volume = |command: &SipCommand| matches!(command, SipCommand::SetAudioTuning(tuning) if tuning.speaker_percent == 44);
    assert!(core.command_log.iter().any(volume));
}

#[test]
fn the_settings_hold_before_any_job_runs() {
    let dir = std::env::temp_dir().join(format!("test-settings-first-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let mut chosen = AppState::new();
    chosen.always_on_top = true;
    chosen.language = crate::Language::Lt;
    let text = toml::to_string_pretty(&chosen.to_persisted()).expect("config");
    std::fs::write(dir.join("config.toml"), text).expect("write");

    let (core, _jobs) = AppCore::new(Some(dir.clone()));
    assert!(core.state().always_on_top);
    assert_eq!(core.state().language, crate::Language::Lt);
    std::fs::remove_dir_all(dir).expect("cleanup");
}
