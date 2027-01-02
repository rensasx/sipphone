//! Data arriving from outside the reducer: stored files, call history and engine events.

use super::*;
use sip_core::UserStatus;

impl AppState {
    /// Handles loaded data and engine events; hands back any action it does not own.
    pub(super) fn apply_events(
        &mut self,
        action: AppAction,
        out: &mut Vec<Effect>,
    ) -> Option<AppAction> {
        match action {
            AppAction::ConfigLoaded(cfg) => {
                self.unreadable_files.retain(|f| *f != StoredFile::Config);
                self.apply_persisted(*cfg);
                out.push(Effect::Run(JobKind::LoadTls {
                    ca_path: self.tls_ca_path.clone(),
                    cert_path: self.tls_client_cert_path.clone(),
                    key_path: self.tls_client_key_path.clone(),
                }));
                let days = self.history_retention.days();
                out.extend(days.map(|days| Effect::Run(JobKind::PruneCalls(days))));
            }
            AppAction::LinesLoaded(data) => {
                self.unreadable_files.retain(|f| *f != StoredFile::Lines);
                self.apply_persisted_lines(data);
                out.push(Effect::RegisterAll {
                    previous: Vec::new(),
                });
            }
            AppAction::ContactsLoaded(contacts) => {
                self.unreadable_files.retain(|f| *f != StoredFile::Contacts);
                self.set_own_contacts(contacts);
            }
            AppAction::CheckContactsFile => out.push(Effect::Run(JobKind::CheckContactsFile)),
            AppAction::SipEvent(event) => self.on_sip_event(event, out),
            AppAction::FileUnreadable(file) => {
                if !self.unreadable_files.contains(&file) {
                    self.unreadable_files.push(file);
                }
                // Without a readable config the engine starts with its default settings.
                if file == StoredFile::Config {
                    out.push(Effect::StartEngine);
                }
            }
            AppAction::FileMissing(file) => {
                self.unreadable_files.retain(|f| *f != file);
                if file == StoredFile::Config {
                    out.push(Effect::Run(JobKind::LoadTls {
                        ca_path: String::new(),
                        cert_path: String::new(),
                        key_path: String::new(),
                    }));
                }
            }
            AppAction::HistoryLoaded(history) => {
                self.next_history_id = history.iter().map(|h| h.id).max().unwrap_or(0) + 1;
                self.history = history;
                out.push(Effect::Run(JobKind::MeasureCallsDb));
            }
            AppAction::CallStored {
                local_id,
                stored_id,
            } => {
                if let Some(entry) = self.history.iter_mut().find(|e| e.id == local_id) {
                    entry.id = stored_id;
                    // A recording that was saved before the call itself got its row.
                    if let Some(path) = entry.recording_path.clone() {
                        out.push(Effect::Run(JobKind::StoreRecordingPath { stored_id, path }));
                    }
                }
                // Keep provisional IDs above every stored one so they never collide.
                self.next_history_id = self.next_history_id.max(stored_id + 1);
                out.push(Effect::Run(JobKind::MeasureCallsDb));
            }
            AppAction::CallsDbStatsUpdated(stats) => {
                self.calls_db_stats = stats;
            }
            AppAction::BundleImported { bundle, selection } => {
                let before = self.lines.clone();
                let previous = before.iter().map(|line| line.id).collect();
                let kept = self.history_retention;
                self.apply_export_bundle(*bundle, selection);
                if self.history_retention != kept
                    && let Some(days) = self.history_retention.days()
                {
                    out.push(Effect::Run(JobKind::PruneCalls(days)));
                }
                self.keep_told_of(&before, out);
                self.settings_notice = Some(Notice::BackupImported);
                out.push(Effect::RegisterAll { previous });
                out.push(Effect::Save(StoredFile::Config));
                out.push(Effect::Save(StoredFile::Lines));
                out.push(Effect::Save(StoredFile::Contacts));
            }
            other => return Some(other),
        }
        None
    }

    /// Takes over what the engine reports.
    fn on_sip_event(&mut self, event: SipEvent, out: &mut Vec<Effect>) {
        match event {
            SipEvent::Call { call_id, event } => self.on_call_event(call_id, event, out),
            SipEvent::Calls(calls) => {
                self.engine_calls = calls;
                self.arrange_calls();
            }
            SipEvent::Refused {
                line_id,
                number,
                name,
                diverted_from,
                why,
            } => self.on_refused(line_id, (number, name), diverted_from, why, out),
            SipEvent::FeatureCode {
                line_id,
                code,
                outcome,
            } => self.on_feature_code(line_id, &code, outcome, out),
            SipEvent::PbxDnd { line_id, state } => self.on_pbx_dnd(line_id, state, out),
            SipEvent::AudioLevels(levels) => self.audio_levels = levels,
            SipEvent::AudioDevices(found) => self.audio_codecs.in_use = found,
            SipEvent::Speakerphone(state) => self.speakerphone = state,
            SipEvent::SpeakerphoneFailed { reason } => {
                self.call_notice = Some(CallNotice {
                    line_id: self.call_line,
                    text: format!("The loudspeaker cannot be used: {reason}"),
                });
            }
            SipEvent::Stopped { reason } => {
                self.audio_levels = AudioLevels::default();
                self.speakerphone = SpeakerphoneState::default();
                self.forget_dnd_at_pbx();
                self.on_engine_stopped(&reason, out);
                out.push(Effect::RestartEngine);
            }
            SipEvent::Blf {
                line_id,
                target,
                presence,
                note,
            } => self.on_blf(line_id, &target, presence, &note),
            SipEvent::List {
                line_id,
                list,
                update,
            } => self.on_list(line_id, list, update),
            SipEvent::Inbound { line_id, inbound } => self.on_inbound(line_id, inbound),
            SipEvent::Reachability {
                line_id,
                target,
                reach,
                status,
            } => self.on_reachability(line_id, &target, reach, status.as_ref()),
            SipEvent::Mwi {
                line_id,
                waiting,
                new_messages,
                old_messages,
            } => {
                self.mwi
                    .insert(line_id, (waiting, new_messages, old_messages));
            }
            SipEvent::Registration { line_id, state } => self.on_registration(line_id, state),
            SipEvent::TransportFound { line_id, transport } => {
                self.on_transport_found(line_id, transport);
            }
        }
    }

    /// BLF shows the selected line's PBX; a report from another line is stale.
    fn is_selected(&self, line_id: LineId) -> bool {
        self.current_line().is_some_and(|line| line.id == line_id)
    }

    fn on_blf(&mut self, line_id: LineId, target: &str, presence: Presence, note: &Option<String>) {
        if !self.is_selected(line_id) {
            return;
        }
        for contact in self.watched_contacts(target) {
            contact.show_lamp(presence, note.as_deref());
        }
    }

    fn on_inbound(&mut self, line_id: LineId, inbound: Inbound) {
        if let Some(line) = self.lines.iter_mut().find(|l| l.id == line_id) {
            line.inbound = inbound;
        }
        // Changes no longer arrive, so what the contacts show may be out of date.
        if inbound == Inbound::Silent && self.is_selected(line_id) {
            self.forget_presence();
        }
    }

    /// What the PBX said is not known to be true any more. The subscriptions stay, and tell everything
    /// again once the way to the PBX is open.
    fn forget_presence(&mut self) {
        self.reset_blf_except(&[]);
        for place in self.parking.iter_mut().flatten() {
            place.taken_since = None;
        }
    }

    fn on_reachability(
        &mut self,
        line_id: LineId,
        target: &str,
        reach: Reach,
        status: Option<&UserStatus>,
    ) {
        if !self.is_selected(line_id) {
            return;
        }
        for contact in self.watched_contacts(target) {
            contact.show_reach(reach, status.cloned());
        }
    }

    fn on_registration(&mut self, line_id: LineId, state: RegistrationState) {
        let Some(line) = self.lines.iter_mut().find(|l| l.id == line_id) else {
            return;
        };
        // A late event for a line the owner already disabled must not revive it.
        let state = if line.enabled {
            state
        } else {
            RegistrationState::Unregistered
        };
        (line.status, line.registration_error) = match state {
            RegistrationState::Registering => (LineStatus::Connecting, None),
            RegistrationState::Registered => (LineStatus::Registered, None),
            RegistrationState::Failed { reason } => (LineStatus::Offline, Some(reason)),
            RegistrationState::Unregistered => (LineStatus::Offline, None),
        };
        if line.status == LineStatus::Offline {
            line.found_transport = None;
            if self.is_selected(line_id) {
                self.forget_presence();
            }
        }
    }

    fn on_transport_found(&mut self, line_id: LineId, transport: Transport) {
        let line = self.lines.iter_mut().find(|line| line.id == line_id);
        if let Some(line) = line.filter(|line| line.enabled) {
            line.found_transport = Some(transport);
        }
    }

    /// Contacts watched for BLF whose number matches `target`.
    fn watched_contacts<'a>(
        &'a mut self,
        target: &'a str,
    ) -> impl Iterator<Item = &'a mut Contact> {
        self.contacts
            .iter_mut()
            .filter(move |c| c.blf_subscribe && c.number.eq_ignore_ascii_case(target))
    }
}
