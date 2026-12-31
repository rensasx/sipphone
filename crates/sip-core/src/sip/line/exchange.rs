//! A request of a line outside of a call, up to its final answer.

use rsipstack::dialog::authenticate::{AuthRetry, Credential, handle_client_authenticate};
use rsipstack::sip::{Auth, Header, Response, SipMessage, StatusCode, StatusCodeKind, Uri};
use rsipstack::transaction::transaction::Transaction;
use rsipstack::transport::SipAddr;

use super::params::LineParams;

/// The address of record of the line.
pub(in crate::sip) fn own_uri(params: &LineParams) -> Uri {
    let mut uri = params.server.clone();
    uri.auth = Some(Auth {
        user: params.username.clone(),
        password: None,
    });
    uri
}

/// Sends the request to `destination` and waits for the final answer, whatever it is. It logs in when it
/// is asked to, which takes the next number of `seq`.
pub(in crate::sip) async fn final_answer(
    mut tx: Transaction,
    params: &LineParams,
    seq: &mut u32,
    destination: SipAddr,
) -> Result<Response, String> {
    let credential = Credential {
        username: params.username.clone(),
        password: params.password.to_string(),
        realm: None,
        auth_username: params.auth_username.clone(),
    };
    let mut auth = AuthRetry::new();
    tx.destination = Some(destination.clone());
    tx.send().await.map_err(|err| err.to_string())?;
    while let Some(message) = tx.receive().await {
        let SipMessage::Response(resp) = message else {
            continue;
        };
        if resp.status_code.kind() == StatusCodeKind::Provisional {
            continue;
        }
        let is_challenge = matches!(
            resp.status_code,
            StatusCode::Unauthorized | StatusCode::ProxyAuthenticationRequired
        );
        if !is_challenge || !auth.should_answer(&resp) {
            return Ok(resp);
        }
        *seq += 1;
        tx = handle_client_authenticate(*seq, &tx, resp, &credential)
            .await
            .map_err(|err| err.to_string())?;
        tx.destination = Some(destination.clone());
        tx.send().await.map_err(|err| err.to_string())?;
    }
    Err("no answer from the PBX".into())
}

/// The number that a header begins with.
pub(in crate::sip) fn number_in(
    resp: &Response,
    pick: impl Fn(&Header) -> Option<&str>,
) -> Option<u32> {
    let value = resp.headers.iter().find_map(pick)?;
    let digits = value.split(|c: char| !c.is_ascii_digit()).next()?;
    digits.parse().ok()
}

/// The time that a 2xx grants, in seconds.
pub(in crate::sip) fn granted(resp: &Response) -> Option<u32> {
    number_in(resp, |h| match h {
        Header::Expires(value) => Some(value.value()),
        _ => None,
    })
}

/// How long a refusal wants to be left alone, in seconds.
pub(in crate::sip) fn retry_after(resp: &Response) -> Option<u32> {
    number_in(resp, |h| match h {
        Header::RetryAfter(value) => Some(value.value()),
        _ => None,
    })
}

/// The shortest time that a 423 accepts, in seconds.
pub(in crate::sip) fn min_expires(resp: &Response) -> Option<u32> {
    number_in(resp, |h| match h {
        Header::MinExpires(value) => Some(value.value()),
        _ => None,
    })
}
