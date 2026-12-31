//! What is known of somebody else's extension.

/// BLF lamp state. Runtime only: it comes from the PBX, never from disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Presence {
    /// No BLF data from a PBX (not subscribed, or no answer yet).
    #[default]
    Unknown,
    Available,
    /// Somebody calls the extension.
    Ringing,
    /// The extension calls somebody who has not answered yet. Not every PBX tells it from `Busy`.
    Calling,
    /// In a call that it has put on hold.
    OnHold,
    /// In a call.
    Busy,
}

/// Whether an extension can be called. In rising order: what holds for one of several phones that share it
/// counts as far as it helps a caller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Reach {
    /// It is not registered.
    Unreachable,
    /// It refuses calls.
    DoNotDisturb,
    /// Also as long as the PBX does not say otherwise.
    #[default]
    Reachable,
}

impl Presence {
    /// Whether the extension has a call, answered or not.
    pub const fn is_in_use(self) -> bool {
        matches!(
            self,
            Self::Ringing | Self::Calling | Self::OnHold | Self::Busy
        )
    }

    /// The busier of two lamp states. Whoever is in a call of their own is not shown as free to answer.
    pub fn max_busy(self, other: Presence) -> Presence {
        let rank = |p: Presence| match p {
            Presence::Busy => 4,
            Presence::Calling => 3,
            Presence::OnHold => 2,
            Presence::Ringing => 1,
            Presence::Available | Presence::Unknown => 0,
        };
        if rank(other) > rank(self) {
            other
        } else {
            self
        }
    }
}
