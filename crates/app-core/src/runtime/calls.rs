//! Commands to the engine, among them a new call.

use sip_core::{LineStatus, SipCommand, SipError, SipResult};

use crate::state::AppAction;

impl super::AppCore {
    /// Sends one command to the engine; its outcome comes back as events. Every command goes this
    /// way, so that a test sees them all.
    pub(super) fn send(&mut self, command: SipCommand) -> SipResult<()> {
        #[cfg(any(test, feature = "test-support"))]
        self.command_log.push(command.clone());
        match &self.sip {
            Some(engine) => engine.send(command),
            None => Err(SipError::Sip(String::from("the SIP engine is not running"))),
        }
    }

    /// Sends a command whose failure nobody waits for.
    pub(super) fn command(&mut self, command: SipCommand) {
        if let Err(err) = self.send(command) {
            tracing::warn!(%err, "command dropped");
        }
    }

    /// Hands the new outgoing call to the engine, or ends it right away with the reason.
    pub(super) fn dial(&mut self, target: String, pickup: bool) {
        let audio = self.state.audio_choice();
        let outcome = match (&self.sip, self.state.current_line()) {
            (None, _) => Err(String::from("the SIP engine is not running")),
            (_, None) => Err(String::from("no line is selected")),
            (Some(_), Some(line)) if line.status != LineStatus::Registered => {
                Err(format!("line {} is not registered", line.label))
            }
            (Some(engine), Some(line)) => {
                let call_id = engine.next_call_id();
                let line = line.clone();
                let command = if pickup {
                    SipCommand::PickupBlf {
                        call_id,
                        line,
                        target,
                        audio,
                    }
                } else {
                    SipCommand::Call {
                        call_id,
                        line,
                        target,
                        audio,
                    }
                };
                let sent = self.send(command).map(|()| call_id);
                sent.map_err(|err| err.to_string())
            }
        };
        self.apply(match outcome {
            Ok(call_id) => AppAction::CallStarted(call_id),
            Err(reason) => {
                tracing::warn!(%reason, "call not started");
                AppAction::CallStartFailed(reason)
            }
        });
    }

    /// Asks which devices calls use now; before the engine runs there is nobody to ask.
    pub(super) fn ask_for_devices(&mut self) {
        if self.sip.is_some() {
            let audio = self.state.audio_choice();
            self.command(SipCommand::FindAudioDevices { audio });
        }
    }
}
