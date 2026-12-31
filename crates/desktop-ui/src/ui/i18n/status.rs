//! The words of the statuses that a user tells everybody.

/// Labels of the chooser on the display, the list in Settings and the contacts.
pub struct StatusStrings {
    pub set: &'static str,
    pub tip: &'static str,
    pub none: &'static str,
    pub desc_none: &'static str,
    pub own_words: &'static str,
    pub change_list: &'static str,
    pub section: &'static str,
    pub new: &'static str,
    pub activity: &'static str,
    pub text: &'static str,
    pub with_dnd: &'static str,
    pub lasts: &'static str,
    /// `{time}`.
    pub until: &'static str,
    pub until_ended: &'static str,
    pub minutes: &'static str,
    pub hours: &'static str,
    pub available: &'static str,
    pub busy: &'static str,
    pub meeting: &'static str,
    pub away: &'static str,
    pub meal: &'static str,
    pub travel: &'static str,
    pub vacation: &'static str,
    pub other: &'static str,
    pub publish: &'static str,
    pub desc_publish: &'static str,
}
