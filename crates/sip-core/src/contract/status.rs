//! What a person says about themselves, for those who watch their number.

use serde::{Deserialize, Serialize};

use super::text::one_line;

/// Longer texts are cut: a lamp has no room for them, and a PBX is not to be trusted with the length.
pub const MAX_STATUS_CHARS: usize = 60;

/// The activities of RFC 4480 section 3.2 that a user of a phone would choose.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum UserActivity {
    /// None that keeps them from a call.
    #[default]
    Available,
    Busy,
    Meeting,
    Away,
    Meal,
    Travel,
    Vacation,
    /// Only the text tells.
    Other,
}

impl UserActivity {
    pub const ALL: [Self; 8] = [
        Self::Available,
        Self::Busy,
        Self::Meeting,
        Self::Away,
        Self::Meal,
        Self::Travel,
        Self::Vacation,
        Self::Other,
    ];

    /// The name of its element; `None`: there is no word for it.
    pub(crate) fn element(self) -> Option<&'static str> {
        match self {
            Self::Available => None,
            Self::Busy => Some("busy"),
            Self::Meeting => Some("meeting"),
            Self::Away => Some("away"),
            Self::Meal => Some("meal"),
            Self::Travel => Some("travel"),
            Self::Vacation => Some("vacation"),
            Self::Other => Some("other"),
        }
    }

    /// The nearest one that we have to an element of the RFC.
    pub(crate) fn of_element(name: &str) -> Option<Self> {
        Some(match name {
            "busy" | "performance" | "presentation" | "steering" | "worship" => Self::Busy,
            "meeting" | "appointment" => Self::Meeting,
            "away" | "sleeping" | "shopping" => Self::Away,
            "meal" | "breakfast" | "lunch" | "dinner" => Self::Meal,
            "travel" | "in-transit" => Self::Travel,
            "vacation" | "holiday" | "permanent-absence" => Self::Vacation,
            "other" | "playing" | "spectator" | "tv" | "looking-for-work" => Self::Other,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserStatus {
    pub activity: UserActivity,
    /// In the words of the person; may be empty.
    pub text: String,
}

/// The words of a status, as they are shown and sent.
pub(crate) fn tidy(text: &str) -> String {
    one_line(text, MAX_STATUS_CHARS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_we_send_is_read_as_the_same_activity() {
        for activity in UserActivity::ALL {
            let read = activity.element().and_then(UserActivity::of_element);
            let expected = Some(activity).filter(|a| *a != UserActivity::Available);
            assert_eq!(read, expected);
        }
        assert_eq!(
            UserActivity::of_element("on-the-phone"),
            None,
            "the lamp tells"
        );
    }

    #[test]
    fn a_text_is_one_short_line() {
        assert_eq!(tidy(&"ą".repeat(200)).chars().count(), MAX_STATUS_CHARS);
    }
}
