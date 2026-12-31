//! The statuses that a user makes for themselves, and the one that holds now.

use serde::{Deserialize, Serialize};
use sip_core::{MAX_STATUS_CHARS, UserActivity, UserStatus};

/// The lengths to choose from for Do Not Disturb and for a status, in minutes; 0: until it is ended.
pub const DURATION_CHOICES: [u32; 8] = [0, 15, 30, 60, 120, 240, 480, 1440];

/// When something that begins at `now` is over.
pub(crate) fn end_after(minutes: u32, now: u64) -> Option<u64> {
    (minutes > 0).then(|| now.saturating_add(u64::from(minutes) * 60))
}

/// A status to choose with one click.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedStatus {
    pub activity: UserActivity,
    /// In the words of the user. Empty: the activity says it all.
    pub text: String,
    /// Do Not Disturb of the whole phone goes with it.
    pub dnd: bool,
    /// How long it holds; 0: until another one is chosen.
    pub minutes: u32,
}

impl SavedStatus {
    /// What there is before the user has made any.
    pub(crate) fn first_ones() -> Vec<Self> {
        let status = |activity, dnd, minutes| Self {
            activity,
            text: String::new(),
            dnd,
            minutes,
        };
        vec![
            status(UserActivity::Busy, false, 0),
            status(UserActivity::Meeting, true, 60),
            status(UserActivity::Meal, false, 30),
            status(UserActivity::Away, false, 0),
            status(UserActivity::Vacation, true, 0),
        ]
    }

    /// One line of text, as long as it may be.
    pub(crate) fn tidy(mut self) -> Self {
        let words = self.text.split_whitespace().collect::<Vec<_>>().join(" ");
        self.text = words.chars().take(MAX_STATUS_CHARS).collect();
        self
    }
}

/// The status that everybody sees now.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CurrentStatus {
    pub activity: UserActivity,
    pub text: String,
    /// When it is over, in seconds since the Unix epoch.
    pub until: Option<u64>,
    /// It has switched Do Not Disturb on, and ends it.
    pub has_dnd: bool,
}

impl CurrentStatus {
    pub(crate) fn told(&self) -> UserStatus {
        UserStatus {
            activity: self.activity,
            text: self.text.clone(),
        }
    }

    pub fn is_saved_as(&self, saved: &SavedStatus) -> bool {
        self.activity == saved.activity && self.text == saved.text
    }
}
