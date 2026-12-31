//! What the screen does by itself, what it asks of `app-core`, and how it follows the calls.

mod forms;
mod status;

use std::time::Duration;

use app_core::{
    CallEvent, Codec, DtlsCertificate, LineId, SipEvent, SipLine, SrtpMode, Transport,
    TurnTransport,
};
use sip_core::{CallEnd, CallStatus, CallsState};

use super::*;

/// The screen on top of a real `AppState`, wired the way the shell does it.
struct Phone {
    app: AppState,
    screen: ScreenState,
}

impl Phone {
    fn new() -> Self {
        Self {
            app: AppState::new(),
            screen: ScreenState::new(),
        }
    }

    fn view(&self) -> ViewState<'_> {
        ViewState {
            app: &self.app,
            screen: &self.screen,
        }
    }

    /// Returns what the screen asked of `app-core`, which has already done it.
    fn act(&mut self, action: ScreenAction) -> Vec<AppAction> {
        let asked = self.screen.apply(action, &self.app);
        for action in &asked {
            self.app(action.clone());
        }
        asked
    }

    fn app(&mut self, action: AppAction) {
        let before = CallOnScreen::of(&self.app);
        self.app.apply(action.clone());
        self.screen.follow(&action, before, &self.app);
    }

    fn event(&mut self, call_id: u64, event: CallEvent) {
        self.app(AppAction::SipEvent(SipEvent::Call { call_id, event }));
    }

    /// The engine says that `current` is on screen and the other `ids` are held behind it.
    fn calls(&mut self, current: u64, ids: &[u64]) {
        let calls = ids.iter().map(|&call_id| CallStatus {
            call_id,
            held: call_id != current,
            muted: false,
            recording: false,
            conference: false,
            silenced: false,
            deafened: false,
            organizer: false,
        });
        self.app(AppAction::SipEvent(SipEvent::Calls(CallsState {
            current: Some(current),
            can_join: false,
            calls: calls.collect(),
        })));
    }

    fn ring(&mut self, call_id: u64) {
        self.event(
            call_id,
            CallEvent::Incoming {
                line_id: LineId::from_u128(1),
                number: String::from("102"),
                name: None,
                diverted_from: None,
            },
        );
    }

    fn incoming(&mut self, call_id: u64) {
        self.ring(call_id);
        self.calls(call_id, &[call_id]);
    }

    fn active(&mut self, call_id: u64) {
        self.incoming(call_id);
        self.event(call_id, CallEvent::Answered);
    }

    /// Adds one contact and returns its id.
    fn contact(&mut self, name: &str, number: &str) -> u64 {
        self.app(AppAction::AddContact {
            name: name.to_owned(),
            number: number.to_owned(),
        });
        self.app.contacts[0].id
    }
}

fn typed(text: &str) -> String {
    text.to_owned()
}

#[test]
fn the_dial_field_takes_keys_and_pasted_text() {
    let mut phone = Phone::new();
    phone.act(ScreenAction::DialInputChanged(typed("12")));
    assert_eq!(phone.screen.pressed_key.map(|(c, _)| c), Some('2'));
    phone.act(ScreenAction::DialInputChanged(typed("1")));
    assert_eq!(phone.screen.pressed_key.map(|(c, _)| c), Some('⌫'));
    phone.act(ScreenAction::PressChar('a'));
    phone.act(ScreenAction::PressChar('#'));
    assert_eq!(phone.screen.dial_input, "1a#");
    phone.act(ScreenAction::BackspaceDigit);
    assert_eq!(phone.screen.dial_input, "1a");

    phone.act(ScreenAction::ApplyPastedText(typed("  +370 (600) 00-01 ")));
    assert_eq!(phone.screen.dial_input, "+37060000-01");
    phone.act(ScreenAction::ApplyPastedText(typed("  alice @pbx.local ")));
    assert_eq!(phone.screen.dial_input, "alice@pbx.local");
    phone.act(ScreenAction::ApplyPastedText(typed("   !!!  ")));
    assert_eq!(phone.screen.dial_input, "alice@pbx.local");
    phone.act(ScreenAction::ClearDial);
    assert!(phone.screen.dial_input.is_empty());

    // Nothing usable pasted: no call. A number: a call.
    assert!(
        phone
            .act(ScreenAction::ApplyPasteAndCall(typed("   ")))
            .is_empty()
    );
    phone.act(ScreenAction::ApplyPasteAndCall(typed("100 1")));
    assert!(matches!(
        &phone.app.call_state,
        CallState::Dialing { number, .. } if number == "1001"
    ));
}

#[test]
fn holding_zero_types_a_plus_but_not_during_a_call() {
    let long_ago = || Some(Instant::now() - Duration::from_secs(1));
    let mut phone = Phone::new();
    phone.act(ScreenAction::ZeroKeyDown);
    phone.act(ScreenAction::ZeroKeyUp);
    assert_eq!(phone.screen.dial_input, "0");
    assert!(phone.screen.zero_hold_at.is_none());

    phone.screen.zero_hold_at = long_ago();
    phone.act(ScreenAction::TickAnim);
    assert_eq!(phone.screen.dial_input, "0+");
    phone.screen.pressed_key = long_ago().map(|at| ('0', at));
    phone.act(ScreenAction::TickAnim);
    assert!(phone.screen.pressed_key.is_none());
    assert!(!phone.view().needs_animation_frames());

    phone.active(1);
    phone.screen.dial_input.clear();
    phone.screen.zero_hold_at = long_ago();
    phone.act(ScreenAction::TickAnim);
    assert!(phone.screen.dial_input.is_empty());
}

#[test]
fn a_key_during_a_call_is_a_tone_and_not_a_digit() {
    let mut phone = Phone::new();
    phone.active(1);
    let asked = phone.act(ScreenAction::PressDigit('5'));
    assert!(matches!(asked.as_slice(), [AppAction::SendDtmf('5')]));
    assert_eq!(phone.screen.dtmf_log, "5");
    assert!(phone.screen.dial_input.is_empty());
}

#[test]
fn an_empty_dial_field_starts_no_call() {
    let mut phone = Phone::new();
    phone.screen.dial_input = typed("  ");
    assert!(phone.act(ScreenAction::StartCall).is_empty());
}

#[test]
fn the_dial_field_is_cleared_when_a_call_starts_fails_or_ends() {
    let mut phone = Phone::new();
    phone.act(ScreenAction::SelectNav(NavTab::History));
    phone.screen.dial_input = typed("1002");
    phone.act(ScreenAction::StartCall);
    assert!(phone.screen.dial_input.is_empty(), "cleared at the start");
    assert_eq!(phone.screen.nav, NavTab::Phone);
    phone.app(AppAction::CallStarted(1));
    phone.act(ScreenAction::PressDigit('7'));
    phone.event(1, CallEvent::Ended(CallEnd::Busy));
    assert!(phone.screen.dial_input.is_empty(), "cleared at the end");

    phone.screen.dial_input = typed("1002");
    phone.act(ScreenAction::StartCall);
    phone.app(AppAction::CallStartFailed(typed("no line")));
    assert!(phone.screen.dial_input.is_empty(), "cleared on failure");
}

#[test]
fn an_incoming_call_shows_the_phone_and_keeps_a_half_typed_number() {
    let mut phone = Phone::new();
    phone.act(ScreenAction::SelectNav(NavTab::History));
    phone.screen.dial_input = typed("10");
    phone.incoming(1);
    assert_eq!(phone.screen.nav, NavTab::Phone);
    assert_eq!(phone.screen.dial_input, "10");
    // Answering it does not disturb where the user went meanwhile.
    phone.act(ScreenAction::SelectNav(NavTab::Contacts));
    phone.event(1, CallEvent::Answered);
    assert_eq!(phone.screen.nav, NavTab::Contacts);
}

#[test]
fn another_call_on_screen_starts_with_an_empty_panel() {
    let mut phone = Phone::new();
    phone.active(1);
    phone.act(ScreenAction::PressDigit('5'));
    phone.act(ScreenAction::SetInCallPanel(InCallPanel::Transfer));
    phone.act(ScreenAction::TransferTargetChanged(typed("30")));

    // A call that only waits changes nothing.
    phone.ring(2);
    assert_eq!(phone.screen.in_call_panel, InCallPanel::Transfer);
    assert_eq!(phone.screen.transfer_input, "30");

    phone.calls(2, &[1, 2]);
    assert_eq!(phone.app.call_id, Some(2));
    assert_eq!(phone.screen.in_call_panel, InCallPanel::Actions);
    assert!(phone.screen.transfer_input.is_empty());
    assert!(phone.screen.dtmf_log.is_empty());
}

#[test]
fn adding_a_call_opens_an_empty_dialer() {
    let mut phone = Phone::new();
    phone.active(1);
    phone.act(ScreenAction::SelectNav(NavTab::Contacts));
    phone.app(AppAction::StartAddCall);
    assert_eq!(phone.screen.nav, NavTab::Phone);
    assert!(phone.screen.dial_input.is_empty());
    assert_eq!(phone.app.call_state, CallState::Idle);
}

#[test]
fn a_transfer_closes_its_panel_and_an_empty_target_does_not() {
    let mut phone = Phone::new();
    phone.active(1);
    assert!(!phone.view().is_transferring());
    phone.act(ScreenAction::SetInCallPanel(InCallPanel::Transfer));
    assert!(phone.view().is_transferring());
    phone.app(AppAction::ExecuteTransfer(typed(" ")));
    assert!(phone.view().is_transferring());
    phone.act(ScreenAction::TransferTargetChanged(typed("305")));
    phone.app(AppAction::ExecuteTransfer(typed("305")));
    assert!(!phone.view().is_transferring());
    assert!(phone.screen.transfer_input.is_empty());
}

#[test]
fn settings_open_beside_what_the_phone_shows() {
    let mut phone = Phone::new();
    phone.act(ScreenAction::SelectNav(NavTab::History));
    phone.app(AppAction::SettingsNotice(app_core::Notice::BackupExported));
    phone.act(ScreenAction::OpenSettings);
    assert_eq!(
        phone.app.settings_notice, None,
        "opened without an old notice"
    );
    phone.act(ScreenAction::OpenNewLineModal);
    // Neither the phone nor a call disturbs them, nor what is typed there.
    phone.act(ScreenAction::SelectNav(NavTab::Contacts));
    phone.act(ScreenAction::EscapePressed);
    phone.incoming(1);
    assert!(phone.screen.settings_open && phone.screen.line_editor_shown());
    assert_eq!(phone.screen.nav, NavTab::Phone);

    let asked = phone.act(ScreenAction::CloseSettings);
    assert!(matches!(asked.as_slice(), [AppAction::DismissNotice]));
    assert!(!phone.screen.settings_open && phone.screen.line_modal.is_none());
}

#[test]
fn escape_in_settings_closes_the_line_editor_first() {
    let mut phone = Phone::new();
    phone.act(ScreenAction::OpenSettings);
    phone.act(ScreenAction::OpenNewLineModal);
    phone.act(ScreenAction::SettingsEscapePressed);
    assert!(phone.screen.settings_open && phone.screen.line_modal.is_none());
    phone.act(ScreenAction::SettingsEscapePressed);
    assert!(!phone.screen.settings_open);
}

#[test]
fn a_console_that_gets_its_own_window_leaves_the_main_one() {
    let mut phone = Phone::new();
    phone.app(AppAction::ToggleSeparateConsoleWindow);
    phone.act(ScreenAction::SelectNav(NavTab::Contacts));
    phone.app(AppAction::ToggleSeparateConsoleWindow);
    assert!(phone.app.separate_console_window);
    assert_eq!(phone.screen.nav, NavTab::Phone);
}

#[test]
fn only_one_menu_is_open_and_the_line_menu_closes_when_a_line_is_picked() {
    let mut phone = Phone::new();
    phone.app.lines = vec![SipLine::new_template(LineId::from_u128(1), 1)];
    phone.act(ScreenAction::ToggleLineMenu);
    phone.app(AppAction::ToggleLineEnabled(0));
    assert!(
        phone.screen.line_menu_open,
        "switching a line keeps it open"
    );
    phone.app(AppAction::SelectLine(0));
    assert!(!phone.screen.line_menu_open);

    phone.act(ScreenAction::ToggleLineMenu);
    phone.act(ScreenAction::ToggleAppMenu);
    assert!(phone.screen.app_menu_open && !phone.screen.line_menu_open);
    phone.act(ScreenAction::OpenDialContextMenu);
    assert!(phone.screen.dial_context_menu && !phone.screen.app_menu_open);
    for closing in [
        ScreenAction::PasteToDialer,
        ScreenAction::CopyDialInput,
        ScreenAction::CloseDialContextMenu,
    ] {
        phone.screen.dial_context_menu = true;
        phone.act(closing);
        assert!(!phone.screen.dial_context_menu);
    }
    phone.act(ScreenAction::ToggleAppMenu);
    phone.act(ScreenAction::DismissMenus);
    assert!(!phone.screen.app_menu_open);
}

#[test]
fn escape_closes_one_thing_at_a_time() {
    let mut phone = Phone::new();
    let screen = &mut phone.screen;
    screen.nav = NavTab::Contacts;
    screen.line_menu_open = true;
    screen.app_menu_open = true;
    screen.dial_context_menu = true;
    screen.confirm_delete_contact = Some(1);
    screen.dial_input = typed("123");

    let open = |screen: &ScreenState| {
        [
            screen.confirm_delete_contact.is_some(),
            screen.dial_context_menu,
            screen.app_menu_open,
            screen.line_menu_open,
            screen.nav != NavTab::Phone,
            !screen.dial_input.is_empty(),
        ]
    };
    for closed in 1..=open(&phone.screen).len() {
        assert!(phone.act(ScreenAction::EscapePressed).is_empty());
        let now = open(&phone.screen);
        assert!(now[..closed].iter().all(|open| !open), "{closed}: {now:?}");
        assert!(now[closed..].iter().all(|open| *open), "{closed}: {now:?}");
    }
}

#[test]
fn escape_cancels_a_call_that_is_not_answered_and_no_other() {
    let mut phone = Phone::new();
    phone.active(1);
    phone.act(ScreenAction::SetInCallPanel(InCallPanel::Keypad));
    for _ in 0..2 {
        assert!(phone.act(ScreenAction::EscapePressed).is_empty());
        assert_eq!(phone.screen.in_call_panel, InCallPanel::Actions);
        assert!(matches!(phone.app.call_state, CallState::Active { .. }));
    }

    let mut phone = Phone::new();
    phone.incoming(2);
    let asked = phone.act(ScreenAction::EscapePressed);
    assert!(matches!(asked.as_slice(), [AppAction::HangupCall]));
    assert_eq!(phone.app.call_state, CallState::Idle);
}

#[test]
fn copying_the_support_info_tells_that_it_was_copied() {
    let mut phone = Phone::new();
    phone.act(ScreenAction::OpenSettings);
    phone.act(ScreenAction::SelectSettingsTab(SettingsTab::About));
    let asked = phone.act(ScreenAction::CopySupportInfo);
    let copied = app_core::Notice::SupportInfoCopied;
    assert!(matches!(asked.as_slice(), [AppAction::SettingsNotice(n)] if *n == copied));
}
