//! SIP line identity.

/// Identifies a SIP line in commands, events, stored lines and call history.
/// New lines get a UUID v7, so an id is never reused after its line is deleted.
pub type LineId = uuid::Uuid;
