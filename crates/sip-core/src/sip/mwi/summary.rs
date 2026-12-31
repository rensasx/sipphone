//! Parser for RFC 3842 `application/simple-message-summary` (MWI) NOTIFY bodies.

/// Voicemail waiting state and message counts parsed from an MWI NOTIFY body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct MwiSummary {
    pub waiting: bool,
    pub new_messages: u32,
    pub old_messages: u32,
}

/// Parses an RFC 3842 `application/simple-message-summary` body.
/// Returns `None` if no `Messages-Waiting:` header line is present.
pub(crate) fn parse_mwi_summary(body: &str) -> Option<MwiSummary> {
    let mut waiting: Option<bool> = None;
    let mut new_messages = 0u32;
    let mut old_messages = 0u32;

    for line in body.lines() {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        let name = name.trim();
        let value = value.trim();
        if name.eq_ignore_ascii_case("Messages-Waiting") {
            waiting = Some(value.eq_ignore_ascii_case("yes"));
        } else if name.eq_ignore_ascii_case("Voice-Message") {
            // Format: "new/old" optionally followed by "(urgent_new/urgent_old)".
            let counts = value.split_whitespace().next().unwrap_or("");
            if let Some((new_s, old_s)) = counts.split_once('/') {
                new_messages = new_s.trim().parse().unwrap_or(0);
                old_messages = old_s.trim().parse().unwrap_or(0);
            }
        }
    }

    waiting.map(|waiting| MwiSummary {
        waiting,
        new_messages,
        old_messages,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_waiting_summary_with_urgent_counts() {
        let body = "Messages-Waiting: yes\r\n\
                Message-Account: sip:1001@pbx.example.com\r\n\
                Voice-Message: 3/7 (1/0)\r\n";
        assert_eq!(
            parse_mwi_summary(body),
            Some(MwiSummary {
                waiting: true,
                new_messages: 3,
                old_messages: 7,
            })
        );
    }

    #[test]
    fn parses_empty_mailbox() {
        let body = "Messages-Waiting: no\nVoice-Message: 0/2\n";
        assert_eq!(
            parse_mwi_summary(body),
            Some(MwiSummary {
                waiting: false,
                new_messages: 0,
                old_messages: 2,
            })
        );
    }

    #[test]
    fn ignores_body_without_messages_waiting() {
        assert_eq!(parse_mwi_summary("Voice-Message: 1/0\n"), None);
        assert_eq!(parse_mwi_summary(""), None);
    }
}
