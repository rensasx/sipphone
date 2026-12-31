//! What a request may ask of us before anybody looks at what it says: the extensions it requires and
//! the kind of its body (RFC 3261 sections 8.2.2.3 and 8.2.3).

use rsipstack::sip::{Header, Method, Request, StatusCode};

use super::capabilities::understood;
use super::{
    DTMF_CONTENT_TYPE, DTMF_RELAY_CONTENT_TYPE, Reply, SDP_CONTENT_TYPE, body_type, is_encoded,
};

const DTMF_TYPES: [&str; 2] = [DTMF_RELAY_CONTENT_TYPE, DTMF_CONTENT_TYPE];

/// The refusal a request has earned by asking for what we do not know.
pub(in crate::sip) fn refusal(request: &Request, timers: bool) -> Option<Reply> {
    if matches!(request.method, Method::Ack | Method::Cancel) {
        return None;
    }
    unknown_extension(request, timers).or_else(|| unknown_body(request))
}

fn unknown_extension(request: &Request, timers: bool) -> Option<Reply> {
    let known = understood(timers);
    let unknown: Vec<&str> = request
        .headers
        .iter()
        .filter_map(|header| match header {
            Header::Require(tags) => Some(tags.value()),
            _ => None,
        })
        .flat_map(|tags| tags.split(','))
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .filter(|tag| !known.iter().any(|known| known.eq_ignore_ascii_case(tag)))
        .collect();
    (!unknown.is_empty()).then(|| {
        let named = Header::Unsupported(unknown.join(", ").into());
        (StatusCode::BadExtension, vec![named])
    })
}

/// Only the bodies that carry an offer or a digit matter; one of a BYE or a REFER never does.
fn unknown_body(request: &Request) -> Option<Reply> {
    let accepted: &[&str] = match request.method {
        Method::Invite | Method::Update => &[SDP_CONTENT_TYPE],
        Method::Info => &DTMF_TYPES,
        _ => return None,
    };
    if request.body.is_empty() || is_optional(request) {
        return None;
    }
    if is_encoded(request) {
        let plain = Header::AcceptEncoding("identity".into());
        return Some((StatusCode::UnsupportedMediaType, vec![plain]));
    }
    // A body without a type is taken for what belongs there.
    let kind = body_type(request)?;
    (!accepted.contains(&kind.as_str())).then(|| {
        let accept = Header::Accept(accepted.join(", ").into());
        (StatusCode::UnsupportedMediaType, vec![accept])
    })
}

/// Whether the sender does not mind that we ignore the body (RFC 3261 section 20.11).
fn is_optional(request: &Request) -> bool {
    request.headers.iter().any(|header| match header {
        Header::ContentDisposition(value) => value.value().split(';').skip(1).any(|parameter| {
            parameter.split_once('=').is_some_and(|(name, value)| {
                name.trim().eq_ignore_ascii_case("handling")
                    && value.trim().eq_ignore_ascii_case("optional")
            })
        }),
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use rsipstack::sip::SipMessage;

    use super::super::sdp_of;
    use super::*;

    fn request(method: &str, headers: &str, body: &str) -> Request {
        let text = format!(
            "{method} sip:alice@10.0.0.1 SIP/2.0\r\nVia: SIP/2.0/UDP 10.0.0.2;branch=z9hG4bKx\r\nFrom: <sip:b@pbx.test>;tag=b\r\nTo: <sip:a@pbx.test>\r\nCall-ID: c\r\nCSeq: 2 {method}\r\n{headers}Content-Length: {}\r\n\r\n{body}",
            body.len()
        );
        match SipMessage::try_from(text.as_bytes()).unwrap() {
            SipMessage::Request(request) => request,
            SipMessage::Response(_) => panic!("a request"),
        }
    }

    /// The status and the headers of the refusal, as text.
    fn refused(method: &str, headers: &str, body: &str) -> Option<(u16, String)> {
        let (status, headers) = refusal(&request(method, headers, body), true)?;
        let headers: Vec<_> = headers.iter().map(ToString::to_string).collect();
        Some((status.code(), headers.join("|")))
    }

    #[test]
    fn what_is_required_and_unknown_is_named() {
        let extra = "Require: 100rel, precondition\r\nRequire: Timer,sec-agree\r\n";
        for method in ["INVITE", "BYE", "OPTIONS", "UPDATE", "NOTIFY"] {
            let named = (420, String::from("Unsupported: precondition, sec-agree"));
            assert_eq!(refused(method, extra, ""), Some(named), "{method}");
        }
        assert_eq!(refused("ACK", extra, ""), None, "nothing answers an ACK");
        assert_eq!(refused("CANCEL", extra, ""), None);
        let known = "Require: 100rel, timer\r\nRequire: eventlist\r\n";
        assert_eq!(refused("INVITE", known, ""), None);
        let timer = request("INVITE", "Require: timer\r\n", "");
        assert!(refusal(&timer, false).is_some(), "our timers are off");
    }

    #[test]
    fn a_body_we_cannot_read_is_refused_only_where_it_matters() {
        let text = "Content-Type: text/plain\r\n";
        let sdp = Some((415, String::from("Accept: application/sdp")));
        assert_eq!(refused("INVITE", text, "hello"), sdp);
        assert_eq!(refused("UPDATE", text, "hello"), sdp);
        let digits = String::from("Accept: application/dtmf-relay, application/dtmf");
        assert_eq!(refused("INFO", text, "hello"), Some((415, digits)));
        assert_eq!(refused("BYE", text, "hello"), None, "a BYE always counts");
        assert_eq!(refused("INVITE", text, ""), None, "there is no body");

        let relay = "Content-Type: application/dtmf-relay\r\n";
        assert_eq!(refused("INFO", relay, "Signal=5"), None);
        let sdp = "Content-Type: Application/SDP ;charset=utf-8\r\n";
        assert_eq!(refused("INVITE", sdp, "v=0"), None);
        let packed = format!("{sdp}Content-Encoding: gzip\r\n");
        let plain = Some((415, String::from("Accept-Encoding: identity")));
        assert_eq!(refused("INVITE", &packed, "v=0"), plain);
    }

    #[test]
    fn an_optional_body_is_left_alone() {
        let optional =
            "Content-Type: text/plain\r\nContent-Disposition: render;handling=optional\r\n";
        let request = request("INVITE", optional, "hello");
        assert_eq!(refusal(&request, true).map(|(status, _)| status), None);
        assert!(sdp_of(&request).is_empty(), "and it is no offer");
    }
}
