//! What an extension is doing: the `dialog` package (RFC 4235).

use std::sync::{Mutex, PoisonError};

use super::dialog_info::DialogInfo;
use super::dialogs::Dialogs;
use super::pickup::PickupTargets;
use crate::contract::{EventSender, tell};
use crate::sip::subscription::{
    EventPackage, Next, NotifyBody, Signal, SoFar, Trouble, Unsupported,
};
use crate::{LineId, Presence, SipEvent};

const DIALOG_INFO: &str = "application/dialog-info+xml";

pub(super) struct Lamp {
    pub line_id: LineId,
    pub target: String,
    pub events: EventSender,
    pub pickups: PickupTargets,
    /// Of the subscription that runs now.
    pub dialogs: Mutex<Dialogs>,
}

impl Lamp {
    fn show(&self, presence: Presence, note: Option<String>) {
        let event = SipEvent::Blf {
            line_id: self.line_id,
            target: self.target.clone(),
            presence,
            note,
        };
        tell(&self.events, event);
    }
}

impl EventPackage for Lamp {
    fn target(&self) -> &str {
        &self.target
    }

    fn event(&self) -> &'static str {
        "dialog"
    }

    fn accepts(&self) -> &'static [&'static str] {
        &[DIALOG_INFO]
    }

    fn heard(&self, notify: &NotifyBody) -> Result<Vec<Signal>, Unsupported> {
        let mut dialogs = self.dialogs.lock().unwrap_or_else(PoisonError::into_inner);
        if notify.is_first {
            *dialogs = Dialogs::default();
        }
        let Some(body) = notify.of_type(DIALOG_INFO)? else {
            return Ok(Vec::new());
        };
        let Some(info) = DialogInfo::parse(body) else {
            self.pickups.remember(self.line_id, &self.target, None);
            let why = String::from("the PBX sent a state that cannot be read");
            self.show(Presence::Unknown, Some(why));
            return Ok(Vec::new());
        };
        // RFC 4235 section 4.3: an older document is discarded.
        if dialogs.is_stale(&info) {
            return Ok(Vec::new());
        }
        let is_complete = dialogs.apply(info);
        let presence = dialogs.presence();
        self.pickups
            .remember(self.line_id, &self.target, dialogs.pickup());
        tracing::info!(target = %self.target, ?presence, "BLF");
        self.show(presence, None);
        let mut signals = vec![Signal::Known];
        if !is_complete {
            signals.push(Signal::Incomplete);
        }
        Ok(signals)
    }

    /// The lamp goes out, and says why.
    fn after(&self, trouble: &Trouble, _so_far: SoFar) -> Next {
        self.show(Presence::Unknown, Some(trouble.reason()));
        trouble.usual()
    }
}

#[cfg(test)]
mod tests {
    use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

    use super::*;

    const LINE: LineId = LineId::from_u128(1);

    fn lamp() -> (Lamp, UnboundedReceiver<SipEvent>) {
        let (events, received) = unbounded_channel();
        let lamp = Lamp {
            line_id: LINE,
            target: String::from("101@pbx"),
            events,
            pickups: PickupTargets::default(),
            dialogs: Mutex::default(),
        };
        (lamp, received)
    }

    fn notify(is_first: bool, text: &str) -> NotifyBody {
        NotifyBody {
            content_type: Some(String::from(DIALOG_INFO)),
            text: text.to_owned(),
            is_first,
            ..NotifyBody::default()
        }
    }

    fn document(version: u32, kind: &str, id: &str, state: &str) -> String {
        format!(
            "<dialog-info version=\"{version}\" state=\"{kind}\"><dialog id=\"{id}\" call-id=\"{id}\" local-tag=\"l\" remote-tag=\"r\"><state>{state}</state></dialog></dialog-info>"
        )
    }

    fn shown(events: &mut UnboundedReceiver<SipEvent>) -> Option<Presence> {
        match events.try_recv().ok()? {
            SipEvent::Blf { presence, .. } => Some(presence),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_new_subscription_starts_with_no_calls_and_counts_anew() {
        let (lamp, mut events) = lamp();
        let busy = document(7, "full", "a", "confirmed");
        assert_eq!(lamp.heard(&notify(true, &busy)), Ok(vec![Signal::Known]));
        assert_eq!(shown(&mut events), Some(Presence::Busy));
        // Of the old subscription it would be stale, and the call would go on.
        let rings = document(0, "partial", "b", "early");
        let asked = Ok(vec![Signal::Known, Signal::Incomplete]);
        assert_eq!(lamp.heard(&notify(true, &rings)), asked);
        assert_eq!(shown(&mut events), Some(Presence::Ringing));
    }

    #[test]
    fn an_older_document_changes_nothing() {
        let (lamp, mut events) = lamp();
        let send = |first, version, state| {
            let text = document(version, "full", "a", state);
            lamp.heard(&notify(first, &text)).expect("our type")
        };
        send(true, 2, "early");
        send(false, 1, "terminated");
        assert_eq!(shown(&mut events), Some(Presence::Ringing));
        assert_eq!(shown(&mut events), None);
        assert!(lamp.pickups.ringing_at(LINE, "101").is_some());
    }

    #[test]
    fn a_document_that_cannot_be_read_puts_the_lamp_out() {
        let (lamp, mut events) = lamp();
        let rings = document(1, "full", "a", "early");
        lamp.heard(&notify(true, &rings)).expect("our type");
        shown(&mut events);
        let broken = lamp.heard(&notify(false, "<dialog-info version=\"2\"><dia"));
        assert_eq!(broken, Ok(Vec::new()));
        assert_eq!(shown(&mut events), Some(Presence::Unknown));
        assert_eq!(lamp.pickups.ringing_at(LINE, "101"), None);
    }
}
