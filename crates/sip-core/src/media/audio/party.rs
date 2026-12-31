//! How one call takes part in the sound that all calls share.

use std::sync::atomic::{AtomicBool, Ordering};

/// Set by the call and read by the hub for every frame.
#[derive(Debug, Default)]
pub struct Party {
    muted: AtomicBool,
    conference: AtomicBool,
}

impl Party {
    /// `muted`: the call does not get the microphone. `conference`: it gets what the other calls
    /// of the conference say, and they get what it says.
    pub fn set(&self, muted: bool, conference: bool) {
        self.muted.store(muted, Ordering::Relaxed);
        self.conference.store(conference, Ordering::Relaxed);
    }

    pub fn is_muted(&self) -> bool {
        self.muted.load(Ordering::Relaxed)
    }

    pub fn is_in_conference(&self) -> bool {
        self.conference.load(Ordering::Relaxed)
    }
}
