//! Which datagrams from strangers the UDP socket lets in: only those of a dialog or a transaction
//! that is already ours. A PBX may answer or send a NOTIFY from another address than the one the
//! line registered at, but it names our Call-ID.

use std::collections::HashSet;

/// How many Call-IDs one generation holds; two are kept, so a dialog is forgotten only after at
/// least this many others.
const GENERATION: usize = 4096;
/// A longer Call-ID is not remembered.
const MAX_CALL_ID: usize = 256;

/// The Call-IDs of the messages we have sent or let in lately.
#[derive(Default)]
pub(super) struct KnownDialogs {
    recent: HashSet<Vec<u8>>,
    older: HashSet<Vec<u8>>,
}

impl KnownDialogs {
    /// Remembers the dialog of a message we send, or of one from a server of a line.
    pub fn note(&mut self, message: &[u8]) {
        let Some(id) = call_id(message).filter(|id| id.len() <= MAX_CALL_ID) else {
            return;
        };
        if self.recent.contains(id) {
            return;
        }
        if self.recent.len() >= GENERATION {
            self.older = std::mem::take(&mut self.recent);
        }
        self.recent.insert(id.to_vec());
    }

    /// Whether the message belongs to a dialog of ours; if so, it stays remembered.
    pub fn admits(&mut self, message: &[u8]) -> bool {
        let known =
            call_id(message).is_some_and(|id| self.recent.contains(id) || self.older.contains(id));
        if known {
            self.note(message);
        }
        known
    }
}

/// The value of the `Call-ID` header (`i` in its short form).
fn call_id(message: &[u8]) -> Option<&[u8]> {
    message
        .split(|byte| *byte == b'\n')
        .map(<[u8]>::trim_ascii)
        .skip(1)
        .take_while(|line| !line.is_empty())
        .find_map(|line| {
            let colon = line.iter().position(|byte| *byte == b':')?;
            let (name, value) = line.split_at_checked(colon)?;
            let name = name.trim_ascii();
            let is_it = name.eq_ignore_ascii_case(b"call-id") || name.eq_ignore_ascii_case(b"i");
            is_it.then(|| value.get(1..).unwrap_or_default().trim_ascii())
        })
        .filter(|id| !id.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(id: &str) -> Vec<u8> {
        format!(
        "NOTIFY sip:a SIP/2.0\r\nFrom: <sip:b>\r\n{id}\r\nContent-Length: 0\r\n\r\nCall-ID: body"
    )
    .into_bytes()
    }

    #[test]
    fn only_messages_of_known_dialogs_are_let_in() {
        let mut known = KnownDialogs::default();
        known.note(&message("Call-ID: one"));
        assert!(known.admits(&message("call-id :  one ")));
        assert!(known.admits(&message("i: one")));
        assert!(!known.admits(&message("Call-ID: two")));
        // A Call-ID in the body is not the one of the message.
        known.note(&message("Call-ID: body"));
        assert!(!known.admits(&message("Subject: x")));
    }

    #[test]
    fn what_is_no_message_with_a_call_id_is_never_known() {
        let mut known = KnownDialogs::default();
        for junk in [&b""[..], b"\r\n\r\n", b"\xff\xfe", b"X\r\nCall-ID:\r\n\r\n"] {
            known.note(junk);
            assert!(!known.admits(junk), "{junk:?}");
        }
        let long = message(&format!("Call-ID: {}", "x".repeat(MAX_CALL_ID + 1)));
        known.note(&long);
        assert!(!known.admits(&long));
    }

    #[test]
    fn a_dialog_in_use_is_kept_while_the_memory_stays_bounded() {
        let mut known = KnownDialogs::default();
        known.note(&message("Call-ID: call"));
        known.note(&message("Call-ID: quiet"));
        for n in 0..GENERATION * 3 {
            known.note(&message(&format!("Call-ID: {n}")));
            if n % 1000 == 0 {
                assert!(known.admits(&message("Call-ID: call")), "after {n}");
            }
        }
        assert!(!known.admits(&message("Call-ID: quiet")));
        assert!(known.recent.len() + known.older.len() <= GENERATION * 2);
    }
}
