//! A call that is refused at once, before anything rings.

use std::time::SystemTime;

use rsipstack::sip::{Header, StatusCode};
use rsipstack::transaction::transaction::Transaction;

use super::CallHub;
use super::helpers::{caller_of, diverted_from, lock, refuse};
use crate::contract::tell;
use crate::sip::line::params::LineParams;
use crate::{DndAnswer, Refusal, SipEvent};

/// The answer to a call that does not ring here. Only this phone refuses it, unless the user has chosen
/// otherwise for Do Not Disturb: another one may still take it.
fn status_of(why: Refusal, answer: DndAnswer) -> StatusCode {
    match why {
        // The reason has to be more precise than the code (RFC 3261 section 21.4.18).
        Refusal::DoNotDisturb => StatusCode::Other(answer.code(), "Do Not Disturb".into()),
        Refusal::Busy => StatusCode::BusyHere,
    }
}

/// When to call again (RFC 3261 sections 21.4.18, 21.4.24 and 21.6.2), once the end is known.
fn retry_after(until: Option<u64>, now: SystemTime) -> Vec<Header> {
    let now = now.duration_since(SystemTime::UNIX_EPOCH);
    let left = until
        .zip(now.ok())
        .map(|(until, now)| until.saturating_sub(now.as_secs()));
    let left = left.filter(|left| *left > 0);
    left.map(|left| Header::RetryAfter(left.to_string().into()))
        .into_iter()
        .collect()
}

impl CallHub {
    /// Refuses a call and tells the shell that it was there.
    pub(super) async fn turn_away(&self, params: &LineParams, why: Refusal, tx: &mut Transaction) {
        let line_id = params.line_id;
        let headers = match why {
            Refusal::DoNotDisturb => {
                let until = lock(&self.roster).dnd_until(line_id);
                retry_after(until, SystemTime::now())
            }
            Refusal::Busy => Vec::new(),
        };
        refuse(tx, status_of(why, params.dnd_answer), headers).await;
        let (number, name) = caller_of(&tx.original);
        tell(
            &self.events,
            SipEvent::Refused {
                line_id,
                number,
                name,
                diverted_from: diverted_from(&tx.original),
                why,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn the_caller_is_told_when_to_try_again() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1000);
        let told = |until| {
            retry_after(until, now)
                .iter()
                .map(Header::to_string)
                .collect::<Vec<_>>()
        };
        assert_eq!(told(Some(1090)), ["Retry-After: 90"]);
        assert!(told(None).is_empty(), "until it is switched off");
        assert!(told(Some(1000)).is_empty(), "it is over at this moment");
    }
}
