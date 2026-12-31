use super::*;
use crate::models::{BackupSelection, Contact, ExportBundle, StoredFile};
use crate::runtime::tests::phone;
use sip_core::{LineStatus, Reach, SipLine};

pub(super) fn line(id: LineId, domain: &str, status: LineStatus) -> SipLine {
    SipLine {
        id,
        enabled: true,
        domain: domain.into(),
        sip_server: domain.into(),
        status,
        ..SipLine::new_template(id, 1)
    }
}

pub(super) fn contact(number: &str, blf: bool) -> Contact {
    Contact {
        id: 1,
        name: String::new(),
        role: String::new(),
        number: number.into(),
        favorite: false,
        rings_in_dnd: false,
        locked: false,
        blf_subscribe: blf,
        presence: Default::default(),
        presence_since: None,
        blf_note: None,
        reach: Reach::default(),
        status: None,
        own: None,
        from_pbx: false,
        listed: false,
    }
}

/// The settings of a backup hold at once, not only after the next start.
#[test]
fn an_import_tells_the_engine_the_settings_it_brought() {
    let mut theirs = AppCore::new(None).0;
    drop(theirs.handle(AppAction::ToggleCallWaiting));
    drop(theirs.handle(AppAction::SetMediaTimeout(77)));
    drop(theirs.handle(AppAction::ToggleNoiseSuppression));
    let settings = theirs.state.to_persisted().prefs;

    let mut core = phone();
    core.command_log.clear();
    drop(core.handle(AppAction::BundleImported {
        bundle: Box::new(ExportBundle {
            settings: Some(settings),
            ..ExportBundle::default()
        }),
        selection: BackupSelection::default(),
    }));
    let told = &core.command_log;
    assert!(
        matches!(
            told[..],
            [
                SipCommand::SetCallWaiting { enabled: false },
                SipCommand::SetCallTimers { media_timeout_secs: 77, .. },
                SipCommand::SetAudioTuning(tuning),
            ] if tuning.noise_suppression
        ),
        "{told:?}"
    );
}

#[test]
fn nothing_is_said_before_the_engine_runs_and_everything_when_it_does() {
    let mut core = AppCore::new(None).0;
    drop(core.handle(AppAction::ToggleCallWaiting));
    drop(core.handle(AppAction::ToggleAutoAnswer));
    assert!(core.command_log.is_empty(), "{:?}", core.command_log);
    drop(core.handle(AppAction::FileUnreadable(StoredFile::Config)));
    let said = |wanted: fn(&SipCommand) -> bool| core.command_log.iter().any(wanted);
    assert!(said(|c| matches!(
        c,
        SipCommand::SetCallWaiting { enabled: false }
    )));
    assert!(said(|c| matches!(
        c,
        SipCommand::SetAutoAnswer { audio: Some(_) }
    )));
}

fn registration(state: RegistrationState) -> AppAction {
    AppAction::SipEvent(SipEvent::Registration {
        line_id: LineId::from_u128(1),
        state,
    })
}

/// The PBX keeps the subscriptions while the line moves to another network. To end them the engine
/// would need the connection that is gone.
#[test]
fn lamps_stay_while_the_line_registers_again() {
    let mut core = phone();
    let mut selected = line(LineId::from_u128(1), "127.0.0.1", LineStatus::Connecting);
    selected.extension_list = String::new();
    core.state.lines = vec![selected];
    core.state.contacts = vec![contact("1001@127.0.0.1", true)];
    drop(core.handle(registration(RegistrationState::Registered)));
    let told = core.told.clone().expect("the engine runs");
    assert!(told.lamps().is_some() && told.lists().is_some());

    let failed = RegistrationState::Failed {
        reason: String::from("no network"),
    };
    core.state.contacts[0].presence = sip_core::Presence::Busy;
    for (state, shown) in [
        (RegistrationState::Registering, sip_core::Presence::Busy),
        (failed, sip_core::Presence::Unknown),
        (RegistrationState::Registering, sip_core::Presence::Unknown),
        (RegistrationState::Registered, sip_core::Presence::Unknown),
    ] {
        drop(core.handle(registration(state)));
        assert_eq!(core.told.as_ref(), Some(&told));
        assert_eq!(core.state.contacts[0].presence, shown);
    }

    // New settings may mean another PBX, so those subscriptions end.
    core.register_sip_line(core.state.lines[0].id);
    drop(core.handle(registration(RegistrationState::Registering)));
    let told = core.told.as_ref().expect("the engine runs");
    assert!(told.lamps().is_none() && told.lists().is_none());
}

/// Line 1 is selected and registered, and the lamp of 1001 at its PBX is lit.
fn watching_phone() -> AppCore {
    let mut core = phone();
    let mut selected = line(LineId::from_u128(1), "127.0.0.1", LineStatus::Connecting);
    selected.extension_list = String::new();
    core.state.lines = vec![selected];
    core.state.contacts = vec![contact("1001@127.0.0.1", true)];
    drop(core.handle(registration(RegistrationState::Registered)));
    core.state.contacts[0].presence = sip_core::Presence::Busy;
    core
}

#[test]
fn a_new_contact_leaves_the_other_lamps_lit() {
    let mut core = watching_phone();
    core.state.contacts.push(contact("1002@127.0.0.1", true));
    drop(core.handle(AppAction::DismissNotice));
    let told = core.told.as_ref().and_then(Wanted::lamps);
    assert_eq!(told.map(|(_, lamps)| lamps.len()), Some(2));
    assert_eq!(core.state.contacts[0].presence, sip_core::Presence::Busy);
}

#[test]
fn a_lamp_nobody_tells_about_any_more_goes_out() {
    let mut core = watching_phone();
    drop(core.handle(AppAction::ToggleShowBlf));
    assert_eq!(core.state.contacts[0].presence, sip_core::Presence::Unknown);
}

/// The backup may hold the same line with another PBX in it.
#[test]
fn an_imported_line_is_watched_only_when_it_is_registered_again() {
    let mut core = watching_phone();
    let lines = Some(core.state.lines.clone());
    drop(core.handle(AppAction::BundleImported {
        bundle: Box::new(ExportBundle {
            lines,
            ..ExportBundle::default()
        }),
        selection: BackupSelection::default(),
    }));
    assert_eq!(core.state.lines[0].id, LineId::from_u128(1));
    assert_ne!(core.state.lines[0].status, LineStatus::Registered);
    assert!(core.watching.is_none(), "until it is registered");
}
