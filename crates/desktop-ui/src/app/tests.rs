//! Behavioral tests for the app shell: windows, Escape handling and notices.

use std::collections::HashMap;
use std::time::Duration;

use iced::{Point, keyboard, window};
use sip_core::{CallEvent, CallStatus, CallsState, RegistrationState, SipCommand, SipEvent};

use super::hiding::AppWindows;
use super::{PHONE_WIDTH, Shell, ShellMessage};
use crate::backend::WindowTraits;
use crate::screen::{ConsoleTab, InCallPanel, NavTab, ScreenAction, ScreenState};
use crate::ui::theme::Palette;
use crate::ui::widgets::app_menu;
use crate::ui::widgets::statistics::WINDOW_WIDTH;
use app_core::{AppAction, AppCore, CallState, LineId, LineStatus, SipLine};

pub(super) fn test_shell() -> Shell {
    Shell {
        core: AppCore::new(None).0,
        screen: ScreenState::new(),
        main_id: window::Id::unique(),
        main_width: PHONE_WIDTH,
        blf_id: None,
        incoming_id: None,
        mini_call_id: None,
        settings_id: None,
        statistics_windows: HashMap::new(),
        windows: AppWindows::Shown,
        away: false,
        window_traits: WindowTraits::CURRENT,
        tray_visible: false,
        reopen_console: false,
        focused_window: None,
        monitor_size: None,
        tray: None,
        app_menu: None,
        headset: None,
        cursor_pos: Point::ORIGIN,
        context_menu_pos: Point::ORIGIN,
        sip_events: None,
    }
}

pub(super) fn send_event(shell: &mut Shell, event: SipEvent) {
    let _ = shell.update(ShellMessage::Action(AppAction::SipEvent(event)));
}

pub(super) fn put_incoming(shell: &mut Shell, call_id: u64) {
    send_event(
        shell,
        SipEvent::Call {
            call_id,
            event: CallEvent::Incoming {
                line_id: LineId::from_u128(1),
                number: String::from("102"),
                name: None,
                diverted_from: None,
            },
        },
    );
    send_event(
        shell,
        SipEvent::Calls(CallsState {
            current: Some(call_id),
            can_join: false,
            calls: vec![CallStatus {
                call_id,
                held: false,
                muted: false,
                recording: false,
                conference: false,
                silenced: false,
                deafened: false,
                organizer: false,
            }],
        }),
    );
}

pub(super) fn put_active(shell: &mut Shell, call_id: u64) {
    put_incoming(shell, call_id);
    let _ = shell.update(ShellMessage::Action(AppAction::AcceptCall));
    send_event(
        shell,
        SipEvent::Call {
            call_id,
            event: CallEvent::Answered,
        },
    );
    shell.core.command_log.clear();
}

#[test]
fn escape_during_calls_behaves_safely() {
    // Active call: Escape resets secondary panel and does NOT hang up.
    let mut shell = test_shell();
    put_active(&mut shell, 21);
    shell.screen.in_call_panel = InCallPanel::Keypad;
    let _ = shell.update(ShellMessage::Screen(ScreenAction::EscapePressed));
    assert_eq!(shell.screen.in_call_panel, InCallPanel::Actions);
    assert!(matches!(
        shell.core.state().call_state,
        CallState::Active { .. }
    ));
    assert!(shell.core.command_log.is_empty());

    // Incoming call: Escape rejects the call and sends Reject.
    let mut shell = test_shell();
    put_incoming(&mut shell, 22);
    let _ = shell.update(ShellMessage::Screen(ScreenAction::EscapePressed));
    assert_eq!(shell.core.state().call_state, CallState::Idle);
    assert!(matches!(
        shell.core.command_log.as_slice(),
        [SipCommand::Reject { call_id: 22 }]
    ));
}

#[test]
fn key_events_respect_nav_and_modifiers() {
    let mut shell = test_shell();
    shell.screen.nav = NavTab::Contacts;
    let _ = shell.update(ShellMessage::KeyEvent(keyboard::Event::KeyPressed {
        key: keyboard::Key::Named(keyboard::key::Named::Escape),
        modified_key: keyboard::Key::Named(keyboard::key::Named::Escape),
        physical_key: keyboard::key::Physical::Code(keyboard::key::Code::Escape),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::empty(),
        text: None,
        repeat: false,
    }));
    assert_eq!(shell.screen.nav, NavTab::Phone);

    // Registration event of a failure marks the line offline.
    let mut line = SipLine::new_template(LineId::from_u128(4), 1);
    line.enabled = true;
    shell.core.state_mut().lines = vec![line];
    send_event(
        &mut shell,
        SipEvent::Registration {
            line_id: LineId::from_u128(4),
            state: RegistrationState::Failed {
                reason: String::from("down"),
            },
        },
    );
    assert_eq!(shell.core.state().lines[0].status, LineStatus::Offline);
    assert_eq!(
        shell.core.state().lines[0].registration_error.as_deref(),
        Some("down")
    );

    // Explicit Registration event updates status.
    send_event(
        &mut shell,
        SipEvent::Registration {
            line_id: LineId::from_u128(4),
            state: RegistrationState::Registered,
        },
    );
    assert_eq!(shell.core.state().lines[0].status, LineStatus::Registered);
}

fn linux_shell(tray_visible: bool) -> Shell {
    let mut shell = test_shell();
    shell.window_traits = WindowTraits {
        has_dock: false,
        hides_by_closing: true,
    };
    shell.tray_visible = tray_visible;
    shell
}

fn close_main(shell: &mut Shell) {
    let id = shell.main_id;
    let _ = shell.update(ShellMessage::WindowEvent(id, window::Event::CloseRequested));
}

#[test]
fn without_a_tray_closing_only_minimizes() {
    let mut shell = linux_shell(false);
    let main_id = shell.main_id;
    close_main(&mut shell);
    assert_eq!(shell.windows, AppWindows::Minimized);

    // Wayland cannot report "no longer minimized"; the focus event is the sign.
    let _ = shell.update(ShellMessage::WindowMinimized(main_id, None));
    assert_eq!(shell.windows, AppWindows::Minimized);
    let _ = shell.update(ShellMessage::WindowEvent(main_id, window::Event::Focused));
    assert_eq!(shell.windows, AppWindows::Shown);
    assert_eq!(shell.main_id, main_id, "the same window comes back");
}

#[test]
fn with_a_tray_linux_closes_the_windows_and_opens_new_ones() {
    let mut shell = linux_shell(true);
    let main_id = shell.main_id;
    shell.blf_id = Some(window::Id::unique());
    close_main(&mut shell);
    assert_eq!(shell.windows, AppWindows::Hidden);
    assert_eq!(shell.blf_id, None);

    let _ = shell.update(ShellMessage::ShowAndFocusMain);
    assert_eq!(shell.windows, AppWindows::Shown);
    assert_ne!(shell.main_id, main_id, "a closed window needs a new one");
    assert!(shell.reopen_console, "the console window was open before");
}

#[test]
fn a_lost_tray_brings_the_hidden_window_back_minimized() {
    let mut shell = linux_shell(true);
    let main_id = shell.main_id;
    close_main(&mut shell);

    let _ = shell.update(ShellMessage::TrayVisibilityChecked(None));
    assert_eq!(shell.windows, AppWindows::Hidden, "no answer is not a loss");
    let _ = shell.update(ShellMessage::TrayVisibilityChecked(Some(false)));
    assert_eq!(shell.windows, AppWindows::Minimized);
    assert_ne!(shell.main_id, main_id);
}

#[test]
fn a_call_on_a_minimized_window_shows_the_mini_window() {
    let mut shell = linux_shell(false);
    shell.core.state_mut().call_state = CallState::Dialing {
        number: String::from("102"),
        contact_name: None,
        elapsed_secs: 0,
        ringing: true,
    };
    close_main(&mut shell);
    assert!(shell.mini_call_id.is_some());
    let _ = shell.update(ShellMessage::ShowAndFocusMain);
    assert_eq!(shell.windows, AppWindows::Shown);
    assert!(shell.mini_call_id.is_none());
}

fn act(shell: &mut Shell, action: AppAction) {
    let _ = shell.update(ShellMessage::Action(action));
}

fn statistics_commands(shell: &Shell) -> Vec<Option<Duration>> {
    let every = |command: &SipCommand| match command {
        SipCommand::SetStatistics { every } => Some(*every),
        _ => None,
    };
    shell.core.command_log.iter().filter_map(every).collect()
}

/// Expert mode is on, call 1 runs and the user has pressed the button.
fn shell_with_statistics() -> Shell {
    let mut shell = test_shell();
    // Starts the engine: before that there is nobody to ask.
    act(
        &mut shell,
        AppAction::FileUnreadable(app_core::StoredFile::Config),
    );
    act(&mut shell, AppAction::ToggleExpertMode);
    put_active(&mut shell, 1);
    assert!(shell.statistics_windows.is_empty());
    act(&mut shell, AppAction::ToggleStatistics);
    let _ = shell.update(ShellMessage::OpenStatisticsBeside(None));
    assert!(shell.statistics_windows.contains_key(&1));
    shell
}

pub(super) fn escape_key() -> ShellMessage {
    ShellMessage::KeyEvent(keyboard::Event::KeyPressed {
        key: keyboard::Key::Named(keyboard::key::Named::Escape),
        modified_key: keyboard::Key::Named(keyboard::key::Named::Escape),
        physical_key: keyboard::key::Physical::Code(keyboard::key::Code::Escape),
        location: keyboard::Location::Standard,
        modifiers: keyboard::Modifiers::empty(),
        text: None,
        repeat: false,
    })
}

#[test]
fn the_engine_reports_statistics_only_while_a_window_is_open() {
    let mut shell = shell_with_statistics();
    let second = Some(Duration::from_secs(1));
    assert_eq!(statistics_commands(&shell), [second]);

    // Asking twice for the window opens one.
    let id = shell.statistics_windows[&1];
    let _ = shell.update(ShellMessage::OpenStatisticsBeside(None));
    assert_eq!(shell.statistics_windows[&1], id);

    act(&mut shell, AppAction::ToggleStatistics);
    assert!(shell.statistics_windows.is_empty());
    assert_eq!(statistics_commands(&shell), [second, None]);
}

#[test]
fn the_end_of_a_call_closes_its_statistics_window_and_no_other() {
    let mut shell = shell_with_statistics();
    let status = |call_id, held| CallStatus {
        call_id,
        held,
        muted: false,
        recording: false,
        conference: false,
        silenced: false,
        deafened: false,
        organizer: false,
    };
    let event = |call_id, event| SipEvent::Call { call_id, event };
    let incoming = CallEvent::Incoming {
        line_id: LineId::from_u128(1),
        number: String::from("103"),
        name: None,
        diverted_from: None,
    };
    send_event(&mut shell, event(2, incoming));
    send_event(
        &mut shell,
        SipEvent::Calls(CallsState {
            current: Some(2),
            can_join: false,
            calls: vec![status(1, true), status(2, false)],
        }),
    );
    send_event(&mut shell, event(2, CallEvent::Answered));
    act(&mut shell, AppAction::ToggleStatistics);
    let _ = shell.update(ShellMessage::OpenStatisticsBeside(None));
    let windows = shell.statistics_windows.clone();
    assert_eq!(windows.len(), 2);
    assert_ne!(shell.title(windows[&1]), shell.title(windows[&2]));

    let ended = || CallEvent::Ended(sip_core::CallEnd::RemoteHangup);
    send_event(&mut shell, event(1, ended()));
    assert_eq!(shell.statistics_call(windows[&1]), None);
    assert_eq!(shell.statistics_call(windows[&2]), Some(2));
    assert_eq!(statistics_commands(&shell).len(), 1, "still reporting");
    send_event(&mut shell, event(2, ended()));
    assert!(shell.statistics_windows.is_empty());
    assert_eq!(statistics_commands(&shell).last(), Some(&None));
}

#[test]
fn closing_the_statistics_window_by_its_own_button_stops_the_reports() {
    let mut shell = shell_with_statistics();
    let id = shell.statistics_windows[&1];
    let _ = shell.update(ShellMessage::WindowEvent(id, window::Event::CloseRequested));
    let _ = shell.update(ShellMessage::WindowEvent(id, window::Event::Closed));
    assert!(!shell.core.state().shows_statistics());
    assert!(shell.statistics_windows.is_empty());
    assert_eq!(statistics_commands(&shell).last(), Some(&None));
    assert!(matches!(
        shell.core.state().call_state,
        CallState::Active { .. }
    ));
}

#[test]
fn a_position_that_arrives_after_the_call_ended_opens_nothing() {
    let mut shell = test_shell();
    act(&mut shell, AppAction::ToggleExpertMode);
    put_active(&mut shell, 1);
    act(&mut shell, AppAction::ToggleStatistics);
    act(&mut shell, AppAction::HangupCall);
    let _ = shell.update(ShellMessage::OpenStatisticsBeside(None));
    assert!(shell.statistics_windows.is_empty());
}

#[test]
fn escape_in_the_statistics_window_closes_it_and_not_the_call() {
    let mut shell = shell_with_statistics();
    shell.screen.in_call_panel = InCallPanel::Keypad;
    shell.focused_window = shell.statistics_windows.get(&1).copied();
    let _ = shell.update(escape_key());
    assert!(!shell.core.state().shows_statistics());
    assert_eq!(shell.screen.in_call_panel, InCallPanel::Keypad);
}

#[test]
fn the_statistics_window_goes_where_it_covers_nothing() {
    let mut shell = test_shell();
    shell.monitor_size = Some(iced::Size::new(2560.0, 1440.0));
    let at = |x: f32| Point::new(x, 50.0);
    assert!(
        shell
            .place_beside(at(1200.0), WINDOW_WIDTH)
            .is_some_and(|p| p.x < 100.0)
    );
    assert!(
        shell
            .place_beside(at(100.0), WINDOW_WIDTH)
            .is_some_and(|p| p.x > 540.0)
    );
    shell.blf_id = Some(window::Id::unique());
    assert!(
        shell
            .place_beside(at(100.0), WINDOW_WIDTH)
            .is_some_and(|p| p.x > 994.0)
    );
    shell.monitor_size = Some(iced::Size::new(1440.0, 900.0));
    assert_eq!(shell.place_beside(at(500.0), WINDOW_WIDTH), None);
}

#[test]
fn a_key_pressed_during_a_call_reaches_the_engine_as_a_tone() {
    let mut shell = test_shell();
    put_active(&mut shell, 4);
    let _ = shell.update(ShellMessage::Screen(ScreenAction::PressDigit('9')));
    assert!(matches!(
        shell.core.command_log.as_slice(),
        [SipCommand::SendDtmf {
            call_id: 4,
            digit: '9'
        }]
    ));
}

/// Clicks an item of the in-app menu and runs what it asks for.
fn pick_in_menu(shell: &mut Shell, label: &str) {
    let _ = shell.update(ShellMessage::Screen(ScreenAction::ToggleAppMenu));
    let asked: Vec<ScreenAction> = {
        let app = shell.core.state();
        let palette = Palette::from_config(false, app.accent, app.surface_opacity);
        let mut menu = iced_test::simulator(app_menu::popover(shell.view_state(), palette));
        menu.click(label).expect("the item is in the menu");
        menu.into_messages().collect()
    };
    assert_eq!(asked.len(), 1);
    for action in asked {
        let _ = shell.update(ShellMessage::Screen(action));
    }
    assert!(!shell.screen.app_menu_open, "a pick closes the menu");
}

#[test]
fn the_menu_shows_contacts_where_the_dock_does() {
    let items = [
        ("Contacts", NavTab::Contacts, ConsoleTab::Contacts),
        ("History", NavTab::History, ConsoleTab::History),
        ("Parking", NavTab::Parking, ConsoleTab::Parking),
    ];
    for (label, nav, tab) in items {
        let mut shell = test_shell();
        shell.core.state_mut().separate_console_window = false;
        pick_in_menu(&mut shell, label);
        assert_eq!(shell.screen.nav, nav);

        let mut shell = test_shell();
        shell.core.state_mut().separate_console_window = true;
        pick_in_menu(&mut shell, label);
        assert_eq!(shell.screen.nav, NavTab::Phone, "the phone stays");
        assert_eq!(shell.screen.console_tab, tab);
    }
}

#[test]
fn the_windows_of_the_app_go_and_come_together() {
    let mut shell = test_shell();
    let _ = shell.update(ShellMessage::Screen(ScreenAction::OpenSettings));
    let _ = shell.update(ShellMessage::OpenSettingsBeside(None));
    let settings = shell.settings_id.expect("an open window");
    assert_eq!(shell.app_windows().count(), 2);

    // The focus moves from one window to the other: the app was never left.
    let main = shell.main_id;
    let unfocused = ShellMessage::WindowEvent(settings, window::Event::Unfocused);
    let focused = ShellMessage::WindowEvent(main, window::Event::Focused);
    let _ = shell.update(unfocused.clone());
    let _ = shell.update(focused.clone());
    let _ = shell.update(ShellMessage::CheckAway);
    assert!(!shell.away);

    let _ = shell.update(ShellMessage::WindowEvent(main, window::Event::Unfocused));
    let _ = shell.update(ShellMessage::CheckAway);
    assert!(shell.away);
    let _ = shell.update(focused);
    assert!(!shell.away, "the windows were raised");

    // Minimizing any window puts all of them away.
    let _ = shell.update(ShellMessage::WindowMinimized(settings, Some(true)));
    assert_ne!(shell.windows, AppWindows::Shown);
    assert!(shell.settings_id.is_none() && shell.screen.settings_open);
}

#[test]
fn quitting_is_asked_first_and_escape_says_no() {
    let mut shell = test_shell();
    let _ = shell.update(ShellMessage::Screen(ScreenAction::AskQuit));
    assert!(shell.screen.asking_quit);
    let _ = shell.update(ShellMessage::Screen(ScreenAction::CancelQuit));
    assert!(!shell.screen.asking_quit);
}
