//! Starts the SIP engine, starts it again when it dies, and tells it which lines and extensions
//! it should look after.

use std::time::{Duration, Instant};

use sip_core::{
    EngineConfig, LineId, PbxList, RegistrationState, SipCommand, SipEvent, SipHandle, SipResult,
};

use super::AppCore;
use crate::models::{Failure, Notice};
use crate::state::AppAction;

mod wanted;

pub(super) use wanted::Wanted;

/// An engine that ran at least this long is started again when it dies.
const ENGINE_RESTART_AFTER: Duration = Duration::from_secs(30);

impl AppCore {
    pub(super) fn line_ids(&self) -> Vec<LineId> {
        self.state.lines.iter().map(|l| l.id).collect()
    }

    /// Reports an engine problem on every line that is waiting for it.
    fn sip_unavailable(&mut self, reason: &str) {
        let waiting: Vec<LineId> = self
            .state
            .lines
            .iter()
            .filter(|l| l.enabled)
            .map(|l| l.id)
            .collect();
        for line_id in waiting {
            self.apply(AppAction::SipEvent(SipEvent::Registration {
                line_id,
                state: RegistrationState::Failed {
                    reason: reason.to_owned(),
                },
            }));
        }
    }

    /// Starts the SIP engine once, then registers the lines that are already loaded.
    pub(super) fn start_sip(&mut self) {
        if self.sip.is_some() || self.sip_start_failed {
            return;
        }
        let mut config = EngineConfig::default()
            .with_request_timeout_secs(self.state.sip_request_timeout_secs)
            .with_media_timeout_secs(self.state.media_timeout_secs)
            .with_session_timer_secs(self.state.session_timer_secs)
            .with_server_check_secs(self.state.server_check_secs)
            .with_max_calls(self.state.max_calls)
            .with_max_conference_calls(self.state.max_conference_calls);
        if let Some(ca_pem) = self.tls_material.ca_pem.clone() {
            config.tls_trust = sip_core::TlsTrust::SystemPlusPem(ca_pem);
        }
        config.tls_client_identity = self.tls_material.client_identity.clone();
        config.tls_spki_pins = self.state.tls_spki_pins.clone();
        match SipHandle::start(config) {
            Ok((client, events)) => {
                self.sip = Some(client);
                self.events = Some(events);
                self.engine_started = Some(Instant::now());
                self.told = None;
                self.sync_sip_lines(&[]);
            }
            Err(err) => {
                tracing::error!(%err, "SIP engine is unavailable");
                self.sip_start_failed = true;
                self.sip_unavailable(&err.to_string());
            }
        }
    }

    /// The engine died: starts a new one, unless this one hardly ran, which would only repeat.
    pub(super) fn on_engine_stopped(&mut self) {
        let ran_well = self
            .engine_started
            .take()
            .is_some_and(|started| started.elapsed() >= ENGINE_RESTART_AFTER);
        self.sip = None;
        self.recordings.clear();
        self.watching = None;
        self.sip_start_failed = !ran_well;
        tracing::error!(restart = ran_well, "the SIP engine stopped");
        self.start_sip();
    }

    /// Registers every line (disabled ones are unregistered) and unregisters ids that no longer exist.
    /// Keeps going after a failure and returns the first error.
    fn sync_lines(&mut self, previous_ids: &[LineId]) -> SipResult<()> {
        let mut first_error = Ok(());
        for line in self.state.lines.clone() {
            let line_id = line.id;
            if let Err(err) = self.send(SipCommand::Register { line }) {
                tracing::warn!(%line_id, %err, "cannot queue line registration");
                first_error = first_error.and(Err(err));
            }
        }
        let kept = self.line_ids();
        for &line_id in previous_ids.iter().filter(|id| !kept.contains(id)) {
            if let Err(err) = self.send(SipCommand::Unregister { line_id }) {
                tracing::warn!(%line_id, %err, "cannot queue line unregistration");
                first_error = first_error.and(Err(err));
            }
        }
        first_error
    }

    pub(super) fn sync_sip_lines(&mut self, previous_ids: &[LineId]) {
        if self.sip.is_none() {
            // Not started yet: `start_sip` registers every loaded line.
            if self.sip_start_failed {
                self.sip_unavailable("the SIP engine is not running");
            }
            return;
        }
        // New settings may mean another PBX: the line is watched again when it is registered.
        self.watching = None;
        if let Err(err) = self.sync_lines(previous_ids) {
            self.apply(AppAction::SettingsNotice(Notice::failed(
                Failure::UseEngine,
                &err,
            )));
            self.sip_unavailable(&err.to_string());
        }
    }

    /// Tells the engine what changed in what it has to know; a new one is told everything.
    pub(super) fn tell_engine(&mut self) {
        if self.sip.is_none() {
            return;
        }
        let mut wanted = Wanted::of(&self.state, self.watching);
        self.watching = wanted.watched_line();
        let told = self.told.take();
        let lists_told = told.as_ref().and_then(Wanted::lists);
        if wanted.lists() != lists_told {
            let lists = wanted.lists().map_or(&[][..], |(_, lists)| lists);
            let asked: Vec<PbxList> = lists.iter().map(|(list, _)| *list).collect();
            let selected = self.state.current_line().map(|line| line.id);
            self.state.begin_lists(selected, &asked);
            // Whoever is on no list any more is watched one by one.
            wanted = Wanted::of(&self.state, self.watching);
        }
        let lamps_told = told.as_ref().and_then(Wanted::lamps);
        if wanted.lamps() != lamps_told {
            self.forget_lamps(&wanted, lamps_told.map(|(line_id, _)| line_id));
        }
        for command in wanted.since(told.as_ref(), &self.state.lines) {
            self.command(command);
        }
        self.told = Some(wanted);
    }

    /// The lamps nobody tells about any more go out. Those of another line than before too: the new
    /// one fills them in.
    fn forget_lamps(&mut self, wanted: &Wanted, line_before: Option<LineId>) {
        let mut keep = self.state.listed_numbers();
        if let Some((line_id, lamps)) = wanted.lamps()
            && line_before == Some(line_id)
        {
            keep.extend(lamps.iter().cloned());
        }
        let keep: Vec<&str> = keep.iter().map(String::as_str).collect();
        self.state.reset_blf_except(&keep);
    }

    pub(super) fn register_sip_line(&mut self, line_id: LineId) {
        let lines = &self.state.lines;
        let Some(line) = lines.iter().find(|line| line.id == line_id).cloned() else {
            return;
        };
        self.stop_watching(line_id);
        if self.sip.is_none() && !self.sip_start_failed {
            return; // `start_sip` registers every loaded line
        }
        if let Err(err) = self.send(SipCommand::Register { line }) {
            tracing::warn!(%line_id, %err, "cannot queue line registration");
            self.apply(AppAction::SipEvent(SipEvent::Registration {
                line_id,
                state: RegistrationState::Failed {
                    reason: err.to_string(),
                },
            }));
        }
    }

    /// The settings of the line change: it is watched again when it is registered with them.
    fn stop_watching(&mut self, line_id: LineId) {
        self.watching = self.watching.filter(|id| *id != line_id);
    }

    pub(super) fn unregister_sip_line(&mut self, line_id: LineId) {
        self.stop_watching(line_id);
        if self.sip.is_some()
            && let Err(err) = self.send(SipCommand::Unregister { line_id })
        {
            tracing::warn!(%line_id, %err, "cannot queue line unregistration");
        }
    }
}

#[cfg(test)]
mod tests;
