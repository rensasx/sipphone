//! What the lists of the PBX tell: its extensions and its places for parked calls.

use std::time::Instant;

use super::sip::user_of;

/// Whether the PBX names its extensions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum ExtensionList {
    /// It was asked; until it answers no contact is watched on its own.
    Asked,
    /// It does, and says which of them can be reached.
    Offered,
    /// It does, but every contact has to be watched on its own to know whether it can be reached.
    WithoutPresence,
    #[default]
    Missing,
}

/// A place where the PBX parks a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParkingPlace {
    /// `701@pbx.example`; calling it takes the parked call back.
    pub number: String,
    pub name: Option<String>,
    /// Since when a call has been seen there; `None` when the place is free.
    pub taken_since: Option<Instant>,
}

impl ParkingPlace {
    pub fn title(&self) -> &str {
        self.name.as_deref().unwrap_or(user_of(&self.number))
    }

    pub fn parked_secs(&self) -> Option<u64> {
        self.taken_since.map(|since| since.elapsed().as_secs())
    }
}
