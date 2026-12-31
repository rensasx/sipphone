//! Every event the reducer understands.

use super::*;
use crate::models::TlsMaterial;

/// Everything that changes the application: what the user decided, timers, loaded data and engine
/// events. What only changes the screen (an open menu, typed text) belongs to the shell.
#[derive(Debug, Clone)]
pub enum AppAction {
    TickCall,
    ToggleSeparateConsoleWindow,
    ToggleDockConsole,
    ToggleAlwaysOnTop,
    ToggleExpertMode,
    /// Opens or closes the statistics window of the call on screen.
    ToggleStatistics,
    /// Closes the statistics window of this call.
    CloseStatistics(u64),
    SelectLine(usize),
    ToggleLineEnabled(usize),
    ToggleDnd,
    /// Do Not Disturb of one line, by its place in the list.
    ToggleLineDnd(usize),
    SetDndAtStart(DndAtStart),
    /// How long Do Not Disturb lasts once it is switched on; 0: until it is switched off.
    SetDndMinutes(u32),
    /// Tells everybody this status, saved or not; `None`: nothing any more.
    ChooseStatus(Option<SavedStatus>),
    /// Keeps a new status to choose, or replaces the one at `index`.
    SaveStatus {
        index: Option<usize>,
        status: SavedStatus,
    },
    DeleteStatus(usize),
    /// The time has come for something that ends by itself.
    EndWhatIsDue,
    /// Calls this number on the selected line.
    DialTarget {
        number: String,
        contact_name: Option<String>,
    },
    /// Directed call pickup (RFC 3891) for a ringing BLF contact.
    PickupBlf {
        number: String,
        contact_name: Option<String>,
    },
    AcceptCall,
    /// Time to play the ringtone again for the ringing call.
    Ring,
    SilenceIncoming,
    /// Ends the call: cancels while dialing, declines while ringing, hangs up once answered.
    HangupCall,
    /// The engine accepted the outgoing call and numbered it.
    CallStarted(u64),
    /// The outgoing call could not even be sent to the engine.
    CallStartFailed(String),
    /// One keypad tone (DTMF) into the call on screen.
    SendDtmf(char),
    ToggleMute,
    ToggleSpeakerphone,
    ToggleHold,
    /// Transfer the call to this number; the shell hands it to the engine.
    ExecuteTransfer(String),
    ParkCall,
    SetCallStats(CallStatsMode),
    ActiveCallNoteChanged(String),
    AddContact {
        name: String,
        number: String,
    },
    ChangeContact {
        id: u64,
        name: String,
        number: String,
    },
    ToggleFavoriteContact(u64),
    /// Lets the calls of this contact ring during Do Not Disturb, or no longer.
    ToggleRingsInDnd(u64),
    DeleteContact(u64),
    DeleteHistoryEntry(u64),
    ClearHistory,
    SaveHistoryContact(String),
    SetTheme(ThemeMode),
    CycleThemeMode,
    SetLanguage(Language),
    SetAccent(AccentColor),
    SetSurfaceOpacity(SurfaceOpacity),
    ToggleCompactKeypad,
    ToggleKeypadLetters,
    ToggleShowDomain,
    ToggleShowBlf,
    ToggleBlfTimer(Presence),
    /// Lets a second incoming call ring while a call is running.
    ToggleCallWaiting,
    /// The display chip: call waiting on or off for now only; the saved preference stays.
    ToggleCallWaitingNow,
    /// Joins the calls on hold with the current one into one conference.
    StartConference,
    /// Lets nobody hear this participant of the conference, or everybody again.
    ToggleSilenced(u64),
    /// Lets this participant of the conference hear nobody, or everybody again.
    ToggleDeafened(u64),
    /// Ends the call with one participant of the conference; the others talk on.
    HangupParticipant(u64),
    /// Silence limit of a running call, in seconds.
    SetMediaTimeout(u32),
    /// Answers the waiting call and puts the running one on hold.
    AnswerWaiting,
    /// Declines the waiting call and stays on the running one.
    RejectWaiting,
    /// Puts the active call on hold and opens the dialer to place a second (consult) call.
    StartAddCall,
    /// Swaps the foreground call with the held call identified by `call_id`.
    SwitchCall(u64),
    /// Attended transfer (RFC 3891): transfers the active call to the held call `target_call_id`.
    CompleteTransfer(u64),
    /// Starts or stops recording the active call to a local WAV file.
    ToggleRecording,
    SetRecordingDir(String),
    /// The OS default recordings folder, resolved once at startup for display.
    DefaultRecordingDirDetected(String),
    ClearRecordingDir,
    ToggleRecordingBeep,
    RecordingSaved {
        call_id: u64,
        path: String,
    },
    /// The recording cannot be written, so the call must not look recorded.
    RecordingFailed {
        call_id: u64,
        reason: String,
    },
    PlayRecording(u64, String),
    StopRecordingPlayback,
    /// Stores a new line, or replaces the line at `index`.
    SaveLine {
        index: Option<usize>,
        draft: Box<SipLine>,
    },
    DeleteLine(usize),
    SetAudioInventory {
        inputs: Vec<String>,
        outputs: Vec<String>,
        mobile_routing: bool,
    },
    RefreshAudioDevices,
    SelectMicDevice(String),
    SelectSpeakerDevice(String),
    TogglePreferHeadset,
    ToggleSwitchToNewHeadset,
    /// Where the Speaker button takes a call; `None`: the engine finds a loudspeaker.
    SelectLoudspeaker(Option<String>),
    /// A headset sent something the shell does not understand.
    HeadsetSignal(crate::HeadsetSignal),
    /// Where incoming calls ring; `None` is the chosen speaker.
    SelectRingDevice(Option<String>),
    ToggleRingOnCallDevice,
    SelectRingtone(Ringtone),
    PreviewRingtone,
    /// Percent; takes effect at once. Not saved until [`AppAction::StoreVolumes`], because a
    /// slider sends many of these.
    SetMicrophoneVolume(u16),
    SetSpeakerVolume(u16),
    /// The volume slider was let go.
    StoreVolumes,
    ToggleNoiseSuppression,
    ToggleEchoCancellation,
    ToggleAutomaticGain,
    ToggleAutoAnswer,
    SetHistoryRetention(HistoryRetention),
    /// Removes calls older than this many days.
    PruneCalls(u64),
    ConfigLoaded(Box<PersistedConfig>),
    LinesLoaded(PersistedLines),
    ContactsLoaded(Vec<Contact>),
    /// Time to look whether another program changed `contacts.json`.
    CheckContactsFile,
    ContactsFileChecked(Option<SystemTime>),
    ContactsSaved(Option<SystemTime>),
    TlsMaterialLoaded(TlsMaterial),
    /// A report from the SIP engine, such as a line's registration result.
    SipEvent(SipEvent),
    /// The file exists but could not be read; saving it stays blocked.
    FileUnreadable(StoredFile),
    /// The file does not exist yet, so defaults apply and saving is allowed.
    FileMissing(StoredFile),
    HistoryLoaded(Vec<CallLogEntry>),
    /// `calls.db` assigned `stored_id` to the entry added as `local_id`.
    CallStored {
        local_id: u64,
        stored_id: u64,
    },
    CallsDbStatsUpdated(CallsDbStats),
    BundleImported {
        bundle: Box<ExportBundle>,
        selection: BackupSelection,
    },
    SettingsNotice(Notice),
    DismissNotice,
}
