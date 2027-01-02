//! Forms and lists: contacts, line drafts and the choices made in the settings.

use super::*;
use app_core::DndAnswer;

#[test]
fn a_contact_is_added_and_edited_through_one_form() {
    let mut phone = Phone::new();
    phone.act(ScreenAction::ToggleAddContactForm);
    assert!(phone.act(ScreenAction::SaveNewContact).is_empty());
    assert!(phone.screen.show_add_contact, "nothing typed yet");
    phone.act(ScreenAction::NewContactNameChanged(typed(" Alice ")));
    phone.act(ScreenAction::NewContactNumberChanged(typed("101")));
    phone.act(ScreenAction::SaveNewContact);
    assert!(!phone.screen.show_add_contact);
    assert_eq!(phone.app.contacts[0].name, "Alice");

    let id = phone.app.contacts[0].id;
    phone.act(ScreenAction::ToggleAddContactForm);
    phone.act(ScreenAction::EditContact(id));
    assert!(!phone.screen.show_add_contact, "never two open forms");
    assert_eq!(phone.screen.new_contact_name, "Alice");
    phone.act(ScreenAction::NewContactNumberChanged(typed("  ")));
    assert!(phone.act(ScreenAction::SaveContactEdit).is_empty());
    assert_eq!(phone.screen.edit_contact, Some(id), "still open");
    phone.act(ScreenAction::NewContactNumberChanged(typed("102")));
    phone.act(ScreenAction::SaveContactEdit);
    assert_eq!(phone.app.contacts[0].number, "102");
    assert_eq!(phone.screen.edit_contact, None);

    phone.act(ScreenAction::EditContact(id));
    phone.act(ScreenAction::NewContactNameChanged(typed("Changed")));
    phone.act(ScreenAction::CancelContactForm);
    assert_eq!(phone.app.contacts[0].name, "Alice");
    assert!(phone.screen.new_contact_name.is_empty());
}

#[test]
fn deleting_a_contact_is_confirmed_first() {
    let mut phone = Phone::new();
    let id = phone.contact("Alice", "101");
    phone.act(ScreenAction::RequestDeleteContact(id));
    assert_eq!(phone.app.contacts.len(), 1);
    phone.act(ScreenAction::CancelDeleteContact);
    assert_eq!(phone.screen.confirm_delete_contact, None);
    phone.act(ScreenAction::RequestDeleteContact(id));
    phone.app(AppAction::DeleteContact(id));
    assert!(phone.app.contacts.is_empty());
    assert_eq!(phone.screen.confirm_delete_contact, None);

    let id = phone.contact("Reception", "100");
    phone.app.contacts[0].locked = true;
    phone.act(ScreenAction::RequestDeleteContact(id));
    assert_eq!(phone.screen.confirm_delete_contact, None, "locked");
}

#[test]
fn the_lists_show_what_is_searched_for() {
    let mut phone = Phone::new();
    phone.contact("Alice", "101");
    phone.contact("Bob", "102");
    phone.act(ScreenAction::ContactSearchChanged(typed("ali")));
    assert_eq!(phone.view().filtered_contacts().len(), 1);
    phone.act(ScreenAction::ToggleFavoritesOnly);
    assert!(phone.view().filtered_contacts().is_empty());
    phone.act(ScreenAction::TransferTargetChanged(typed("102")));
    assert_eq!(phone.view().transfer_matches()[0].name, "Bob");

    phone.incoming(1);
    phone.event(1, CallEvent::Ended(CallEnd::Missed));
    phone.act(ScreenAction::SetHistoryFilter(HistoryFilter::Missed));
    assert_eq!(phone.view().filtered_history().len(), 1);
    phone.act(ScreenAction::SetHistoryFilter(HistoryFilter::Outgoing));
    assert!(phone.view().filtered_history().is_empty());
}

#[test]
fn a_line_is_edited_as_a_draft_and_saved_as_a_whole() {
    let mut phone = Phone::new();
    // Without an open editor the fields go nowhere.
    phone.act(ScreenAction::UpdateDraftLabel(typed("ignored")));
    assert!(phone.screen.line_modal.is_none());

    phone.act(ScreenAction::OpenNewLineModal);
    phone.act(ScreenAction::ToggleLineEditorAdvanced);
    phone.act(ScreenAction::SelectLineEditorTab(LineEditorTab::CodecsNat));
    phone.act(ScreenAction::UpdateDraftLabel(typed("Branch")));
    phone.act(ScreenAction::UpdateDraftUsername(typed("777")));
    phone.act(ScreenAction::UpdateDraftPassword(SecretText(typed("pw"))));
    phone.act(ScreenAction::SetDraftTransport(Transport::Tls));
    phone.act(ScreenAction::SetDraftSrtp(SrtpMode::Mandatory));
    let modal = phone.screen.line_modal.as_ref().expect("open editor");
    assert!(modal.advanced && modal.tab == LineEditorTab::CodecsNat);
    assert_eq!(modal.port.text(), "", "the usual port");
    assert!(phone.app.lines.is_empty(), "nothing is saved yet");

    phone.act(ScreenAction::SaveLineModal);
    assert!(phone.screen.line_modal.is_none());
    assert_eq!(phone.app.lines[0].label, "Branch");
    assert_eq!(phone.app.lines[0].srtp, SrtpMode::Mandatory);
    assert!(phone.app.lines[0].has_password);

    phone.act(ScreenAction::OpenEditLineModal(0));
    phone.act(ScreenAction::UpdateDraftLabel(typed("Dropped")));
    phone.act(ScreenAction::CloseLineModal);
    phone.act(ScreenAction::OpenEditLineModal(99));
    assert!(phone.screen.line_modal.is_none());
    assert_eq!(phone.app.lines[0].label, "Branch");
    phone.act(ScreenAction::OpenEditLineModal(0));
    phone.act(ScreenAction::UpdateDraftLabel(typed("Office")));
    phone.act(ScreenAction::SaveLineModal);
    assert_eq!(phone.app.lines.len(), 1);
    assert_eq!(phone.app.lines[0].label, "Office");
}

#[test]
fn the_display_name_follows_the_name_of_the_line_until_it_is_typed() {
    let mut phone = Phone::new();
    phone.act(ScreenAction::OpenNewLineModal);
    let shown = |phone: &Phone| {
        let draft = &phone.screen.line_modal.as_ref().expect("open").draft;
        draft.display_name.clone()
    };
    assert_eq!(shown(&phone), "Line 1");
    phone.act(ScreenAction::UpdateDraftLabel(typed("Office")));
    assert_eq!(shown(&phone), "Office");
    phone.act(ScreenAction::UpdateDraftDisplayName(typed("Alice")));
    phone.act(ScreenAction::UpdateDraftLabel(typed("Home")));
    assert_eq!(shown(&phone), "Alice");
    // Cleared, it follows again.
    phone.act(ScreenAction::UpdateDraftDisplayName(typed("")));
    phone.act(ScreenAction::UpdateDraftLabel(typed("Desk")));
    assert_eq!(shown(&phone), "Desk");
}

#[test]
fn nat_and_dtls_settings_are_saved_with_the_line() {
    let mut phone = Phone::new();
    phone.act(ScreenAction::ToggleDraftIce);
    assert!(phone.screen.line_modal.is_none(), "no editor is open");

    phone.act(ScreenAction::OpenNewLineModal);
    phone.act(ScreenAction::SetDraftSrtp(SrtpMode::Dtls));
    phone.act(ScreenAction::SetDraftDtlsCertificate(DtlsCertificate::Rsa));
    phone.act(ScreenAction::ToggleDraftIce);
    phone.act(ScreenAction::ToggleDraftStun);
    phone.act(ScreenAction::UpdateDraftStunServer(typed("stun.example")));
    phone.act(ScreenAction::ToggleDraftTurn);
    phone.act(ScreenAction::UpdateDraftTurnServer(typed("turn.example")));
    phone.act(ScreenAction::SetDraftTurnTransport(TurnTransport::Tls));
    phone.act(ScreenAction::UpdateDraftTurnUsername(typed("alice")));
    phone.act(ScreenAction::UpdateDraftTurnPassword(SecretText(typed(
        "pw",
    ))));
    phone.act(ScreenAction::SaveLineModal);
    let line = &phone.app.lines[0];
    assert!(line.ice_enabled && line.stun_enabled);
    assert_eq!(
        (line.srtp, line.stun_server.as_str()),
        (SrtpMode::Dtls, "stun.example")
    );
    assert_eq!(line.dtls_certificate, DtlsCertificate::Rsa);
    let turn = &line.turn;
    assert!(turn.enabled && turn.has_password);
    assert_eq!(
        (turn.server.as_str(), turn.username.as_str()),
        ("turn.example", "alice")
    );
    assert_eq!(
        (turn.password.as_str(), turn.transport),
        ("pw", TurnTransport::Tls)
    );

    phone.act(ScreenAction::OpenEditLineModal(0));
    phone.act(ScreenAction::ToggleDraftIce);
    phone.act(ScreenAction::SaveLineModal);
    assert!(!phone.app.lines[0].ice_enabled);
}

#[test]
fn do_not_disturb_of_a_line_and_its_codes_are_saved_with_it() {
    let mut phone = Phone::new();
    phone.act(ScreenAction::ToggleDraftDnd);
    phone.act(ScreenAction::OpenNewLineModal);
    phone.act(ScreenAction::ToggleDraftDnd);
    phone.act(ScreenAction::UpdateDraftDndOnCode(typed("*78")));
    phone.act(ScreenAction::UpdateDraftDndOffCode(typed("*79")));
    phone.act(ScreenAction::SetDraftDndAnswer(DndAnswer::Busy));
    phone.act(ScreenAction::SaveLineModal);
    let dnd = &phone.app.lines[0].dnd;
    assert!(dnd.enabled);
    assert_eq!(dnd.answer, DndAnswer::Busy);
    assert_eq!(
        [dnd.code_for(true), dnd.code_for(false)],
        [Some("*78"), Some("*79")]
    );
    assert_eq!(phone.app.lines_in_dnd().count(), 1);
    phone.act(ScreenAction::OpenEditLineModal(0));
    let before = &phone.app.lines[0];
    assert!(
        before.dnd.sync && before.publish_state,
        "the best way first"
    );
    phone.act(ScreenAction::ToggleDraftDndSync);
    phone.act(ScreenAction::ToggleDraftPublishState);
    phone.act(ScreenAction::SaveLineModal);
    let line = &phone.app.lines[0];
    assert!(!line.dnd.sync && !line.publish_state);
    assert_eq!(line.dnd.code_for(true), Some("*78"), "the codes stay");
}

/// Its field is disabled then, so nobody could correct it.
#[test]
fn a_bad_port_of_no_backup_server_does_not_keep_a_line_from_being_saved() {
    let mut phone = Phone::new();
    phone.act(ScreenAction::OpenNewLineModal);
    phone.act(ScreenAction::UpdateDraftBackupServer(typed(
        "backup.example",
    )));
    phone.act(ScreenAction::UpdateDraftBackupPort(typed("99999")));
    let is_valid = |phone: &Phone| phone.screen.line_modal.as_ref().expect("open").is_valid();
    assert!(!is_valid(&phone));
    phone.act(ScreenAction::UpdateDraftBackupServer(typed(" ")));
    assert!(is_valid(&phone));
    phone.act(ScreenAction::SaveLineModal);
    assert_eq!(phone.app.lines[0].backup_port, None);
}

#[test]
fn a_typed_password_never_reaches_a_log() {
    let secret = ScreenAction::UpdateDraftPassword(SecretText(typed("super-secret-value")));
    assert!(!format!("{secret:?}").contains("super-secret-value"));

    let mut phone = Phone::new();
    phone.act(ScreenAction::OpenNewLineModal);
    phone.act(secret);
    assert!(!format!("{:?}", phone.screen.line_modal).contains("super-secret-value"));
    let asked = phone.act(ScreenAction::SaveLineModal);
    assert!(!format!("{asked:?}").contains("super-secret-value"));
}

#[test]
fn the_backup_parts_and_the_days_are_chosen_on_screen() {
    let mut phone = Phone::new();
    assert!(!phone.screen.backup_sel.passwords, "off by default");
    phone.act(ScreenAction::ToggleBackupPasswords);
    phone.act(ScreenAction::ToggleBackupContacts);
    assert!(phone.screen.backup_sel.passwords && !phone.screen.backup_sel.contacts);

    phone.act(ScreenAction::UpdatePruneDaysInput(typed("1a2b3")));
    assert!(
        phone.act(ScreenAction::PruneOldCallsNow).is_empty(),
        "asked"
    );
    let told = phone.act(ScreenAction::ConfirmHistoryDelete);
    assert!(matches!(told.as_slice(), [AppAction::PruneCalls(123)]));
    for nothing in ["", "0"] {
        phone.act(ScreenAction::UpdatePruneDaysInput(typed(nothing)));
        assert!(phone.act(ScreenAction::PruneOldCallsNow).is_empty());
    }
}

#[test]
fn nothing_leaves_the_history_without_a_yes() {
    use app_core::HistoryRetention;

    let mut phone = Phone::new();
    let week = HistoryDelete::Keep(HistoryRetention::Days7);
    for refusal in [
        ScreenAction::CancelHistoryDelete,
        ScreenAction::CloseSettings,
    ] {
        for delete in [HistoryDelete::All, HistoryDelete::OlderThan(1), week] {
            let asked = phone.act(ScreenAction::AskHistoryDelete(delete));
            assert!(asked.is_empty(), "{delete:?}");
            assert_eq!(phone.screen.pending_delete, Some(delete));
            phone.act(refusal.clone());
            let late = phone.act(ScreenAction::ConfirmHistoryDelete);
            assert!(late.is_empty(), "{delete:?} {refusal:?}");
        }
    }
    phone.act(ScreenAction::AskHistoryDelete(week));
    phone.act(ScreenAction::ConfirmHistoryDelete);
    assert_eq!(phone.app.history_retention, HistoryRetention::Days7);

    // A longer period loses nothing, so there is nothing to ask.
    let year = HistoryDelete::Keep(HistoryRetention::Days365);
    phone.act(ScreenAction::AskHistoryDelete(year));
    assert_eq!(phone.app.history_retention, HistoryRetention::Days365);
    assert!(phone.screen.pending_delete.is_none());
}

#[test]
fn the_theme_follows_the_system_only_when_asked_to() {
    let mut phone = Phone::new();
    phone.act(ScreenAction::SystemThemeChanged(false));
    assert!(!phone.view().is_dark());
    phone.app(AppAction::SetTheme(ThemeMode::DarkGlass));
    assert!(phone.view().is_dark());
}

#[test]
fn codecs_of_a_line_move_and_switch_and_stop_at_the_ends() {
    let mut phone = Phone::new();
    phone.act(ScreenAction::OpenNewLineModal);
    let order = |phone: &Phone| -> Vec<Codec> {
        let modal = phone.screen.line_modal.as_ref().expect("open");
        modal.draft.codecs.iter().map(|c| c.codec).collect()
    };
    let [pcma, pcmu, g722, opus] = Codec::ALL;
    phone.act(ScreenAction::RaiseDraftCodec(pcma));
    phone.act(ScreenAction::LowerDraftCodec(opus));
    assert_eq!(order(&phone), Codec::ALL);
    phone.act(ScreenAction::RaiseDraftCodec(opus));
    phone.act(ScreenAction::LowerDraftCodec(pcma));
    assert_eq!(order(&phone), [pcmu, pcma, opus, g722]);

    phone.act(ScreenAction::ToggleDraftCodec(opus));
    let modal = phone.screen.line_modal.as_ref().expect("open");
    let off: Vec<_> = modal.draft.codecs.iter().filter(|c| !c.enabled).collect();
    assert!(matches!(off.as_slice(), [c] if c.codec == opus));
}

#[test]
fn settings_opened_only_for_a_line_close_with_its_editor() {
    let mut phone = Phone::new();
    phone.app.lines = vec![SipLine::new_template(LineId::from_u128(1), 1)];
    for closing in [
        ScreenAction::SaveLineModal,
        ScreenAction::CloseLineModal,
        ScreenAction::SettingsEscapePressed,
    ] {
        phone.act(ScreenAction::SelectNav(NavTab::History));
        phone.act(ScreenAction::ToggleLineMenu);
        phone.act(ScreenAction::OpenEditLineModal(0));
        assert!(phone.screen.settings_open && phone.screen.line_editor_shown());
        assert!(phone.screen.line_modal.is_some() && !phone.screen.line_menu_open);
        phone.act(closing);
        assert_eq!(phone.screen.nav, NavTab::History);
        assert!(!phone.screen.settings_open);
        assert!(phone.screen.line_modal.is_none());
    }
    // In open Settings it goes back to the list of lines.
    phone.act(ScreenAction::OpenSettings);
    phone.act(ScreenAction::OpenEditLineModal(0));
    phone.act(ScreenAction::SaveLineModal);
    assert!(phone.screen.settings_open);
    phone.act(ScreenAction::CloseSettings);

    // Another section keeps the draft, and Settings are open for more than the line from then on.
    phone.act(ScreenAction::OpenEditLineModal(0));
    phone.act(ScreenAction::SelectSettingsTab(SettingsTab::Audio));
    assert!(phone.screen.line_modal.is_some() && !phone.screen.line_editor_shown());
    phone.act(ScreenAction::SelectSettingsTab(SettingsTab::Lines));
    assert!(phone.screen.line_editor_shown());
    phone.act(ScreenAction::SaveLineModal);
    assert!(phone.screen.settings_open);
}

#[test]
fn a_port_that_cannot_exist_keeps_the_editor_open() {
    let mut phone = Phone::new();
    phone.act(ScreenAction::OpenNewLineModal);
    phone.act(ScreenAction::UpdateDraftPort(typed("70000")));
    assert!(phone.act(ScreenAction::SaveLineModal).is_empty());
    assert!(!phone.screen.line_modal.as_ref().expect("open").is_valid());

    phone.act(ScreenAction::SetDraftTransport(Transport::Tls));
    phone.act(ScreenAction::UpdateDraftPort(typed("50a61")));
    phone.act(ScreenAction::UpdateDraftBackupPort(typed("5070")));
    phone.act(ScreenAction::SetDraftTransport(Transport::Udp));
    phone.act(ScreenAction::SaveLineModal);
    let line = &phone.app.lines[0];
    assert_eq!(line.port, None, "5061 was only the usual port of TLS");
    assert_eq!(line.backup_port.map(u16::from), Some(5070));
}

#[test]
fn a_backup_that_changes_who_is_trusted_waits_for_the_user() {
    let mut theirs = AppState::new();
    let selection = BackupSelection::default();
    let read = |state: &AppState| {
        let bundle = state.to_export_bundle(selection);
        ScreenAction::BackupRead(Box::new(PendingImport { bundle, selection }))
    };
    let mut phone = Phone::new();
    assert_eq!(phone.act(read(&theirs)).len(), 1, "nothing to ask");

    theirs.audio_codecs.auto_answer = true;
    for refusal in [ScreenAction::CancelImport, ScreenAction::CloseSettings] {
        assert!(phone.act(read(&theirs)).is_empty());
        assert!(phone.screen.pending_import.is_some());
        phone.act(refusal);
        assert!(phone.screen.pending_import.is_none());
        assert!(phone.act(ScreenAction::ConfirmImport).is_empty());
    }
    assert!(!phone.app.audio_codecs.auto_answer);

    phone.act(read(&theirs));
    phone.act(ScreenAction::ConfirmImport);
    assert!(phone.app.audio_codecs.auto_answer);
    assert!(phone.screen.pending_import.is_none());
}
