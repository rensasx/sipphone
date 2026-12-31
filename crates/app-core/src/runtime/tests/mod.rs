//! Which commands the engine gets, how it is restarted, and what happens when a recording fails.

use sip_core::{
    CallEvent, CallStatus, CallsState, LineId, LineStatus, SipCommand, SipEvent, SipLine,
};

use super::AppCore;
use crate::models::{Failure, Notice};
use crate::state::AppAction;

mod follows;
mod headset;
mod pickup;
mod restart;

/// A phone whose engine has just started, without a line.
pub(super) fn phone() -> AppCore {
    let mut core = AppCore::new(None).0;
    drop(core.handle(AppAction::FileUnreadable(crate::models::StoredFile::Config)));
    assert!(core.sip.is_some());
    core
}

fn send_event(core: &mut AppCore, event: SipEvent) {
    drop(core.handle(AppAction::SipEvent(event)));
}

fn put_incoming(core: &mut AppCore, call_id: u64) {
    send_event(
        core,
        SipEvent::Call {
            call_id,
            event: CallEvent::Incoming {
                line_id: LineId::from_u128(1),
                number: String::from("102"),
                name: None,
                diverted_from: None,
            },
        },
    );
    send_event(
        core,
        SipEvent::Calls(CallsState {
            current: Some(call_id),
            can_join: false,
            calls: vec![CallStatus {
                call_id,
                held: false,
                muted: false,
                recording: false,
                conference: false,
                silenced: false,
                deafened: call_id == 2,
                organizer: false,
            }],
        }),
    );
}

fn put_active(core: &mut AppCore, call_id: u64) {
    put_incoming(core, call_id);
    drop(core.handle(AppAction::AcceptCall));
    send_event(
        core,
        SipEvent::Call {
            call_id,
            event: CallEvent::Answered,
        },
    );
    core.command_log.clear();
}

#[test]
fn incoming_accept_and_reject_send_expected_commands() {
    let mut core = AppCore::new(None).0;
    put_incoming(&mut core, 10);
    drop(core.handle(AppAction::AcceptCall));
    assert!(matches!(
        core.command_log.as_slice(),
        [SipCommand::Answer { call_id: 10, .. }]
    ));

    let mut core = AppCore::new(None).0;
    put_incoming(&mut core, 11);
    drop(core.handle(AppAction::HangupCall));
    assert!(matches!(
        core.command_log.as_slice(),
        [SipCommand::Reject { call_id: 11 }]
    ));
}

#[test]
fn active_call_actions_send_matching_sip_commands() {
    let mut core = AppCore::new(None).0;
    put_active(&mut core, 5);

    drop(core.handle(AppAction::ToggleMute));
    assert!(matches!(
        core.command_log.last(),
        Some(SipCommand::SetMute {
            call_id: 5,
            muted: true
        })
    ));

    drop(core.handle(AppAction::ToggleHold));
    assert!(matches!(
        core.command_log.last(),
        Some(SipCommand::SetHold {
            call_id: 5,
            held: true
        })
    ));

    drop(core.handle(AppAction::StartAddCall));
    assert!(matches!(
        core.command_log.last(),
        Some(SipCommand::SetHold {
            call_id: 5,
            held: true
        })
    ));

    // Re-activate on a fresh core so subsequent active-call commands apply to call 5.
    let mut core = AppCore::new(None).0;
    put_active(&mut core, 5);
    drop(core.handle(AppAction::SendDtmf('9')));
    assert!(matches!(
        core.command_log.last(),
        Some(SipCommand::SendDtmf {
            call_id: 5,
            digit: '9'
        })
    ));

    drop(core.handle(AppAction::SelectMicDevice(String::from("USB Mic"))));
    assert!(matches!(
        core.command_log.last(),
        Some(SipCommand::StartAudio { call_id: 5, audio }) if audio.microphone == "USB Mic"
    ));

    drop(core.handle(AppAction::ToggleSwitchToNewHeadset));
    drop(core.handle(AppAction::TogglePreferHeadset));
    assert!(matches!(
        core.command_log.last(),
        Some(SipCommand::StartAudio { call_id: 5, audio }) if !audio.prefer_headset && !audio.switch_to_new_headset
    ));

    let default = String::from("System Default (Built-in)");
    drop(core.handle(AppAction::SelectMicDevice(default)));
    assert!(matches!(
        core.command_log.last(),
        Some(SipCommand::StartAudio { call_id: 5, audio }) if audio.microphone == "System Default"
    ));

    drop(core.handle(AppAction::ExecuteTransfer(String::from("200"))));
    assert!(matches!(
        core.command_log.last(),
        Some(SipCommand::Transfer { call_id: 5, target }) if target == "200"
    ));

    drop(core.handle(AppAction::CompleteTransfer(8)));
    assert!(matches!(
        core.command_log.last(),
        Some(SipCommand::AttendedTransfer {
            call_id: 5,
            target_call_id: 8
        })
    ));

    drop(core.handle(AppAction::ParkCall));
    assert!(matches!(
        core.command_log.last(),
        Some(SipCommand::Park { call_id: 5 })
    ));

    drop(core.handle(AppAction::SwitchCall(8)));
    assert!(matches!(
        core.command_log.last(),
        Some(SipCommand::SetHold {
            call_id: 8,
            held: false
        })
    ));
}

#[test]
fn waiting_call_answer_and_reject_send_commands() {
    let mut core = AppCore::new(None).0;
    put_active(&mut core, 1);
    send_event(
        &mut core,
        SipEvent::Call {
            call_id: 2,
            event: CallEvent::Incoming {
                line_id: LineId::from_u128(1),
                number: String::from("103"),
                name: None,
                diverted_from: None,
            },
        },
    );
    core.command_log.clear();

    drop(core.handle(AppAction::AnswerWaiting));
    assert!(matches!(
        core.command_log.as_slice(),
        [SipCommand::Answer { call_id: 2, .. }]
    ));

    let mut core = AppCore::new(None).0;
    put_active(&mut core, 1);
    send_event(
        &mut core,
        SipEvent::Call {
            call_id: 2,
            event: CallEvent::Incoming {
                line_id: LineId::from_u128(1),
                number: String::from("103"),
                name: None,
                diverted_from: None,
            },
        },
    );
    core.command_log.clear();

    drop(core.handle(AppAction::RejectWaiting));
    assert!(matches!(
        core.command_log.as_slice(),
        [SipCommand::Reject { call_id: 2 }]
    ));
}

#[test]
fn a_recording_whose_writer_is_gone_starts_a_new_file_next_time() {
    let mut core = AppCore::new(None).0;
    put_active(&mut core, 30);
    // The job is the writer: dropped, it takes nothing more.
    drop(core.handle(AppAction::ToggleRecording));
    core.command_log.clear();
    assert!(core.handle(AppAction::ToggleRecording).is_empty());
    assert!(core.command_log.is_empty(), "there is nobody to write it");

    assert_eq!(core.handle(AppAction::ToggleRecording).len(), 1);
    assert!(matches!(
        core.command_log[..],
        [SipCommand::SetRecording { sink: Some(_), .. }]
    ));
}

#[test]
fn recording_toggle_and_failure_send_set_recording_commands() {
    let mut core = AppCore::new(None).0;
    put_active(&mut core, 30);
    core.state.recording_dir = std::env::temp_dir()
        .join(format!("sipphone-core-rec-{}", std::process::id()))
        .display()
        .to_string();

    drop(core.handle(AppAction::ToggleRecording));
    assert!(matches!(
        core.command_log.last(),
        Some(SipCommand::SetRecording {
            call_id: 30,
            sink: Some(_),
            ..
        })
    ));
    assert!(core.recordings.contains_key(&30));

    // Recording failure removes writer, sends Stop recording (sink: None), and shows notice.
    drop(core.handle(AppAction::RecordingFailed {
        call_id: 30,
        reason: String::from("disk full"),
    }));
    assert!(!core.recordings.contains_key(&30));
    assert_eq!(
        core.state.settings_notice,
        Some(Notice::failed(Failure::RecordCall, "disk full"))
    );
    assert!(matches!(
        core.command_log.last(),
        Some(SipCommand::SetRecording {
            call_id: 30,
            sink: None,
            beep: false
        })
    ));
}

#[test]
fn auto_answer_and_do_not_disturb_reach_the_engine() {
    let mut core = phone();
    assert!(!core.state.audio_codecs.auto_answer);

    drop(core.handle(AppAction::ToggleAutoAnswer));
    assert!(matches!(
        core.command_log.last(),
        Some(SipCommand::SetAutoAnswer { audio: Some(_) })
    ));

    drop(core.handle(AppAction::ToggleDnd));
    assert!(matches!(
        core.command_log.last(),
        Some(SipCommand::SetDoNotDisturb(dnd)) if dnd.everywhere.is_some()
    ));

    drop(core.handle(AppAction::ToggleDnd));
    assert!(matches!(
        core.command_log.last(),
        Some(SipCommand::SetDoNotDisturb(dnd)) if dnd.everywhere.is_none()
    ));

    drop(core.handle(AppAction::SelectMicDevice(String::from("Headset Mic"))));
    assert!(matches!(
        core.command_log.last(),
        Some(SipCommand::SetAutoAnswer { audio: Some(a) }) if a.microphone == "Headset Mic"
    ));
}

#[test]
fn a_volume_reaches_the_engine_at_once_but_is_saved_only_when_the_slider_is_let_go() {
    let mut core = phone();
    drop(core.handle(AppAction::DismissNotice));
    core.command_log.clear();

    let jobs = core.handle(AppAction::SetSpeakerVolume(150));
    assert!(jobs.is_empty(), "nothing is written while it moves");
    assert!(matches!(
        core.command_log.as_slice(),
        [SipCommand::SetAudioTuning(t)] if t.speaker_percent == 150 && t.microphone_percent == 100
    ));
    assert_eq!(core.handle(AppAction::StoreVolumes).len(), 1);
    assert_eq!(core.command_log.len(), 1, "nothing changed for the engine");

    drop(core.handle(AppAction::SetMicrophoneVolume(u16::MAX)));
    assert_eq!(core.handle(AppAction::ToggleNoiseSuppression).len(), 1);
    assert!(matches!(
        core.command_log.last(),
        Some(SipCommand::SetAudioTuning(t))
            if t.microphone_percent == 200 && t.noise_suppression && !t.echo_cancellation
    ));
    assert_eq!(core.handle(AppAction::ToggleEchoCancellation).len(), 1);
    assert!(matches!(
        core.command_log.last(),
        Some(SipCommand::SetAudioTuning(t)) if t.echo_cancellation && !t.automatic_gain
    ));
    assert_eq!(core.handle(AppAction::ToggleAutomaticGain).len(), 1);
    assert!(matches!(
        core.command_log.last(),
        Some(SipCommand::SetAudioTuning(t)) if t.automatic_gain
    ));
}

#[test]
fn a_setting_and_a_line_are_stored_as_soon_as_they_change() {
    let mut core = AppCore::new(None).0;
    assert_eq!(core.handle(AppAction::ToggleAlwaysOnTop).len(), 1);
    let line = SipLine::new_template(LineId::from_u128(1), 1);
    let save = |index| AppAction::SaveLine {
        index,
        draft: Box::new(line.clone()),
    };
    assert_eq!(core.handle(save(None)).len(), 1);
    assert_eq!(core.handle(save(Some(0))).len(), 1);
}

#[test]
fn a_conference_is_started_and_ended_as_a_whole_and_participants_one_by_one() {
    let mut core = AppCore::new(None).0;
    put_active(&mut core, 1);
    drop(core.handle(AppAction::StartConference));
    let status = |call_id| CallStatus {
        call_id,
        held: false,
        muted: false,
        recording: false,
        conference: true,
        silenced: call_id == 2,
        deafened: call_id == 2,
        organizer: false,
    };
    let state = CallsState {
        current: Some(1),
        can_join: false,
        calls: vec![status(1), status(2)],
    };
    send_event(&mut core, SipEvent::Calls(state));
    drop(core.handle(AppAction::ToggleSilenced(1)));
    drop(core.handle(AppAction::ToggleSilenced(2)));
    drop(core.handle(AppAction::ToggleDeafened(1)));
    drop(core.handle(AppAction::ToggleDeafened(2)));
    drop(core.handle(AppAction::HangupParticipant(2)));
    drop(core.handle(AppAction::HangupCall));
    assert!(matches!(
        core.command_log.as_slice(),
        [
            SipCommand::Conference { call_id: 1 },
            SipCommand::SetSilenced {
                call_id: 1,
                silenced: true
            },
            SipCommand::SetSilenced {
                call_id: 2,
                silenced: false
            },
            SipCommand::SetDeafened {
                call_id: 1,
                deafened: true
            },
            SipCommand::SetDeafened {
                call_id: 2,
                deafened: false
            },
            SipCommand::Hangup { call_id: 2 },
            SipCommand::HangupConference { call_id: 1 },
        ]
    ));
}

#[test]
fn the_recording_of_a_conference_belongs_to_its_first_call() {
    let mut core = AppCore::new(None).0;
    put_active(&mut core, 2);
    let conference = |recorded| {
        let status = |call_id| CallStatus {
            call_id,
            held: false,
            muted: false,
            recording: recorded == Some(call_id),
            conference: true,
            silenced: false,
            deafened: false,
            organizer: false,
        };
        SipEvent::Calls(CallsState {
            current: Some(2),
            can_join: false,
            calls: vec![status(1), status(2)],
        })
    };
    send_event(&mut core, conference(None));
    drop(core.handle(AppAction::ToggleRecording));
    assert!(core.recordings.contains_key(&1) && !core.recordings.contains_key(&2));
    send_event(&mut core, conference(Some(1)));
    assert!(core.state.is_recording(), "whoever is on screen");
    drop(core.handle(AppAction::ToggleRecording));
    let [.., started, stopped] = core.command_log.as_slice() else {
        panic!("{:?}", core.command_log);
    };
    let of = |command: &SipCommand| match command {
        SipCommand::SetRecording { call_id, sink, .. } => Some((*call_id, sink.is_some())),
        _ => None,
    };
    assert_eq!(
        (of(started), of(stopped)),
        (Some((1, true)), Some((1, false)))
    );
}

/// The runtime waits once for the next end, and again when it came too early.
#[test]
fn a_job_waits_for_what_ends_by_itself() {
    let mut core = phone();
    let jobs = |core: &mut AppCore, action| core.handle(action).len();
    assert_eq!(jobs(&mut core, AppAction::SetDndMinutes(60)), 1);
    assert_eq!(jobs(&mut core, AppAction::ToggleDnd), 2, "saved and waited");
    assert_eq!(jobs(&mut core, AppAction::ToggleCallWaitingNow), 0);
    assert_eq!(jobs(&mut core, AppAction::EndWhatIsDue), 1, "too early");
    assert_eq!(jobs(&mut core, AppAction::ToggleDnd), 1, "only saved");

    drop(core.handle(AppAction::ToggleDnd));
    core.state.dnd_until = Some(1);
    let mut due = core.handle(AppAction::ToggleCallWaitingNow);
    let wait = due.pop().expect("a job for the new end");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("runtime");
    for action in runtime.block_on(wait) {
        drop(core.handle(action));
    }
    assert!(!core.state.dnd);
    assert_eq!(core.waits_until, None);
}
