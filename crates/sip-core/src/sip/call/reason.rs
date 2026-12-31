//! Why the far end gave a call up (`Reason`, RFC 3326).

use rsipstack::sip::Request;

/// What the `cause` of the protocol `SIP` says when another phone took the call: it got a `200`.
const TAKEN: &str = "200";

/// Splits at `separator`, but not inside a quoted string.
fn split_unquoted(value: &str, separator: char) -> impl Iterator<Item = &str> {
    let (mut quoted, mut escaped) = (false, false);
    value.split(move |c| {
        let plain = !std::mem::take(&mut escaped);
        match c {
            '\\' if quoted && plain => escaped = true,
            '"' if plain => quoted = !quoted,
            _ => {}
        }
        c == separator && !quoted
    })
}

/// Whether one of the reasons in a `Reason` header is that the call was answered elsewhere. The text
/// is for people and says nothing certain.
fn is_taken(value: &str) -> bool {
    split_unquoted(value, ',').any(|reason| {
        let mut parts = split_unquoted(reason, ';').map(str::trim);
        parts
            .next()
            .is_some_and(|protocol| protocol.eq_ignore_ascii_case("SIP"))
            && parts.any(|param| {
                param.split_once('=').is_some_and(|(name, cause)| {
                    name.trim().eq_ignore_ascii_case("cause") && cause.trim() == TAKEN
                })
            })
    })
}

/// Whether this CANCEL stops the ringing because the call was answered on another phone.
pub(super) fn answered_elsewhere(cancel: &Request) -> bool {
    cancel
        .headers
        .iter()
        .filter(|header| header.name().eq_ignore_ascii_case("Reason"))
        .any(|header| is_taken(header.value()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sip::tests::robustness::fuzz_text;

    #[test]
    fn mutated_reasons_are_survived() {
        let seed = "Q.850;cause=16;text=\"one, \\\"two\\\"\", SIP;cause=200";
        fuzz_text(&[seed], |value| {
            std::hint::black_box(is_taken(value));
        });
    }

    #[test]
    fn a_sip_cause_of_200_means_that_another_phone_answered() {
        for value in [
            "SIP;cause=200;text=\"Call completed elsewhere\"",
            "SIP ;cause=200 ;text=\"Call completed elsewhere\"",
            "sip; Cause = 200",
            "Q.850;cause=26, SIP;cause=200",
            "Q.850;cause=16;text=\"one, two; \\\"three\\\"\",SIP;text=\"x\";cause=200",
        ] {
            assert!(is_taken(value), "{value}");
        }
    }

    #[test]
    fn any_other_reason_leaves_the_call_missed() {
        for value in [
            "",
            "SIP",
            "SIP;cause=487",
            "SIP;cause=2000",
            "Q.850;cause=200",
            "Q.850;cause=16;text=\"SIP;cause=200\"",
            "Q.850;cause=16;text=\"a, SIP;cause=200\"",
            "SIP;text=\"answered elsewhere\"",
            "\"SIP;cause=200",
        ] {
            assert!(!is_taken(value), "{value}");
        }
    }
}
