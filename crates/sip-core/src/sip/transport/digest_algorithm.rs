//! The hash of a digest answer.
//!
//! WORKAROUND(rsipstack 0.8.13): it answers the first challenge only, and writes the names of the SHA
//! hashes without their hyphen; both are put right here, on the way in and out. Delete when it picks a
//! challenge that it can answer and names the hashes as RFC 7616 does; then also the calls in
//! `inspector.rs`.

use rsipstack::sip::headers::auth::{Qop, Scheme};
use rsipstack::sip::prelude::ToTypedHeader;
use rsipstack::sip::{Header, Request, Response};

const PARAMETER: &str = "algorithm=";
/// What the library writes, and the name that was in the challenge (RFC 7616 section 3.4).
const NAMES: [(&str, &str); 2] = [("SHA256", "SHA-256"), ("SHA512", "SHA-512")];

/// How well we can answer a challenge.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
enum Fit {
    /// Another scheme or an unknown hash.
    No,
    /// Only with a digest that covers the body too, which any server on the way that changes the
    /// body makes wrong.
    WithBody,
    Yes,
}

fn fit(scheme: &Scheme, qop: Option<&Qop>) -> Fit {
    match (scheme, qop) {
        (Scheme::Other(_), _) => Fit::No,
        (Scheme::Digest, Some(Qop::AuthInt)) => Fit::WithBody,
        (Scheme::Digest, _) => Fit::Yes,
    }
}

/// `None` for a header that is no challenge.
fn fit_of(header: &Header) -> Option<Fit> {
    let fit = match header {
        Header::WwwAuthenticate(challenge) => {
            let challenge = challenge.typed().ok();
            challenge.map(|asked| fit(&asked.scheme, asked.qop.as_ref()))
        }
        Header::ProxyAuthenticate(challenge) => {
            let challenge = challenge.typed().ok();
            challenge.map(|asked| fit(&asked.scheme, asked.qop.as_ref()))
        }
        _ => return None,
    };
    Some(fit.unwrap_or(Fit::No))
}

/// Leaves out the challenges we cannot answer, so that the topmost one we can is answered
/// (RFC 8760 section 2.4). Without any of those the response stays as it is.
pub(super) fn keep_answerable(mut response: Response) -> Response {
    let best = response.headers.iter().filter_map(fit_of).max();
    if let Some(best) = best.filter(|best| *best != Fit::No) {
        let stays = |header: &Header| fit_of(header).is_none_or(|fit| fit == best);
        response.headers.retain(stays);
    }
    response
}

/// Gives the hash in our answers the name it has in the challenge.
pub(super) fn name_correctly(mut request: Request) -> Request {
    let is_misnamed = |header: &Header| match header {
        Header::Authorization(value) => corrected(value.value()).is_some(),
        Header::ProxyAuthorization(value) => corrected(value.value()).is_some(),
        _ => false,
    };
    if request.headers.iter().any(is_misnamed) {
        let headers = std::mem::take(&mut request.headers);
        for header in headers.iter() {
            request.headers.push(match header {
                Header::Authorization(value) => corrected(value.value())
                    .map_or_else(|| header.clone(), |new| Header::Authorization(new.into())),
                Header::ProxyAuthorization(value) => corrected(value.value()).map_or_else(
                    || header.clone(),
                    |new| Header::ProxyAuthorization(new.into()),
                ),
                _ => header.clone(),
            });
        }
    }
    request
}

/// The value with the right name of the hash; `None` when there is nothing to correct.
fn corrected(value: &str) -> Option<String> {
    let start = parameter_start(value)?;
    let (wrong, right) = NAMES
        .into_iter()
        .find(|(wrong, _)| value[start..].starts_with(wrong))?;
    let rest = &value[start + wrong.len()..];
    Some(format!("{}{right}{rest}", &value[..start]))
}

/// Where the value of the parameter begins. What stands in quotes, such as the user name, is not it.
fn parameter_start(value: &str) -> Option<usize> {
    let (mut quoted, mut escaped) = (false, false);
    for (at, c) in value.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            _ if !quoted && value[at..].starts_with(PARAMETER) => {
                return Some(at + PARAMETER.len());
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests;
