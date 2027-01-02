//! Settings → SIP line editor: open it, change the draft, hand the finished line over.

use app_core::{LineId, SipLine, Transport, change_transport};

use super::*;

impl ScreenState {
    /// Handles line editor actions; hands back any action it does not own.
    pub(super) fn apply_line_editor(
        &mut self,
        action: ScreenAction,
        app: &AppState,
        ask: &mut Vec<AppAction>,
    ) -> Option<ScreenAction> {
        match action {
            ScreenAction::OpenNewLineModal => {
                self.open_line_editor(
                    None,
                    SipLine::new_template(LineId::now_v7(), app.lines.len() + 1),
                );
            }
            ScreenAction::OpenEditLineModal(index) => {
                if let Some(line) = app.lines.get(index) {
                    self.open_line_editor(Some(index), line.clone());
                }
            }
            ScreenAction::CloseLineModal => {
                self.close_line_editor();
            }
            ScreenAction::SaveLineModal => {
                let line = self
                    .line_modal
                    .as_ref()
                    .and_then(LineEditorModal::finished_line);
                if let Some(line) = line
                    && let Some(modal) = self.close_line_editor()
                {
                    ask.push(AppAction::SaveLine {
                        index: modal.editing_index,
                        draft: Box::new(line),
                    });
                }
            }
            other => return self.apply_draft_field(other),
        }
        None
    }

    /// The draft stays while another section of Settings is on screen.
    pub fn line_editor_shown(&self) -> bool {
        self.line_modal.is_some() && self.settings_tab == SettingsTab::Lines
    }

    /// Closes the editor, and Settings with it when they were opened only for it.
    pub(super) fn close_line_editor(&mut self) -> Option<LineEditorModal> {
        let modal = self.line_modal.take()?;
        if modal.opened_settings {
            self.settings_open = false;
        }
        Some(modal)
    }

    fn open_line_editor(&mut self, editing_index: Option<usize>, mut draft: SipLine) {
        // A line without a name of its own is shown under the name of the line.
        if draft.display_name.is_empty() {
            draft.display_name.clone_from(&draft.label);
        }
        self.close_dropdowns();
        let opened_settings = !self.settings_open;
        self.settings_open = true;
        self.settings_tab = SettingsTab::Lines;
        self.line_modal = Some(LineEditorModal {
            editing_index,
            opened_settings,
            advanced: false,
            tab: LineEditorTab::default(),
            port: NumberText::new(draft.port),
            backup_port: NumberText::new(draft.backup_port),
            register_expires: NumberText::new(draft.register_expires),
            draft,
        });
    }

    /// Handles edits to the open modal's draft; no-ops while no modal is open.
    fn apply_draft_field(&mut self, action: ScreenAction) -> Option<ScreenAction> {
        let Some(m) = &mut self.line_modal else {
            return (!is_draft_action(&action)).then_some(action);
        };
        match action {
            ScreenAction::ToggleLineEditorAdvanced => m.advanced = !m.advanced,
            ScreenAction::SelectLineEditorTab(tab) => m.tab = tab,
            ScreenAction::UpdateDraftLabel(val) => m.rename(val),
            ScreenAction::UpdateDraftDisplayName(val) => m.draft.display_name = val,
            ScreenAction::UpdateDraftExtension(val) => m.draft.extension = val,
            ScreenAction::UpdateDraftSipServer(val) => m.draft.sip_server = val,
            ScreenAction::UpdateDraftBackupServer(val) => m.draft.backup_server = val,
            ScreenAction::UpdateDraftBackupPort(val) => m.backup_port.set(&val),
            ScreenAction::UpdateDraftDomain(val) => m.draft.domain = val,
            ScreenAction::UpdateDraftOutboundProxy(val) => m.draft.outbound_proxy = val,
            ScreenAction::UpdateDraftInboundProxy(val) => m.draft.inbound_proxy = val,
            ScreenAction::UpdateDraftUsername(val) => m.draft.username = val,
            ScreenAction::UpdateDraftAuthId(val) => m.draft.auth_id = val,
            ScreenAction::UpdateDraftPassword(SecretText(val)) => m.draft.password = val,
            ScreenAction::UpdateDraftPort(val) => m.port.set(&val),
            ScreenAction::UpdateDraftExpires(val) => m.register_expires.set(&val),
            ScreenAction::SetDraftTransport(t) => m.change_transport(t),
            ScreenAction::UpdateDraftWsPath(val) => m.draft.ws_path = val,
            ScreenAction::SetDraftSrtp(srtp) => m.draft.srtp = srtp,
            ScreenAction::SetDraftDtlsCertificate(kind) => m.draft.dtls_certificate = kind,
            ScreenAction::SetDraftTransfer(method) => m.draft.transfer = method,
            ScreenAction::UpdateDraftTransferDtmf(val) => m.draft.transfer_dtmf = val,
            ScreenAction::UpdateDraftParkTarget(val) => m.draft.park_target = val,
            ScreenAction::UpdateDraftPickupPrefix(val) => m.draft.pickup_prefix = val,
            ScreenAction::UpdateDraftExtensionList(val) => m.draft.extension_list = val,
            ScreenAction::UpdateDraftParkingList(val) => m.draft.parking_list = val,
            ScreenAction::SetDraftDtmf(dtmf) => m.draft.dtmf = dtmf,
            ScreenAction::ToggleDraftPublishState => {
                m.draft.publish_state = !m.draft.publish_state;
            }
            ScreenAction::ToggleDraftDnd => m.draft.dnd.enabled = !m.draft.dnd.enabled,
            ScreenAction::SetDraftDndAnswer(answer) => m.draft.dnd.answer = answer,
            ScreenAction::ToggleDraftDndSync => m.draft.dnd.sync = !m.draft.dnd.sync,
            ScreenAction::UpdateDraftDndOnCode(val) => m.draft.dnd.on_code = val,
            ScreenAction::UpdateDraftDndOffCode(val) => m.draft.dnd.off_code = val,
            ScreenAction::ToggleDraftIce => m.draft.ice_enabled = !m.draft.ice_enabled,
            ScreenAction::ToggleDraftStun => m.draft.stun_enabled = !m.draft.stun_enabled,
            ScreenAction::UpdateDraftStunServer(val) => m.draft.stun_server = val,
            ScreenAction::ToggleDraftTurn => m.draft.turn.enabled = !m.draft.turn.enabled,
            ScreenAction::UpdateDraftTurnServer(val) => m.draft.turn.server = val,
            ScreenAction::SetDraftTurnTransport(way) => m.draft.turn.transport = way,
            ScreenAction::UpdateDraftTurnUsername(val) => m.draft.turn.username = val,
            ScreenAction::UpdateDraftTurnPassword(SecretText(val)) => m.draft.turn.password = val,
            ScreenAction::ToggleDraftEnabled => m.draft.enabled = !m.draft.enabled,
            ScreenAction::ToggleDraftCodec(codec) => {
                let entry = m.draft.codecs.iter_mut().find(|c| c.codec == codec);
                if let Some(entry) = entry {
                    entry.enabled = !entry.enabled;
                }
            }
            ScreenAction::RaiseDraftCodec(codec) => {
                let place = m.draft.codecs.iter().position(|c| c.codec == codec);
                if let Some(place) = place.filter(|place| *place > 0) {
                    m.draft.codecs.swap(place, place - 1);
                }
            }
            ScreenAction::LowerDraftCodec(codec) => {
                let place = m.draft.codecs.iter().position(|c| c.codec == codec);
                if let Some(place) = place.filter(|place| place + 1 < m.draft.codecs.len()) {
                    m.draft.codecs.swap(place, place + 1);
                }
            }
            other => return Some(other),
        }
        None
    }
}

impl LineEditorModal {
    /// The display name follows the name of the line until one of its own is typed.
    fn rename(&mut self, label: String) {
        let draft = &mut self.draft;
        if draft.display_name.is_empty() || draft.display_name == draft.label {
            draft.display_name.clone_from(&label);
        }
        draft.label = label;
    }

    /// An own port stays; the usual one of the old transport makes room for that of the new one.
    fn change_transport(&mut self, transport: Transport) {
        if let Ok(port) = self.port.value() {
            self.draft.port = port;
            change_transport(&mut self.draft, transport);
            self.port = NumberText::new(self.draft.port);
        } else {
            change_transport(&mut self.draft, transport);
        }
    }
}

/// True for the actions that only edit the open modal (ignored when none is open).
fn is_draft_action(action: &ScreenAction) -> bool {
    matches!(
        action,
        ScreenAction::ToggleLineEditorAdvanced
            | ScreenAction::SelectLineEditorTab(_)
            | ScreenAction::UpdateDraftLabel(_)
            | ScreenAction::UpdateDraftDisplayName(_)
            | ScreenAction::UpdateDraftExtension(_)
            | ScreenAction::UpdateDraftSipServer(_)
            | ScreenAction::UpdateDraftBackupServer(_)
            | ScreenAction::UpdateDraftBackupPort(_)
            | ScreenAction::UpdateDraftDomain(_)
            | ScreenAction::UpdateDraftOutboundProxy(_)
            | ScreenAction::UpdateDraftInboundProxy(_)
            | ScreenAction::UpdateDraftUsername(_)
            | ScreenAction::UpdateDraftAuthId(_)
            | ScreenAction::UpdateDraftPassword(_)
            | ScreenAction::UpdateDraftPort(_)
            | ScreenAction::UpdateDraftExpires(_)
            | ScreenAction::SetDraftTransport(_)
            | ScreenAction::UpdateDraftWsPath(_)
            | ScreenAction::SetDraftSrtp(_)
            | ScreenAction::SetDraftDtlsCertificate(_)
            | ScreenAction::SetDraftTransfer(_)
            | ScreenAction::UpdateDraftTransferDtmf(_)
            | ScreenAction::UpdateDraftParkTarget(_)
            | ScreenAction::UpdateDraftPickupPrefix(_)
            | ScreenAction::UpdateDraftExtensionList(_)
            | ScreenAction::UpdateDraftParkingList(_)
            | ScreenAction::SetDraftDtmf(_)
            | ScreenAction::ToggleDraftPublishState
            | ScreenAction::ToggleDraftDnd
            | ScreenAction::SetDraftDndAnswer(_)
            | ScreenAction::ToggleDraftDndSync
            | ScreenAction::UpdateDraftDndOnCode(_)
            | ScreenAction::UpdateDraftDndOffCode(_)
            | ScreenAction::ToggleDraftIce
            | ScreenAction::ToggleDraftStun
            | ScreenAction::UpdateDraftStunServer(_)
            | ScreenAction::ToggleDraftTurn
            | ScreenAction::UpdateDraftTurnServer(_)
            | ScreenAction::SetDraftTurnTransport(_)
            | ScreenAction::UpdateDraftTurnUsername(_)
            | ScreenAction::UpdateDraftTurnPassword(_)
            | ScreenAction::ToggleDraftEnabled
            | ScreenAction::ToggleDraftCodec(_)
            | ScreenAction::RaiseDraftCodec(_)
            | ScreenAction::LowerDraftCodec(_)
    )
}
