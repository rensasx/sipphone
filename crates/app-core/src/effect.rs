//! What follows from an action. Plain data: the state says what has to happen, `AppCore` does it.

use sip_core::{LineId, SipCommand};

use crate::models::{CallLogEntry, HeadsetSignal, StoredFile};

/// Something `AppCore` has to do because of an action, in the order it was named.
#[derive(Debug, Clone)]
pub enum Effect {
    /// Tells the engine; its outcome comes back as events.
    Engine(Box<SipCommand>),
    /// Starts the engine, unless it runs already.
    StartEngine,
    /// The engine died and has to be replaced.
    RestartEngine,
    /// Asks the engine which devices calls use now.
    FindDevicesInUse,
    /// Hands the call that is being dialed to the engine.
    Dial {
        number: String,
        pickup: bool,
    },
    /// Registers this line with the settings it has now.
    Register(LineId),
    /// Registers every line and unregisters those of `previous` that are gone.
    RegisterAll {
        previous: Vec<LineId>,
    },
    Unregister(LineId),
    /// Records this call, into the file it already has if it was recorded before.
    Record(u64),
    /// Lets the writer complete the file of this call, if it has one.
    CompleteRecording(u64),
    /// Writes the file with what the state holds now.
    Save(StoredFile),
    Run(JobKind),
    Play(Sound),
}

impl Effect {
    pub fn engine(command: SipCommand) -> Self {
        Self::Engine(Box::new(command))
    }
}

/// Background work with the user's data or the devices of the system.
#[derive(Debug, Clone)]
pub enum JobKind {
    DetectAudioDevices,
    LoadTls {
        ca_path: String,
        cert_path: String,
        key_path: String,
    },
    /// Looks whether another program changed the file.
    CheckContactsFile,
    LoadContacts,
    /// Writes finished calls, the one that ended first at the front.
    StoreCalls(Vec<CallLogEntry>),
    StoreRecordingPath {
        stored_id: u64,
        path: String,
    },
    RemoveCall(u64),
    RemoveAllCalls,
    /// Removes calls older than this many days.
    PruneCalls(u64),
    MeasureCallsDb,
    ForgetLinePassword(LineId),
    LogHeadsetSignal(HeadsetSignal),
}

/// Something to hear.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sound {
    /// The chosen ringtone, once.
    Ringtone,
    /// The recording in this file.
    Recording(String),
    /// Ends the recording that plays.
    NoRecording,
}

#[cfg(test)]
mod tests;
