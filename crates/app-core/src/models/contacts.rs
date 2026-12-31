//! Contact directory and BLF presence models.

use std::time::Instant;

use serde::{Deserialize, Serialize};
use sip_core::{Presence, Reach, UserStatus};

/// What holds on a line of this phone, for the contact that is this line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct OwnState {
    pub(crate) is_in_dnd: bool,
    pub(crate) status: Option<UserStatus>,
}

/// Address book & BLF contact entry.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Contact {
    pub id: u64,
    pub name: String,
    pub role: String,
    pub number: String,
    pub favorite: bool,
    /// Rings also while Do Not Disturb is on.
    #[serde(default)]
    pub rings_in_dnd: bool,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub blf_subscribe: bool,
    /// Whether calling the extension makes sense; BLF cannot show that by itself.
    #[serde(skip)]
    pub reach: Reach,
    /// What the person says about themselves.
    #[serde(skip)]
    pub status: Option<UserStatus>,
    /// It is a line of this phone.
    #[serde(skip)]
    pub(crate) own: Option<OwnState>,
    #[serde(skip)]
    pub presence: Presence,
    #[serde(skip)]
    pub presence_since: Option<Instant>,
    #[serde(skip)]
    pub blf_note: Option<String>,
    /// Only the list of the PBX names it, so it is shown but not saved. Changing it makes it the
    /// user's own.
    #[serde(skip)]
    pub from_pbx: bool,
    /// The list of the PBX tells its state, so it needs no subscription of its own.
    #[serde(skip)]
    pub listed: bool,
}

/// Whether the timer goes on: a call that is put on hold and taken back is one call.
fn is_the_same_time(before: Presence, now: Presence) -> bool {
    let is_in_call = |presence| matches!(presence, Presence::Busy | Presence::OnHold);
    before == now || (is_in_call(before) && is_in_call(now))
}

impl Contact {
    /// An extension the PBX named.
    pub(crate) fn named_by_pbx(id: u64, name: String, number: String) -> Self {
        Self {
            id,
            name,
            role: String::from("PBX"),
            number,
            favorite: false,
            rings_in_dnd: false,
            locked: false,
            blf_subscribe: true,
            reach: Reach::default(),
            status: None,
            own: None,
            presence: Presence::Unknown,
            presence_since: None,
            blf_note: None,
            from_pbx: true,
            listed: true,
        }
    }

    /// Shows what its PBX says now, and since when.
    pub(crate) fn show_lamp(&mut self, presence: Presence, note: Option<&str>) {
        self.presence_since = match (presence, self.presence_since) {
            (Presence::Unknown, _) => None,
            (_, Some(since)) if is_the_same_time(self.presence, presence) => Some(since),
            _ => Some(Instant::now()),
        };
        self.presence = presence;
        self.blf_note = note.map(str::to_owned);
    }

    /// Nothing is known of it any more.
    pub(crate) fn forget_state(&mut self) {
        self.show_lamp(Presence::Unknown, None);
        self.show_reach(Reach::default(), None);
    }

    pub(crate) fn show_reach(&mut self, reach: Reach, status: Option<UserStatus>) {
        self.reach = reach;
        self.status = status;
        if reach == Reach::Unreachable {
            self.presence_since = None;
        }
    }

    /// Takes over what the PBX last said about `other`, which has the same number.
    fn take_lamp_of(&mut self, other: &Self) {
        self.presence = other.presence;
        self.presence_since = other.presence_since;
        self.blf_note.clone_from(&other.blf_note);
        self.reach = other.reach;
        self.status.clone_from(&other.status);
        self.listed = other.listed;
    }

    /// Makes `own`, the user's contacts, the whole list again: each one takes over what `shown`
    /// knew about its number, and the extensions only the PBX names stay at the end.
    pub(crate) fn merge(mut own: Vec<Self>, shown: Vec<Self>) -> Vec<Self> {
        for contact in &mut own {
            let same = |other: &&Self| other.number.eq_ignore_ascii_case(&contact.number);
            if let Some(other) = shown.iter().find(same) {
                contact.take_lamp_of(other);
            }
        }
        for other in shown.into_iter().filter(|other| other.from_pbx) {
            if !own
                .iter()
                .any(|c| c.number.eq_ignore_ascii_case(&other.number))
            {
                own.push(other);
            }
        }
        own
    }

    /// Nobody uses it and it takes calls.
    pub fn is_free(&self) -> bool {
        self.presence == Presence::Available && self.reach == Reach::Reachable && !self.is_in_dnd()
    }

    /// It is not in a call and refuses calls.
    pub fn is_in_dnd(&self) -> bool {
        let is_told = self.reach == Reach::DoNotDisturb;
        let is_own = self.own.as_ref().is_some_and(|own| own.is_in_dnd);
        !self.presence.is_in_use() && (is_told || is_own)
    }

    /// What the person says about themselves, if anything.
    pub fn status_now(&self) -> Option<&UserStatus> {
        let own = self.own.as_ref().and_then(|own| own.status.as_ref());
        own.or(self.status.as_ref())
    }

    /// Elapsed seconds in a tracked BLF state, or `None` for one that is not shown.
    pub fn blf_timer_secs(&self, timers: super::BlfTimerStates) -> Option<u64> {
        let is_shown = self.reach != Reach::Unreachable && !self.is_in_dnd();
        if !is_shown || !timers.tracks(self.presence) {
            return None;
        }
        self.presence_since.map(|since| since.elapsed().as_secs())
    }
}
