//! A 180 that has to arrive (RFC 3262): it is repeated until the caller confirms it with a PRACK.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rsipstack::dialog::invite_dialog::InviteDialog;
use rsipstack::sip::prelude::HeadersExt;
use rsipstack::sip::{Header, Method, Request};
use tokio::sync::oneshot;
use tokio::time::Instant;

use super::helpers::{lock, sip_err};
use crate::error::{SipError, SipResult};
use crate::sip::message::capabilities::{RELIABLE_TAG, has_tag};

/// T1 (RFC 3261 section 17.1.1.1): the first repetition; every later one takes twice as long.
const T1: Duration = Duration::from_millis(500);
/// When the caller is given up: after 64 x T1 (RFC 3262 section 3).
const LIMIT: Duration = Duration::from_millis(500 * 64);
/// The first number has to be below 2**31 (RFC 3262 section 3).
const FIRST_NUMBER: u32 = i32::MAX as u32;

/// What a PRACK has to name in its `RAck`: the numbers of the 180 and of the INVITE.
type Numbers = (u32, u32);

/// The answers that wait for a PRACK, by dialog.
#[derive(Clone, Default)]
pub(in crate::sip) struct Unconfirmed(Arc<Mutex<HashMap<String, Waiting>>>);

struct Waiting {
    numbers: Numbers,
    confirmed: oneshot::Sender<()>,
}

/// The dialog of a request sent to us: its Call-ID and our tag.
fn dialog_of(request: &Request) -> Option<String> {
    let call_id = request.call_id_header().ok()?.value().to_owned();
    let tag = request.to_header().ok()?.tag().ok()??;
    Some(format!("{call_id};{tag}"))
}

/// Reads `RAck: 776656 1 INVITE` (RFC 3262 section 7.2).
fn acknowledged(prack: &Request) -> Option<Numbers> {
    let is_rack = |header: &&Header| header.name().eq_ignore_ascii_case("RAck");
    let value = prack.headers.iter().find(is_rack)?.value();
    let mut parts = value.split_whitespace();
    let numbers = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    (parts.next() == Some("INVITE")).then_some(numbers)
}

impl Unconfirmed {
    /// Takes a PRACK; false when nothing waits for it, which has to be a 481 (RFC 3262 section 3).
    pub fn confirm(&self, prack: &Request) -> bool {
        debug_assert_eq!(prack.method, Method::PRack);
        let mut waiting = lock(&self.0);
        let Some(dialog) = dialog_of(prack) else {
            return false;
        };
        let expected = waiting.get(&dialog).map(|waiting| waiting.numbers);
        if expected.is_none() || expected != acknowledged(prack) {
            return false;
        }
        if let Some(Waiting { confirmed, .. }) = waiting.remove(&dialog)
            && confirmed.send(()).is_err()
        {
            tracing::debug!("the call that rang is over");
        }
        true
    }
}

/// Whether the caller wants its provisional answers to be reliable.
pub(super) fn is_required(invite: &Request) -> bool {
    invite.headers.iter().any(
        |header| matches!(header, Header::Require(tags) if has_tag(tags.value(), RELIABLE_TAG)),
    )
}

/// A 180 on its way. A PRACK is still accepted after the final answer, until this is dropped.
pub(super) struct Reliable {
    unconfirmed: Unconfirmed,
    dialog: String,
    number: u32,
    confirmed: Option<oneshot::Receiver<()>>,
    pause: Duration,
    started: Instant,
    due: Instant,
}

impl Reliable {
    /// Sends the 180 for the first time.
    pub fn ring(dialog: &InviteDialog, invite: &Request, open: &Unconfirmed) -> SipResult<Self> {
        let number = getrandom::u32().map_err(sip_err)? % FIRST_NUMBER + 1;
        let cseq = invite.cseq_header().map_err(sip_err)?;
        let id = dialog.id();
        let key = format!("{};{}", id.call_id, id.local_tag);
        let (confirmed, waits) = oneshot::channel();
        let waiting = Waiting {
            numbers: (number, cseq.seq().map_err(sip_err)?),
            confirmed,
        };
        lock(&open.0).insert(key.clone(), waiting);
        let now = Instant::now();
        let reliable = Self {
            unconfirmed: open.clone(),
            dialog: key,
            number,
            confirmed: Some(waits),
            pause: T1,
            started: now,
            due: now + T1,
        };
        reliable.send(dialog)?;
        Ok(reliable)
    }

    fn send(&self, dialog: &InviteDialog) -> SipResult<()> {
        let headers = vec![
            Header::Require(RELIABLE_TAG.into()),
            Header::Other("RSeq".into(), self.number.to_string()),
        ];
        dialog.ringing(Some(headers), None).map_err(sip_err)
    }

    /// Repeats the 180 as long as nobody confirms it. Completes only when the caller has to be given
    /// up. May be dropped at any await and called again.
    pub async fn repeat(&mut self, dialog: &InviteDialog) -> SipError {
        loop {
            let Some(confirmed) = &mut self.confirmed else {
                return std::future::pending().await;
            };
            tokio::select! {
                _ = confirmed => {
                    self.confirmed = None;
                    continue;
                }
                () = tokio::time::sleep_until(self.due) => {}
            }
            if self.started.elapsed() >= LIMIT {
                return SipError::Sip("the caller does not confirm that the phone rings".into());
            }
            if let Err(err) = self.send(dialog) {
                tracing::warn!(%err, "cannot repeat 180 Ringing");
            }
            self.pause *= 2;
            self.due = (self.due + self.pause).min(self.started + LIMIT);
        }
    }
}

impl Drop for Reliable {
    fn drop(&mut self) {
        lock(&self.unconfirmed.0).remove(&self.dialog);
    }
}
