use app_core::{AppAction, CallState};
use sip_core::SipCommand;

use super::super::ShellMessage;
use super::super::tests::{put_active, put_incoming, test_shell};
use super::*;

const RINGING: HeadsetLights = HeadsetLights {
    ring: true,
    off_hook: false,
    mute: false,
};
const TALKING: HeadsetLights = HeadsetLights {
    ring: false,
    off_hook: true,
    mute: false,
};

#[test]
fn the_lights_follow_the_call() {
    let mut shell = test_shell();
    assert_eq!(lights(shell.core.state()), None);
    put_incoming(&mut shell, 1);
    assert_eq!(lights(shell.core.state()), Some(RINGING));
    let mut shell = test_shell();
    put_active(&mut shell, 1);
    assert_eq!(lights(shell.core.state()), Some(TALKING));
}

#[test]
fn nothing_blinks_when_the_phone_is_not_to_ring() {
    let mut shell = test_shell();
    put_incoming(&mut shell, 1);
    let _ = shell.update(ShellMessage::Action(AppAction::ToggleDnd));
    let lights = lights(shell.core.state()).expect("a call is still there to answer");
    assert!(!lights.ring);
}

#[test]
fn the_buttons_answer_mute_and_hang_up() {
    let mut shell = test_shell();
    put_incoming(&mut shell, 1);
    let _ = shell.headset_button(HeadsetButton::Answer);
    assert!(matches!(
        shell.core.command_log.last(),
        Some(SipCommand::Answer { call_id: 1, .. })
    ));

    let mut shell = test_shell();
    put_active(&mut shell, 1);
    let _ = shell.headset_button(HeadsetButton::Mute);
    assert!(matches!(
        shell.core.command_log.last(),
        Some(SipCommand::SetMute { call_id: 1, .. })
    ));
    let _ = shell.headset_button(HeadsetButton::HangUp);
    assert!(matches!(
        shell.core.command_log.last(),
        Some(SipCommand::Hangup { call_id: 1, .. })
    ));
}

#[test]
fn a_button_that_comes_too_late_does_nothing() {
    let mut shell = test_shell();
    put_incoming(&mut shell, 1);
    let commands = shell.core.command_log.len();
    let _ = shell.headset_button(HeadsetButton::HangUp);
    let _ = shell.headset_button(HeadsetButton::Mute);
    assert_eq!(shell.core.command_log.len(), commands);
    assert!(matches!(
        shell.core.state().call_state,
        CallState::Incoming { .. }
    ));
}

#[test]
fn the_volume_buttons_move_the_speaker_volume_during_a_call() {
    let mut shell = test_shell();
    let volume = |shell: &Shell| shell.core.state().audio_codecs.speaker_volume;
    let _ = shell.headset_button(HeadsetButton::Louder);
    assert_eq!(volume(&shell), 100);
    put_active(&mut shell, 1);
    let _ = shell.headset_button(HeadsetButton::Louder);
    assert_eq!(volume(&shell), 110);
    for _ in 0..30 {
        let _ = shell.headset_button(HeadsetButton::Quieter);
    }
    assert_eq!(volume(&shell), 0);
}
