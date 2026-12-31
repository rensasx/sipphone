//! What the app has to tell the user about something it did. A shell puts it into words.

use super::StoredFile;

/// The outcome shown in the settings window until the next one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    LineCreated,
    LineUpdated,
    LineRemoved,
    BackupExported,
    BackupImported,
    SupportInfoCopied,
    /// Values of a file that mean nothing to this version became the defaults.
    ValuesReset {
        file: StoredFile,
        /// The name of the copy that still has them; `None`: the user wants no copies.
        backup: Option<String>,
    },
    Failed {
        failure: Failure,
        /// The error as the OS or a library reported it, never translated.
        reason: String,
    },
}

impl Notice {
    pub fn failed(failure: Failure, reason: impl ToString) -> Self {
        Self::Failed {
            failure,
            reason: reason.to_string(),
        }
    }
}

/// What could not be done.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    SaveSettings,
    SaveLines,
    SaveContacts,
    SaveCall,
    PruneCalls,
    RecordCall,
    UseEngine,
    ExportBackup,
    ImportBackup,
}
