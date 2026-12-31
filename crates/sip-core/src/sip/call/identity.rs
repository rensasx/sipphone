//! Who is calling: the PBX-asserted identity (RFC 3325 `P-Asserted-Identity`, Asterisk's
//! `Remote-Party-ID`) is preferred over the `From` header, which the caller writes itself.
//! Both are only as trustworthy as the network they came through; this is for display.

use crate::contract::{MAX_NAME_CHARS, one_line};

/// A caller as shown to the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Identity {
    pub number: String,
    pub name: Option<String>,
}

/// Reads the first usable identity out of a header value such as
/// `"Alice" <sip:1001@pbx;user=phone>, <tel:+37060000000>`.
pub(super) fn parse(value: &str) -> Option<Identity> {
    let mut rest = value;
    while let Some(open) = rest.find('<') {
        let close = open + rest[open..].find('>')?;
        let uri = &rest[open + 1..close];
        if let Some(number) = number_of(uri) {
            return Some(Identity {
                number,
                name: display_name(&rest[..open]),
            });
        }
        rest = &rest[close + 1..];
    }
    None
}

/// The number a forwarded call was first meant for: the most recent `Diversion` header (RFC 5806)
/// is the topmost one, and its URI is the number that forwarded the call.
pub(super) fn diverted_from(value: &str) -> Option<String> {
    parse(value).map(|identity| identity.number)
}

/// The user part of a `sip:`/`sips:` URI, or the number of a `tel:` URI.
fn number_of(uri: &str) -> Option<String> {
    let (scheme, body) = uri.split_once(':')?;
    let user = match scheme.to_ascii_lowercase().as_str() {
        "sip" | "sips" => body.split_once('@')?.0,
        "tel" => body,
        _ => return None,
    };
    let user = user.split([';', '?']).next()?.trim();
    shown(user)
}

/// The text before `<`: a quoted string or a bare name.
fn display_name(before: &str) -> Option<String> {
    let text = before.trim().trim_start_matches(',').trim();
    let name = match text.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"')?.0,
        None => text,
    };
    shown(name)
}

/// A name or number as it is shown, kept in the history and dialed again; `None` when nothing is left.
pub(super) fn shown(said: &str) -> Option<String> {
    Some(one_line(said, MAX_NAME_CHARS)).filter(|text| !text.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sip::tests::robustness::fuzz_text;

    fn who(value: &str) -> Option<(String, Option<String>)> {
        parse(value).map(|i| (i.number, i.name))
    }

    #[test]
    fn a_sip_identity_gives_user_and_display_name() {
        assert_eq!(
            who("\"Alice Smith\" <sip:1001@pbx.example.com;user=phone>"),
            Some(("1001".into(), Some("Alice Smith".into())))
        );
    }

    #[test]
    fn a_bare_display_name_and_no_name_both_work() {
        assert_eq!(
            who("Bob <sip:300@pbx>"),
            Some(("300".into(), Some("Bob".into())))
        );
        assert_eq!(who("<sip:300@pbx>"), Some(("300".into(), None)));
    }

    #[test]
    fn the_first_usable_uri_of_several_wins() {
        assert_eq!(
            who("<sip:@pbx>, \"Carol\" <tel:+37060000000;phone-context=x>"),
            Some(("+37060000000".into(), Some("Carol".into())))
        );
    }

    #[test]
    fn unusable_values_give_nothing() {
        assert_eq!(who(""), None);
        assert_eq!(who("sip:no-brackets@pbx"), None);
        assert_eq!(who("<http://example.com>"), None);
        assert_eq!(who("<sip:pbx.example.com>"), None, "no user part");
    }

    #[test]
    fn a_name_that_misleads_or_never_ends_is_cleaned() {
        let long = "x".repeat(5000);
        let (number, name) = who(&format!("\"Boss\u{202e}\u{7}\" <sip:1001{long}@pbx>")).unwrap();
        assert_eq!(name.as_deref(), Some("Boss"));
        assert_eq!(number.chars().count(), MAX_NAME_CHARS);
        assert_eq!(
            who("\"\u{200e}\" <sip:300@pbx>"),
            Some(("300".into(), None))
        );
    }

    #[test]
    fn mutated_headers_are_survived() {
        let seed = "\"Alice\" <sip:1001@pbx;user=phone>, <tel:+37060000000;ext=1?x=y>";
        fuzz_text(&[seed], |value| {
            if let Some(who) = parse(value) {
                assert!(!who.number.contains(char::is_control));
                assert!(who.number.chars().count() <= MAX_NAME_CHARS);
            }
        });
    }

    #[test]
    fn a_diversion_gives_the_number_that_forwarded_the_call() {
        assert_eq!(
            diverted_from("<sip:100@pbx.example.com>;reason=unconditional;counter=1"),
            Some("100".into())
        );
        assert_eq!(diverted_from("garbage"), None);
    }
}
