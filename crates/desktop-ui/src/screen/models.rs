//! Tabs, panels and forms of the screen.

use std::marker::PhantomData;
use std::num::{NonZeroU16, NonZeroU32};
use std::str::FromStr;

use app_core::{AppAction, BackupSelection, ExportBundle, HistoryRetention, SipLine};

/// Whether Settings have a window of their own; elsewhere they cover the phone.
pub const SETTINGS_WINDOW: bool = !cfg!(any(target_os = "android", target_os = "ios"));

/// Primary navigation tabs in the main phone window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NavTab {
    #[default]
    Phone,
    Contacts,
    History,
    Parking,
}

/// Sub-tab inside the toggleable side Console window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConsoleTab {
    #[default]
    Contacts,
    History,
    Parking,
}

/// The sections of Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    Lines,
    Audio,
    Calls,
    Display,
    Appearance,
    Data,
    About,
}

impl SettingsTab {
    pub const ALL: [Self; 7] = [
        Self::Lines,
        Self::Audio,
        Self::Calls,
        Self::Display,
        Self::Appearance,
        Self::Data,
        Self::About,
    ];
    pub const FIRST: Self = Self::Lines;
    pub const LAST: Self = Self::About;

    pub fn previous(self) -> Option<Self> {
        let at = Self::ALL.iter().position(|tab| *tab == self)?;
        Self::ALL.get(at.checked_sub(1)?).copied()
    }

    pub fn next(self) -> Option<Self> {
        let at = Self::ALL.iter().position(|tab| *tab == self)?;
        Self::ALL.get(at + 1).copied()
    }
}

/// Sub-panel shown inside the active call screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InCallPanel {
    #[default]
    Actions,
    Keypad,
    Transfer,
}

/// Sub-tabs inside the SIP line editor view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LineEditorTab {
    #[default]
    Auth,
    Transport,
    CodecsNat,
}

impl LineEditorTab {
    pub const ALL: [Self; 3] = [Self::Auth, Self::Transport, Self::CodecsNat];
}

/// Draft state for the Settings SIP Line Create/Edit view.
#[derive(Debug, Clone)]
pub struct LineEditorModal {
    pub editing_index: Option<usize>,
    /// Settings were opened only for this editor and close with it.
    pub opened_settings: bool,
    pub advanced: bool,
    pub tab: LineEditorTab,
    /// The numbers are typed below; the ones in here are those of the line as it was opened.
    pub draft: SipLine,
    pub port: NumberText<NonZeroU16>,
    pub backup_port: NumberText<NonZeroU16>,
    pub register_expires: NumberText<NonZeroU32>,
}

impl LineEditorModal {
    pub fn is_valid(&self) -> bool {
        self.port.is_valid() && self.backup_port().is_some() && self.register_expires.is_valid()
    }

    /// Without one, the port of the backup server means nothing and cannot be typed.
    pub fn has_backup_server(&self) -> bool {
        !self.draft.backup_server.trim().is_empty()
    }

    /// `None` while the typed port is unusable. One that cannot be corrected on screen, because there
    /// is no backup server, gives way to the saved one.
    fn backup_port(&self) -> Option<Option<NonZeroU16>> {
        match self.backup_port.value() {
            Ok(port) => Some(port),
            Err(_) if self.has_backup_server() => None,
            Err(_) => Some(self.draft.backup_port),
        }
    }

    /// The line with the typed numbers; `None` while one of them is unusable.
    pub fn finished_line(&self) -> Option<SipLine> {
        Some(SipLine {
            port: self.port.value().ok()?,
            backup_port: self.backup_port()?,
            register_expires: self.register_expires.value().ok()?,
            ..self.draft.clone()
        })
    }
}

/// An optional number while it is being typed.
#[derive(Debug, Clone)]
pub struct NumberText<T> {
    text: String,
    number: PhantomData<T>,
}

impl<T: FromStr + ToString> NumberText<T> {
    pub fn new(value: Option<T>) -> Self {
        Self {
            text: value.map(|number| number.to_string()).unwrap_or_default(),
            number: PhantomData,
        }
    }

    /// Takes over what was typed; only digits can be part of it.
    pub fn set(&mut self, typed: &str) {
        self.text = typed.chars().filter(char::is_ascii_digit).collect();
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// `None` when nothing is typed, an error when the number does not fit.
    pub fn value(&self) -> Result<Option<T>, T::Err> {
        if self.text.is_empty() {
            return Ok(None);
        }
        self.text.parse().map(Some)
    }

    pub fn is_valid(&self) -> bool {
        self.value().is_ok()
    }
}

/// A deletion from the call history that waits for the user's yes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryDelete {
    All,
    OlderThan(u64),
    /// Keeping calls for a shorter time from now on.
    Keep(HistoryRetention),
}

impl HistoryDelete {
    pub fn into_action(self) -> AppAction {
        match self {
            Self::All => AppAction::ClearHistory,
            Self::OlderThan(days) => AppAction::PruneCalls(days),
            Self::Keep(period) => AppAction::SetHistoryRetention(period),
        }
    }
}

/// A backup file that was read, and the parts of it to take.
#[derive(Debug, Clone)]
pub struct PendingImport {
    pub bundle: ExportBundle,
    pub selection: BackupSelection,
}

impl PendingImport {
    pub fn into_action(self) -> AppAction {
        AppAction::BundleImported {
            bundle: Box::new(self.bundle),
            selection: self.selection,
        }
    }
}

/// What of a call was put on the clipboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Copied {
    CallId(u64),
    Statistics(u64),
}
