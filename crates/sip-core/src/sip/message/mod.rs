//! Reads one SIP message and says what it is, without knowing calls, lines or subscriptions.

pub(in crate::sip) mod capabilities;
pub(in crate::sip) mod multipart;
mod screening;
pub(in crate::sip) mod subscription_state;

use rsipstack::sip::prelude::HeadersExt;
use rsipstack::sip::{Header, Request, StatusCode};

use crate::contract::{MAX_NAME_CHARS, one_line};
pub(in crate::sip) use screening::refusal;
use subscription_state::SubscriptionState;

pub(in crate::sip) const SDP_CONTENT_TYPE: &str = "application/sdp";
/// SIP INFO body type for DTMF (de-facto standard, used by Cisco/Asterisk).
pub(in crate::sip) const DTMF_RELAY_CONTENT_TYPE: &str = "application/dtmf-relay";
/// The older type with the bare digit in it, which we only accept.
pub(in crate::sip) const DTMF_CONTENT_TYPE: &str = "application/dtmf";

/// The answer to a request: its status and the headers that go with it.
pub(in crate::sip) type Reply = (StatusCode, Vec<Header>);

/// A status as it is shown: the words beside an unknown number are those of the server.
pub(in crate::sip) fn phrase(status: &StatusCode) -> String {
    one_line(&status.to_string(), MAX_NAME_CHARS)
}

/// Whether the request belongs to a dialog: somebody was given a tag of ours.
pub(in crate::sip) fn names_dialog(request: &Request) -> bool {
    request
        .to_header()
        .is_ok_and(|to| to.tag().is_ok_and(|tag| tag.is_some()))
}

/// The SDP of a request; empty without one, also when there is a body we may ignore.
pub(in crate::sip) fn sdp_of(request: &Request) -> &[u8] {
    let is_sdp = body_type(request).is_none_or(|kind| kind == SDP_CONTENT_TYPE);
    if is_sdp && !is_encoded(request) {
        &request.body
    } else {
        &[]
    }
}

/// RFC 6665 §4.1.3: `Subscription-State` is mandatory in a NOTIFY.
pub(in crate::sip) fn subscription_state(request: &Request) -> Option<SubscriptionState> {
    request.headers.iter().find_map(|header| {
        let line = header.to_string();
        let (name, value) = line.split_once(':')?;
        name.trim()
            .eq_ignore_ascii_case("subscription-state")
            .then(|| SubscriptionState::parse(value))
            .flatten()
    })
}

/// The value as it was sent: a boundary in it is case-sensitive.
pub(in crate::sip) fn content_type(request: &Request) -> Option<String> {
    request.headers.iter().find_map(|header| match header {
        Header::ContentType(v) => Some(v.value().trim().to_owned()),
        _ => None,
    })
}

/// The tags that name the dialog of a request, ours (`To`) first.
pub(in crate::sip) fn dialog_tags(request: &Request) -> (Option<String>, Option<String>) {
    let to = request.to_header().ok().and_then(|h| h.tag().ok()?);
    let from = request.from_header().ok().and_then(|h| h.tag().ok()?);
    (to.map(|t| t.to_string()), from.map(|t| t.to_string()))
}

/// The media type of the body, in lower case and without its parameters.
fn body_type(request: &Request) -> Option<String> {
    request.headers.iter().find_map(|header| match header {
        Header::ContentType(value) => {
            let kind = value.value().split(';').next().unwrap_or_default();
            Some(kind.trim().to_ascii_lowercase())
        }
        _ => None,
    })
}

fn is_encoded(request: &Request) -> bool {
    request.headers.iter().any(|header| match header {
        Header::ContentEncoding(value) => !value.value().trim().eq_ignore_ascii_case("identity"),
        _ => false,
    })
}

#[cfg(test)]
mod tests;
