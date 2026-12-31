//! SIP engine: a dedicated runtime thread that registers lines and reports `SipEvent`s.

mod blf;
mod call;
mod engine;
mod feature_sync;
mod incoming;
mod line;
mod lists;
mod message;
mod mwi;
mod network;
mod publication;
mod registration;
mod subscription;
mod transport;

#[cfg(test)]
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod tests;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};
use tokio::sync::oneshot;

use crate::config::{EngineConfig, RUNTIME_THREADS};
use crate::contract::{EventSender, tell};
use crate::error::{SipError, SipResult};
use crate::{
    AudioChoice, DoNotDisturb, LineId, PbxList, RegistrationState, SipCommand, SipEvent, SipLine,
    UserStatus,
};
use call::{Action, Control};
use line::params::LineParams;

enum Command {
    Register(Box<LineParams>),
    Unregister {
        line_id: LineId,
    },
    /// Replaces the watched extensions of one line; empty stops watching.
    WatchBlf {
        params: Box<LineParams>,
        targets: Vec<String>,
    },
    /// Replaces the lists of the PBX one line follows.
    WatchLists {
        params: Box<LineParams>,
        lists: Vec<PbxList>,
    },
    Dial {
        call_id: u64,
        params: Box<LineParams>,
        target: String,
        audio: AudioChoice,
        pickup: bool,
    },
    /// An action on a specific call.
    Call {
        call_id: u64,
        action: call::Action,
    },
    CallWaiting(bool),
    DoNotDisturb(DoNotDisturb),
    UserStatus(Option<UserStatus>),
    DialFeatureCode {
        params: Box<LineParams>,
        code: String,
    },
    PbxDnd {
        line_id: LineId,
        on: bool,
    },
    Statistics(Option<std::time::Duration>),
    AudioTuning(crate::AudioTuning),
    FindAudioDevices(AudioChoice),
    Speakerphone(bool),
    AutoAnswer(Option<AudioChoice>),
    CallTimers {
        media_timeout_secs: u32,
        session_timer_secs: u32,
    },
    NetworkChanged,
    Shutdown {
        done: oneshot::Sender<()>,
    },
}

fn report_stopped(events: &EventSender, reason: String) {
    tracing::error!(%reason, "the SIP engine stopped");
    if events.send(SipEvent::Stopped { reason }).is_err() {
        tracing::debug!("SIP event receiver is closed");
    }
}

/// Tells the shell when the engine thread dies of a panic; the handle alone would only look idle.
struct StopReport(EventSender);

impl Drop for StopReport {
    fn drop(&mut self) {
        if std::thread::panicking() {
            report_stopped(&self.0, String::from("internal error"));
        }
    }
}

/// Cloneable handle to the SIP engine thread. Sending a command only queues it.
#[derive(Clone)]
pub struct SipHandle {
    commands: UnboundedSender<Command>,
    events: EventSender,
    /// Numbers calls; shared with the engine, which numbers incoming calls from the same source.
    call_ids: Arc<AtomicU64>,
}

impl SipHandle {
    /// Starts the engine thread and returns the handle with the receiver of its events.
    /// Never blocks: the runtime, sockets and trust store are set up on the engine thread.
    pub fn start(config: EngineConfig) -> SipResult<(Self, UnboundedReceiver<SipEvent>)> {
        let (events, event_rx) = unbounded_channel();
        Self::start_with(config, events).map(|handle| (handle, event_rx))
    }

    fn start_with(config: EngineConfig, events: EventSender) -> SipResult<Self> {
        let (commands, command_rx) = unbounded_channel();
        let worker_events = events.clone();
        let call_ids = Arc::new(AtomicU64::new(1));
        let worker_ids = Arc::clone(&call_ids);

        std::thread::Builder::new()
            .name(String::from("sip-engine"))
            .spawn(move || {
                // Declared first, so it reports last: after every call has reported its end.
                let _report = StopReport(worker_events.clone());
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(RUNTIME_THREADS)
                    .enable_all()
                    .build();
                match runtime {
                    Ok(runtime) => {
                        let events = worker_events.clone();
                        runtime.block_on(engine::run(command_rx, events, config, worker_ids));
                    }
                    Err(err) => report_stopped(&worker_events, err.to_string()),
                }
            })
            .map_err(|err| SipError::Sip(format!("cannot start the SIP engine thread: {err}")))?;

        Ok(Self {
            commands,
            events,
            call_ids,
        })
    }

    fn queue(&self, command: Command) -> SipResult<()> {
        self.commands
            .send(command)
            .map_err(|_| SipError::Sip(String::from("the SIP engine is not running")))
    }

    fn act(&self, call_id: u64, action: Action) -> SipResult<()> {
        self.queue(Command::Call { call_id, action })
    }

    fn tell(&self, call_id: u64, control: Control) -> SipResult<()> {
        self.act(call_id, Action::Tell(control))
    }

    /// Removes the line's registration (`expires=0`) and stops refreshing it.
    pub fn unregister(&self, line_id: LineId) -> SipResult<()> {
        self.queue(Command::Unregister { line_id })
    }

    /// Unregisters every line and stops the engine; returns when done or after the unregister timeout.
    pub async fn shutdown(&self) {
        let (done, finished) = oneshot::channel();
        if self.queue(Command::Shutdown { done }).is_err() {
            return;
        }
        if finished.await.is_err() {
            tracing::debug!("SIP engine ended before confirming shutdown");
        }
    }

    fn dial_feature_code(&self, line: &SipLine, code: String) -> SipResult<()> {
        match LineParams::from_line(line) {
            Ok(params) => self.queue(Command::DialFeatureCode {
                params: Box::new(params),
                code,
            }),
            Err(err) => {
                let failed = SipEvent::FeatureCode {
                    line_id: line.id,
                    code,
                    outcome: Err(err.to_string()),
                };
                tell(&self.events, failed);
                Ok(())
            }
        }
    }

    fn report_invalid_line(&self, line_id: LineId, err: &SipError) {
        let failed = SipEvent::Registration {
            line_id,
            state: RegistrationState::Failed {
                reason: err.to_string(),
            },
        };
        if self.events.send(failed).is_err() {
            tracing::debug!(%line_id, "SIP event receiver is closed");
        }
    }
}

impl SipHandle {
    /// Numbers a call for `SipCommand::Call`; the engine numbers incoming calls from the same source.
    pub fn next_call_id(&self) -> u64 {
        self.call_ids.fetch_add(1, Ordering::Relaxed)
    }

    /// Sends one command to the engine; the outcome arrives as `SipEvent`s.
    pub fn send(&self, command: SipCommand) -> SipResult<()> {
        match command {
            SipCommand::Register { line } => {
                if !line.enabled {
                    return self.unregister(line.id);
                }
                match LineParams::from_line(&line) {
                    Ok(params) => self.queue(Command::Register(Box::new(params))),
                    Err(err) => {
                        self.report_invalid_line(line.id, &err);
                        Ok(())
                    }
                }
            }
            SipCommand::Unregister { line_id } => self.unregister(line_id),
            SipCommand::Call {
                call_id,
                line,
                target,
                audio,
            } => self.queue(Command::Dial {
                call_id,
                params: Box::new(LineParams::from_line(&line)?),
                target,
                audio,
                pickup: false,
            }),
            SipCommand::PickupBlf {
                call_id,
                line,
                target,
                audio,
            } => self.queue(Command::Dial {
                call_id,
                params: Box::new(LineParams::from_line(&line)?),
                target,
                audio,
                pickup: true,
            }),
            SipCommand::Answer { call_id, audio } => self.act(call_id, Action::Answer(audio)),
            SipCommand::Reject { call_id } | SipCommand::Hangup { call_id } => {
                self.act(call_id, Action::HangUp)
            }
            SipCommand::SetCallTimers {
                media_timeout_secs,
                session_timer_secs,
            } => self.queue(Command::CallTimers {
                media_timeout_secs,
                session_timer_secs,
            }),
            SipCommand::SetAudioTuning(tuning) => self.queue(Command::AudioTuning(tuning)),
            SipCommand::FindAudioDevices { audio } => self.queue(Command::FindAudioDevices(audio)),
            SipCommand::SetSpeakerphone { on } => self.queue(Command::Speakerphone(on)),
            SipCommand::SetStatistics { every } => self.queue(Command::Statistics(every)),
            SipCommand::SetCallWaiting { enabled } => self.queue(Command::CallWaiting(enabled)),
            SipCommand::SetDoNotDisturb(dnd) => self.queue(Command::DoNotDisturb(dnd)),
            SipCommand::SetUserStatus(status) => self.queue(Command::UserStatus(status)),
            SipCommand::DialFeatureCode { line, code } => self.dial_feature_code(&line, code),
            SipCommand::SetPbxDnd { line_id, on } => self.queue(Command::PbxDnd { line_id, on }),
            SipCommand::SetAutoAnswer { audio } => self.queue(Command::AutoAnswer(audio)),
            SipCommand::NetworkChanged => self.queue(Command::NetworkChanged),
            SipCommand::StartAudio { call_id, audio } => {
                self.tell(call_id, Control::StartAudio(audio))
            }
            SipCommand::StopAudio { call_id } => self.tell(call_id, Control::StopAudio),
            SipCommand::Transfer { call_id, target } => {
                self.tell(call_id, Control::Transfer(target))
            }
            SipCommand::AttendedTransfer {
                call_id,
                target_call_id,
            } => self.tell(call_id, Control::AttendedTransfer(target_call_id)),
            SipCommand::SetRecording {
                call_id,
                sink,
                beep,
            } => self.act(call_id, Action::Record { sink, beep }),
            SipCommand::Park { call_id } => self.tell(call_id, Control::Park),
            SipCommand::SetMute { call_id, muted } => self.act(call_id, Action::Mute(muted)),
            SipCommand::Conference { call_id } => self.act(call_id, Action::Conference),
            SipCommand::SetSilenced { call_id, silenced } => {
                self.act(call_id, Action::Silence(silenced))
            }
            SipCommand::SetDeafened { call_id, deafened } => {
                self.act(call_id, Action::Deafen(deafened))
            }
            SipCommand::HangupConference { call_id } => self.act(call_id, Action::HangUpConference),
            SipCommand::SetHold { call_id, held } => self.act(call_id, Action::Hold(held)),
            SipCommand::SendDtmf { call_id, digit } => self.tell(call_id, Control::Dtmf(digit)),
            SipCommand::WatchBlf { line, targets } => self.queue(Command::WatchBlf {
                params: Box::new(LineParams::from_line(&line)?),
                targets,
            }),
            SipCommand::WatchLists { line, lists } => self.queue(Command::WatchLists {
                params: Box::new(LineParams::from_line(&line)?),
                lists,
            }),
        }
    }
}
