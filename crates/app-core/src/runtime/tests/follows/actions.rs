//! At least one of every action.

use super::*;
use crate::models::{
    AccentColor, BackupSelection, CallStatsMode, CallsDbStats, DndAtStart, HistoryRetention,
    Language, Presence, Ringtone, SavedStatus, StoredFile, SurfaceOpacity, ThemeMode, TlsMaterial,
};
use sip_core::{Inbound, Refusal, TransferTarget, Transport};

/// What the user does with the settings.
fn settings() -> Vec<AppAction> {
    use AppAction as A;
    vec![
        A::ToggleSeparateConsoleWindow,
        A::ToggleDockConsole,
        A::ToggleAlwaysOnTop,
        A::ToggleExpertMode,
        A::SetCallStats(CallStatsMode::Detailed),
        A::SetTheme(ThemeMode::LightFrost),
        A::CycleThemeMode,
        A::SetLanguage(Language::Lt),
        A::SetAccent(AccentColor::Coral),
        A::SetSurfaceOpacity(SurfaceOpacity::Solid),
        A::ToggleCompactKeypad,
        A::ToggleKeypadLetters,
        A::ToggleShowDomain,
        A::ToggleShowBlf,
        A::ToggleBlfTimer(Presence::Available),
        A::ToggleCallWaiting,
        A::ToggleCallWaitingNow,
        A::SetDndAtStart(DndAtStart::AsLeft),
        A::SetDndMinutes(30),
        A::ChooseStatus(Some(SavedStatus {
            dnd: true,
            ..SavedStatus::default()
        })),
        A::ChooseStatus(None),
        A::SaveStatus {
            index: None,
            status: SavedStatus::default(),
        },
        A::DeleteStatus(0),
        A::EndWhatIsDue,
        A::SetMediaTimeout(77),
        A::SetRecordingDir(String::from("/tmp/recordings")),
        A::ClearRecordingDir,
        A::ToggleRecordingBeep,
        A::RefreshAudioDevices,
        A::SelectMicDevice(String::from("USB")),
        A::SelectSpeakerDevice(String::from("USB")),
        A::TogglePreferHeadset,
        A::ToggleSwitchToNewHeadset,
        A::SelectLoudspeaker(Some(String::from("Desk"))),
        A::SelectRingDevice(Some(String::from("Desk"))),
        A::ToggleRingOnCallDevice,
        A::SelectRingtone(Ringtone::ClassicBell),
        A::PreviewRingtone,
        A::SetMicrophoneVolume(33),
        A::SetSpeakerVolume(44),
        A::StoreVolumes,
        A::ToggleNoiseSuppression,
        A::ToggleEchoCancellation,
        A::ToggleAutomaticGain,
        A::ToggleAutoAnswer,
        A::SetHistoryRetention(HistoryRetention::Days30),
        A::DismissNotice,
        A::SettingsNotice(Notice::BackupExported),
    ]
}

/// What the user does with lines, contacts and the history.
fn data() -> Vec<AppAction> {
    use AppAction as A;
    let (name, number) = (String::from("Carl"), String::from("1003@127.0.0.1"));
    let draft = |number| Box::new(line(number));
    vec![
        A::SelectLine(1),
        A::ToggleLineEnabled(0),
        A::ToggleLineEnabled(1),
        A::SaveLine {
            index: None,
            draft: draft(3),
        },
        A::SaveLine {
            index: Some(0),
            draft: draft(1),
        },
        A::DeleteLine(0),
        A::DeleteLine(1),
        A::AddContact {
            name: name.clone(),
            number: number.clone(),
        },
        A::ChangeContact {
            id: 1,
            name,
            number,
        },
        A::ToggleFavoriteContact(1),
        A::ToggleRingsInDnd(1),
        A::DeleteContact(1),
        A::DeleteHistoryEntry(1),
        A::ClearHistory,
        A::SaveHistoryContact(String::from("103")),
        A::PruneCalls(0),
        A::PruneCalls(30),
        A::PlayRecording(1, String::from("call.wav")),
        A::StopRecordingPlayback,
    ]
}

/// What the user does with calls.
fn call_actions() -> Vec<AppAction> {
    use AppAction as A;
    let pickup = |number: &str| A::PickupBlf {
        number: String::from(number),
        contact_name: None,
    };
    vec![
        A::TickCall,
        A::ToggleStatistics,
        A::CloseStatistics(CURRENT),
        A::ToggleDnd,
        A::ToggleLineDnd(0),
        dial("104"),
        pickup("1001@127.0.0.1"),
        pickup("101@127.0.0.1"),
        A::AcceptCall,
        A::Ring,
        A::SilenceIncoming,
        A::HangupCall,
        A::CallStarted(CURRENT),
        A::CallStartFailed(String::from("no way")),
        A::SendDtmf('5'),
        A::ToggleMute,
        A::ToggleSpeakerphone,
        A::ToggleHold,
        A::ExecuteTransfer(String::from("105")),
        A::ParkCall,
        A::ActiveCallNoteChanged(String::from("a note")),
        A::StartConference,
        A::ToggleSilenced(OTHER),
        A::ToggleDeafened(OTHER),
        A::HangupParticipant(OTHER),
        A::AnswerWaiting,
        A::RejectWaiting,
        A::StartAddCall,
        A::SwitchCall(OTHER),
        A::CompleteTransfer(OTHER),
        A::ToggleRecording,
    ]
}

/// What comes from outside: files, jobs, headsets.
fn answers() -> Vec<AppAction> {
    use AppAction as A;
    let mut other = AppCore::new(None).0.state;
    other.lines = vec![line(2), line(4)];
    other.compact_keypad = !other.compact_keypad;
    other.history_retention = HistoryRetention::Days7;
    let selection = BackupSelection {
        settings: true,
        sip_lines: true,
        passwords: false,
        contacts: true,
    };
    vec![
        A::DefaultRecordingDirDetected(String::from("/tmp/calls")),
        A::RecordingSaved {
            call_id: BEFORE,
            path: String::from("call.wav"),
        },
        A::RecordingSaved {
            call_id: 99,
            path: String::from("call.wav"),
        },
        A::RecordingFailed {
            call_id: CURRENT,
            reason: String::from("the disk is full"),
        },
        A::SetAudioInventory {
            inputs: vec![String::from("Default"), String::from("USB")],
            outputs: vec![String::from("Default")],
            mobile_routing: false,
        },
        A::HeadsetSignal(crate::HeadsetSignal {
            headset: String::from("Headset"),
            vendor: 1,
            product: 2,
            report: vec![3],
            descriptor: None,
        }),
        A::ConfigLoaded(Box::new(other.to_persisted())),
        A::LinesLoaded(other.to_persisted_lines()),
        A::ContactsLoaded(Vec::new()),
        A::CheckContactsFile,
        A::ContactsFileChecked(None),
        A::ContactsFileChecked(Some(std::time::UNIX_EPOCH)),
        A::ContactsSaved(Some(std::time::UNIX_EPOCH)),
        A::TlsMaterialLoaded(TlsMaterial::default()),
        A::FileUnreadable(StoredFile::Config),
        A::FileUnreadable(StoredFile::Lines),
        A::FileMissing(StoredFile::Config),
        A::FileMissing(StoredFile::Lines),
        A::HistoryLoaded(Vec::new()),
        A::CallStored {
            local_id: 1,
            stored_id: 7,
        },
        A::CallsDbStatsUpdated(CallsDbStats::default()),
        A::BundleImported {
            bundle: Box::new(other.to_export_bundle(selection)),
            selection,
        },
    ]
}

/// What the engine reports.
fn events() -> Vec<AppAction> {
    let line_id = LineId::from_u128(1);
    let registration = |state| SipEvent::Registration { line_id, state };
    let events = vec![
        registration(RegistrationState::Registering),
        registration(RegistrationState::Failed {
            reason: String::from("no network"),
        }),
        registration(RegistrationState::Unregistered),
        SipEvent::TransportFound {
            line_id,
            transport: Transport::Tls,
        },
        SipEvent::Inbound {
            line_id,
            inbound: Inbound::Silent,
        },
        SipEvent::Refused {
            line_id,
            number: String::from("300"),
            name: None,
            diverted_from: None,
            why: Refusal::DoNotDisturb,
        },
        SipEvent::FeatureCode {
            line_id,
            code: String::from("*78"),
            outcome: Err(String::from("not found")),
        },
        SipEvent::PbxDnd {
            line_id,
            state: Ok(true),
        },
        SipEvent::PbxDnd {
            line_id,
            state: Err(sip_core::NoPbxDnd::NotOffered(String::from(
                "489 Bad Event",
            ))),
        },
        SipEvent::AudioDevices(None),
        speakerphone(true),
        SipEvent::SpeakerphoneFailed {
            reason: String::from("busy"),
        },
        SipEvent::Calls(CallsState::default()),
        SipEvent::Stopped {
            reason: String::from("gone"),
        },
        incoming(30),
        call(CURRENT, CallEvent::Ringing),
        call(CURRENT, CallEvent::Answered),
        call(CURRENT, CallEvent::Notice(String::from("transfer refused"))),
        call(
            CURRENT,
            CallEvent::TransferProgress {
                target: TransferTarget::Number(String::from("105")),
                status: None,
            },
        ),
        ended(CURRENT, CallEnd::RemoteHangup),
        ended(OTHER, CallEnd::Busy),
        ended(99, CallEnd::RemoteHangup),
    ];
    let events = events.into_iter().map(AppAction::SipEvent);
    events.chain([registered(2)]).collect()
}

pub(super) fn all_actions() -> Vec<AppAction> {
    [settings(), data(), call_actions(), answers(), events()].concat()
}
