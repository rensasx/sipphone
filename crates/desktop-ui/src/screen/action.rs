//! What a click, a key or a timer means for the screen.

use app_core::{
    AppAction, Codec, DndAnswer, DtlsCertificate, DtmfMode, HistoryFilter, SrtpMode,
    TransferMethod, Transport, TurnTransport, UserActivity,
};

use super::models::{
    ConsoleTab, HistoryDelete, InCallPanel, LineEditorTab, NavTab, PendingImport, SettingsTab,
};

/// Text typed into a password field. `Debug` never shows it, so a `ScreenAction` log is safe.
#[derive(Clone)]
pub struct SecretText(pub String);

impl std::fmt::Debug for SecretText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SecretText(<redacted>)")
    }
}

/// The message of every view: a change of the screen itself, or an action for `app-core`.
#[derive(Debug, Clone)]
pub enum ScreenAction {
    /// Not about the screen: `app-core` handles it.
    App(AppAction),
    TickAnim,
    SystemThemeChanged(bool),
    SelectNav(NavTab),
    /// Shows a console tab, in the main window or beside it; the shell knows which.
    ToggleConsoleTab(ConsoleTab),
    SetConsoleTab(ConsoleTab),
    ToggleLineMenu,
    ToggleAppMenu,
    ToggleStatusMenu,
    /// What the user types in place of a saved status.
    OwnStatusChanged(String),
    TellOwnStatus,
    /// Opens the statuses in Settings.
    EditStatusList,
    /// Opens the form for the status at this place, or for a new one.
    EditStatus(Option<usize>),
    SetStatusActivity(UserActivity),
    SetStatusText(String),
    ToggleStatusDnd,
    SetStatusMinutes(u32),
    SaveStatusForm,
    CancelStatusForm,
    /// A click outside an open top-bar dropdown.
    DismissMenus,
    EscapePressed,
    QuitApp,
    /// The keys that quit were pressed: they have to be held.
    /// The user wants to quit: asked first where the app has windows.
    AskQuit,
    CancelQuit,
    DialInputChanged(String),
    PressDigit(char),
    PressChar(char),
    ZeroKeyDown,
    ZeroKeyUp,
    BackspaceDigit,
    ClearDial,
    OpenDialContextMenu,
    CloseDialContextMenu,
    PasteToDialer,
    PasteAndCall,
    CopyDialInput,
    ApplyPastedText(String),
    ApplyPasteAndCall(String),
    /// Calls the number in the dial field.
    StartCall,
    SetInCallPanel(InCallPanel),
    TransferTargetChanged(String),
    ContactSearchChanged(String),
    ToggleFavoritesOnly,
    ToggleAddContactForm,
    NewContactNameChanged(String),
    NewContactNumberChanged(String),
    SaveNewContact,
    /// Opens the contact's row for editing in place.
    EditContact(u64),
    SaveContactEdit,
    /// Closes the add form or the in-place editor and drops the draft.
    CancelContactForm,
    RequestDeleteContact(u64),
    CancelDeleteContact,
    SetHistoryFilter(HistoryFilter),
    /// Opens Settings, or brings their window to the front.
    OpenSettings,
    SelectSettingsTab(SettingsTab),
    /// Every setting is saved when it changes; only the draft of a line is dropped.
    CloseSettings,
    /// Puts what support needs to know on the clipboard.
    CopySupportInfo,
    /// Puts the `Call-ID` of this call on the clipboard; the logs of a PBX find the call by it.
    CopyCallId(u64),
    /// Puts everything the statistics window of this call shows on the clipboard, for support.
    CopyStatistics(u64),
    /// Escape in Settings: closes the line editor, or Settings when none is open.
    SettingsEscapePressed,
    BrowseRecordingDir,
    ToggleBackupSettings,
    ToggleBackupLines,
    ToggleBackupPasswords,
    ToggleBackupContacts,
    ExportSettings,
    ImportSettings,
    /// The chosen file was read; it is applied at once unless the user has to agree first.
    BackupRead(Box<PendingImport>),
    ConfirmImport,
    CancelImport,
    UpdatePruneDaysInput(String),
    PruneOldCallsNow,
    /// Asks before the history loses calls; a longer period loses none and holds at once.
    AskHistoryDelete(HistoryDelete),
    ConfirmHistoryDelete,
    CancelHistoryDelete,
    OpenNewLineModal,
    /// From the line menu too: then closing the editor closes the Settings opened for it.
    OpenEditLineModal(usize),
    ToggleLineEditorAdvanced,
    SelectLineEditorTab(LineEditorTab),
    CloseLineModal,
    SaveLineModal,
    UpdateDraftLabel(String),
    UpdateDraftDisplayName(String),
    UpdateDraftExtension(String),
    UpdateDraftSipServer(String),
    UpdateDraftBackupServer(String),
    UpdateDraftBackupPort(String),
    UpdateDraftDomain(String),
    UpdateDraftOutboundProxy(String),
    UpdateDraftInboundProxy(String),
    UpdateDraftUsername(String),
    UpdateDraftAuthId(String),
    UpdateDraftPassword(SecretText),
    UpdateDraftPort(String),
    UpdateDraftExpires(String),
    SetDraftTransport(Transport),
    UpdateDraftWsPath(String),
    SetDraftSrtp(SrtpMode),
    SetDraftDtlsCertificate(DtlsCertificate),
    SetDraftDtmf(DtmfMode),
    SetDraftTransfer(TransferMethod),
    UpdateDraftTransferDtmf(String),
    UpdateDraftParkTarget(String),
    UpdateDraftPickupPrefix(String),
    UpdateDraftExtensionList(String),
    UpdateDraftParkingList(String),
    ToggleDraftPublishState,
    ToggleDraftDnd,
    SetDraftDndAnswer(DndAnswer),
    ToggleDraftDndSync,
    UpdateDraftDndOnCode(String),
    UpdateDraftDndOffCode(String),
    ToggleDraftIce,
    ToggleDraftStun,
    UpdateDraftStunServer(String),
    ToggleDraftTurn,
    UpdateDraftTurnServer(String),
    SetDraftTurnTransport(TurnTransport),
    UpdateDraftTurnUsername(String),
    UpdateDraftTurnPassword(SecretText),
    ToggleDraftEnabled,
    ToggleDraftCodec(Codec),
    /// Moves the codec one place towards the first, the preferred one.
    RaiseDraftCodec(Codec),
    LowerDraftCodec(Codec),
}
