//! The features of one line, as a subscription asks for them.

use std::sync::atomic::{AtomicBool, Ordering};

use super::Wishes;
use super::document::{DOCUMENT, DOCUMENTS, dnd_in, set_dnd};
use crate::contract::{EventSender, tell};
use crate::sip::subscription::{
    EventPackage, Next, NotifyBody, RequestBody, Signal, SoFar, Trouble, Unsupported,
};
use crate::{LineId, NoPbxDnd, SipEvent};

pub(super) struct Features {
    line_id: LineId,
    target: String,
    events: EventSender,
    wishes: Wishes,
    /// The next NOTIFY says what became of our wish.
    is_answer_due: AtomicBool,
}

/// Asking again would not change this answer.
fn is_final(status: u16) -> bool {
    matches!(status, 403 | 404 | 405 | 489 | 501 | 603 | 604)
}

impl Features {
    pub fn new(line_id: LineId, target: String, events: EventSender, wishes: Wishes) -> Self {
        Self {
            line_id,
            target,
            events,
            wishes,
            is_answer_due: AtomicBool::new(false),
        }
    }

    fn body_for(&self, on: bool) -> RequestBody {
        let (user, _) = self.target.split_once('@').unwrap_or((&self.target, ""));
        RequestBody {
            content_type: DOCUMENT,
            text: set_dnd(user, on),
        }
    }

    fn report(&self, state: Result<bool, NoPbxDnd>) {
        let line_id = self.line_id;
        tell(&self.events, SipEvent::PbxDnd { line_id, state });
    }
}

impl EventPackage for Features {
    fn target(&self) -> &str {
        &self.target
    }

    fn event(&self) -> &'static str {
        "as-feature-event"
    }

    fn accepts(&self) -> &'static [&'static str] {
        &[DOCUMENT, DOCUMENTS]
    }

    /// Without a wish there is no body, which asks for the state of every feature.
    fn request_body(&self) -> Option<RequestBody> {
        let wish = self.wishes.get().get(&self.line_id).copied();
        wish.map(|on| self.body_for(on))
    }

    fn taken(&self, body: &RequestBody) {
        self.is_answer_due.store(true, Ordering::Relaxed);
        let mut wishes = self.wishes.get();
        // The user may have changed their mind meanwhile.
        if let Some(on) = wishes.get(&self.line_id).copied()
            && self.body_for(on) == *body
        {
            wishes.remove(&self.line_id);
        }
    }

    fn heard(&self, notify: &NotifyBody) -> Result<Vec<Signal>, Unsupported> {
        let given = notify.content_type.as_deref().unwrap_or(DOCUMENT);
        let accepted = if given.to_ascii_lowercase().starts_with(DOCUMENTS) {
            DOCUMENTS
        } else {
            DOCUMENT
        };
        let body = notify.of_type(accepted)?;
        let was_due = self.is_answer_due.swap(false, Ordering::Relaxed);
        match body {
            Some(body) => {
                let wish = self.wishes.get().get(&self.line_id).copied();
                // What held before the PBX has read our wish is no answer to it.
                let on = dnd_in(given, body).filter(|on| wish.is_none_or(|wish| wish == *on));
                if let Some(on) = on {
                    tracing::info!(line_id = %self.line_id, on, "do not disturb at the PBX");
                    self.report(Ok(on));
                }
            }
            // An empty answer: the feature is not given to this user.
            None if was_due => {
                self.report(Err(NoPbxDnd::NotOffered("no DND for this line".into())))
            }
            None => {}
        }
        Ok(vec![Signal::Known])
    }

    fn after(&self, trouble: &Trouble, _so_far: SoFar) -> Next {
        let Trouble::Refused(failure) = trouble else {
            return trouble.usual();
        };
        // Without an answer the wish stays, for when the PBX is back.
        let Some(status) = failure.status else {
            return trouble.usual();
        };
        let had_wish = self.wishes.get().remove(&self.line_id).is_some();
        if is_final(status) {
            self.report(Err(NoPbxDnd::NotOffered(trouble.reason())));
            return Next::Never;
        }
        if had_wish {
            self.report(Err(NoPbxDnd::Refused(trouble.reason())));
        }
        trouble.usual()
    }
}
