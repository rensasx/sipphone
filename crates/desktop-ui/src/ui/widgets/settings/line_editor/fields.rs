//! The line's name, server and login: the simple form, and the first tab of the full one.

use iced::Element;

use super::super::rows::{self, Label, Rows};
use super::calls::transport_choices;
use crate::screen::{LineEditorModal, ScreenAction, SecretText};
use crate::ui::i18n::Strings;
use crate::ui::theme::Palette;
use app_core::{SipLine, Transport};

/// What most lines need, on one page.
pub(super) fn simple<'a>(
    modal: &'a LineEditorModal,
    p: Palette,
    s: &'static Strings,
) -> Vec<Element<'a, ScreenAction>> {
    let draft = &modal.draft;
    let mut server = server_rows(modal, p, s);
    server.push(rows::row_of(
        Label::new(p, s.field_transport).note(p, s.simple_transport_hint),
        transport_choices(draft, p, s),
    ));
    vec![
        rows::group(p, s.section_line, name_rows(draft, p, s)),
        rows::group(p, s.section_server, server),
        rows::group(
            p,
            s.section_login,
            vec![username(draft, p, s), password(draft, p, s)],
        ),
    ]
}

/// Everything about who the line is and where it registers.
pub(super) fn auth<'a>(
    modal: &'a LineEditorModal,
    p: Palette,
    s: &'static Strings,
) -> Vec<Element<'a, ScreenAction>> {
    let draft = &modal.draft;
    let backup_port = if modal.has_backup_server() {
        rows::number_field(
            p,
            s.field_backup_port,
            &modal.backup_port,
            usual_backup_port(modal),
            ScreenAction::UpdateDraftBackupPort,
        )
    } else {
        rows::disabled_field(p, s.field_backup_port, modal.backup_port.text())
    };
    // It only stands in for an outbound proxy that is not named.
    let inbound_proxy = if draft.outbound_proxy.trim().is_empty() {
        let changed = ScreenAction::UpdateDraftInboundProxy;
        rows::field(p, s.field_inbound_proxy, &draft.inbound_proxy, changed)
    } else {
        rows::disabled_field(p, s.field_inbound_proxy, &draft.inbound_proxy)
    };
    let mut server = server_rows(modal, p, s);
    server.extend([
        rows::field(
            p,
            s.field_backup_server,
            &draft.backup_server,
            ScreenAction::UpdateDraftBackupServer,
        ),
        backup_port,
        rows::field(
            p,
            s.field_sip_domain,
            &draft.domain,
            ScreenAction::UpdateDraftDomain,
        ),
        rows::field(
            p,
            s.field_outbound_proxy,
            &draft.outbound_proxy,
            ScreenAction::UpdateDraftOutboundProxy,
        ),
        inbound_proxy,
    ]);
    let login = vec![
        username(draft, p, s),
        rows::field(
            p,
            s.field_auth_id,
            &draft.auth_id,
            ScreenAction::UpdateDraftAuthId,
        ),
        password(draft, p, s),
    ];
    vec![
        rows::group(p, s.section_line, name_rows(draft, p, s)),
        rows::group(p, s.section_server, server),
        rows::group(p, s.section_login, login),
    ]
}

fn name_rows<'a>(draft: &'a SipLine, p: Palette, s: &'static Strings) -> Rows<'a> {
    vec![
        rows::field(
            p,
            s.field_line_name,
            &draft.label,
            ScreenAction::UpdateDraftLabel,
        ),
        rows::hinted_field(
            p,
            s.field_display_name,
            &draft.display_name,
            &draft.label,
            ScreenAction::UpdateDraftDisplayName,
        ),
        rows::field(
            p,
            s.field_extension,
            &draft.extension,
            ScreenAction::UpdateDraftExtension,
        ),
    ]
}

fn server_rows<'a>(modal: &'a LineEditorModal, p: Palette, s: &'static Strings) -> Rows<'a> {
    vec![
        rows::field(
            p,
            s.field_sip_server,
            &modal.draft.sip_server,
            ScreenAction::UpdateDraftSipServer,
        ),
        rows::number_field(
            p,
            s.field_port,
            &modal.port,
            usual_port(&modal.draft),
            ScreenAction::UpdateDraftPort,
        ),
    ]
}

/// What stands for a port that is not typed; the search for a transport finds the port too.
fn usual_port(draft: &SipLine) -> String {
    match draft.transport {
        Transport::Auto => Transport::Auto.label().to_owned(),
        transport => transport.default_port().to_string(),
    }
}

/// The port of the backup server when none is typed: the one of the server.
fn usual_backup_port(modal: &LineEditorModal) -> String {
    let own = modal.port.value().ok().flatten();
    own.map_or_else(|| usual_port(&modal.draft), |port| port.to_string())
}

fn username<'a>(draft: &'a SipLine, p: Palette, s: &'static Strings) -> Element<'a, ScreenAction> {
    rows::field(
        p,
        s.field_username,
        &draft.username,
        ScreenAction::UpdateDraftUsername,
    )
}

fn password<'a>(draft: &'a SipLine, p: Palette, s: &'static Strings) -> Element<'a, ScreenAction> {
    let on_change = |typed| ScreenAction::UpdateDraftPassword(SecretText(typed));
    rows::secret_field(p, s.field_password, &draft.password, Some(on_change))
}
