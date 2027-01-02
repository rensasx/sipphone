//! The words of the questions before calls are deleted from the history.

/// `{days}` stands for a number of days.
pub struct DeleteStrings {
    pub yes: &'static str,
    pub no: &'static str,
    pub all: &'static str,
    pub older: &'static str,
    pub keep_shorter: &'static str,
    pub is_final: &'static str,
    /// Why an imported backup deletes: `{new}` and `{now}` stand for the periods, by their names.
    pub by_import: &'static str,
}
