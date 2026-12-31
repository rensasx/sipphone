//! Bridges the SIP engine and the Iced shell: event subscription and line synchronization.

use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, PoisonError};

use iced::Subscription;
use tokio::sync::mpsc::UnboundedReceiver;

use super::ShellMessage;
use app_core::{AppAction, SipEvent};

/// One-shot holder of the engine's event receiver, handed to an Iced subscription.
#[derive(Clone)]
pub(super) struct SipEvents(Arc<Mutex<Option<UnboundedReceiver<SipEvent>>>>);

impl Hash for SipEvents {
    fn hash<H: Hasher>(&self, state: &mut H) {
        Arc::as_ptr(&self.0).hash(state);
    }
}

impl SipEvents {
    pub fn new(receiver: UnboundedReceiver<SipEvent>) -> Self {
        Self(Arc::new(Mutex::new(Some(receiver))))
    }

    /// Streams engine events into the shell as `AppAction::SipEvent`.
    pub fn subscription(&self) -> Subscription<ShellMessage> {
        Subscription::run_with(self.clone(), |events| {
            let receiver = events
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .take();
            iced::futures::stream::unfold(receiver, |receiver| async move {
                let mut receiver = receiver?;
                let event = receiver.recv().await?;
                Some((event, Some(receiver)))
            })
        })
        .map(|event| ShellMessage::Action(AppAction::SipEvent(event)))
    }
}
