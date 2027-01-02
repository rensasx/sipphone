//! Application shell: multi-window lifecycle, OS subscriptions, and root view.

use std::collections::HashMap;
use std::time::Duration;

use iced::widget::container;
use iced::{
    Color, Element, Event, Length, Point, Size, Subscription, Task, Theme, event, keyboard, mouse,
    system, time, window,
};
use windows::{is_mode_dark, native_window_settings, phone_view};

mod actions;
mod calls;
mod events;
mod floating;
mod headset;
mod hiding;
mod keys;
mod settings;
mod sip;
mod statistics;
mod tasks;
#[cfg(test)]
mod tests;
mod windows;

use crate::backend::wake::woken;
use crate::backend::{
    AppMenu, AppTray, HAS_NATIVE_DIAL_MENU, Headset, THEME_CHECK_INTERVAL, WATCHES_TRAY,
    WindowTraits,
};
use crate::screen::{ScreenAction, ScreenState, ViewState};
use crate::ui::i18n;
use crate::ui::keys as ui_keys;
use crate::ui::theme::Palette;
use crate::ui::widgets::WINDOW_HEIGHT;
use crate::ui::{theme, widgets};
use app_core::{AppAction, AppCore, ThemeMode};
use hiding::AppWindows;
use sip::SipEvents;
use tasks::{detect_system_theme_task, run_jobs};

/// How often a change of the contacts file is looked for, while there is a window to show it in.
const CONTACTS_CHECK_INTERVAL: Duration = Duration::from_secs(5);
/// How often the windows are asked whether they were minimized; no event tells it.
const MINIMIZED_CHECK_INTERVAL: Duration = Duration::from_secs(3);
/// When they are asked after one lost the focus, as a minimized one does. By then the OS has
/// finished moving it.
const MINIMIZED_CHECK_DELAY: Duration = Duration::from_secs(1);
/// Longer than the focus takes from one window of the app to another.
const AWAY_CHECK_DELAY: Duration = Duration::from_millis(200);

const PHONE_WIDTH: f32 = 440.0;
const CONSOLE_WIDTH: f32 = 440.0;
const WINDOW_GAP_PX: f32 = 14.0;
/// How often to ask a desktop that may have no tray whether it shows one.
const TRAY_CHECK_INTERVAL: Duration = Duration::from_secs(3);

pub fn run() -> iced::Result {
    iced::daemon(Shell::new, Shell::update, Shell::view)
        .title(Shell::title)
        .theme(Shell::theme)
        .style(Shell::style)
        .subscription(Shell::subscription)
        .run()
}

struct Shell {
    core: AppCore,
    /// Menus, tabs, forms and typed text.
    screen: ScreenState,
    main_id: window::Id,
    main_width: f32,
    blf_id: Option<window::Id>,
    incoming_id: Option<window::Id>,
    mini_call_id: Option<window::Id>,
    settings_id: Option<window::Id>,
    /// The open statistics windows by call.
    statistics_windows: HashMap<u64, window::Id>,
    windows: AppWindows,
    window_traits: WindowTraits,
    /// Our tray icon exists and the desktop shows it.
    tray_visible: bool,
    /// The console window was open when the windows were put away by closing them.
    reopen_console: bool,
    focused_window: Option<window::Id>,
    /// The focus is in another program.
    away: bool,
    monitor_size: Option<Size>,
    tray: Option<AppTray>,
    app_menu: Option<AppMenu>,
    headset: Option<Headset>,
    cursor_pos: Point,
    context_menu_pos: Point,
    /// Present once the engine runs; the subscription drains its event receiver.
    sip_events: Option<SipEvents>,
}

#[derive(Debug, Clone)]
enum ShellMessage {
    /// From a view, a key or a menu.
    Screen(ScreenAction),
    Action(AppAction),
    /// What a background job answered with.
    Actions(Vec<AppAction>),
    MainOpened(window::Id),
    BlfOpened(window::Id),
    IncomingOpened(window::Id),
    MiniCallOpened(window::Id),
    MonitorSize(Option<Size>),
    WindowMinimized(window::Id, Option<bool>),
    AcceptIncomingAndShow,
    ShowAndFocusMain,
    OpenBlfAt(Option<Point>, Option<Size>),
    /// Carries the position of the main window, as the next one does.
    OpenSettingsBeside(Option<Point>),
    OpenStatisticsBeside(Option<Point>),
    WindowEvent(window::Id, window::Event),
    KeyEvent(keyboard::Event),
    CursorMoved(Point),
    /// The OS has left something to be taken (`backend::wake`).
    OsRequest,
    CheckMinimized,
    CheckAway,
    CheckTray,
    TrayVisibilityChecked(Option<bool>),
    /// The SIP engine finished unregistering; the app may exit.
    Quit,
    CheckSystemTheme,
}

impl Shell {
    fn new() -> (Self, Task<ShellMessage>) {
        // The settings are read first: the first window already looks and behaves as chosen.
        let (core, jobs) = AppCore::new(app_core::default_data_dir());
        let win_settings = native_window_settings(
            Size::new(PHONE_WIDTH, WINDOW_HEIGHT),
            window::Position::Centered,
            core.state().always_on_top,
        );
        let (main_id, open_task) = window::open(win_settings);

        (
            Self {
                core,
                screen: ScreenState::new(),
                main_id,
                main_width: PHONE_WIDTH,
                blf_id: None,
                incoming_id: None,
                mini_call_id: None,
                settings_id: None,
                statistics_windows: HashMap::new(),
                windows: AppWindows::Shown,
                window_traits: WindowTraits::CURRENT,
                tray_visible: false,
                reopen_console: false,
                focused_window: Some(main_id),
                away: false,
                monitor_size: None,
                tray: None,
                app_menu: None,
                headset: headset::start_headset(),
                cursor_pos: Point::new(120.0, 260.0),
                context_menu_pos: Point::new(120.0, 260.0),
                sip_events: None,
            },
            Task::batch([
                open_task.map(ShellMessage::MainOpened),
                run_jobs(jobs),
                detect_system_theme_task(),
                Task::perform(crate::backend::quit_signal(), |()| {
                    ShellMessage::Screen(ScreenAction::QuitApp)
                }),
            ]),
        )
    }

    /// What the views draw from.
    fn view_state(&self) -> ViewState<'_> {
        ViewState {
            app: self.core.state(),
            screen: &self.screen,
        }
    }

    fn title(&self, id: window::Id) -> String {
        if Some(id) == self.incoming_id {
            format!(
                "{} — {}",
                i18n::APP_NAME,
                i18n::strings(self.core.state().language).incoming_call_label
            )
        } else if Some(id) == self.mini_call_id {
            format!(
                "{} — {}",
                i18n::APP_NAME,
                i18n::strings(self.core.state().language).active_call_label
            )
        } else if let Some(call_id) = self.statistics_call(id) {
            format!(
                "{} — {} · {}",
                i18n::APP_NAME,
                i18n::strings(self.core.state().language).statistics.title,
                self.core.state().call_party(call_id).unwrap_or_default()
            )
        } else if Some(id) == self.settings_id {
            format!(
                "{} — {}",
                i18n::APP_NAME,
                i18n::strings(self.core.state().language).settings_title
            )
        } else if Some(id) == self.blf_id {
            format!("{} — Console", i18n::APP_NAME)
        } else if let Some(line) = self.core.state().current_line() {
            format!("{} — {} ({})", i18n::APP_NAME, line.label, line.extension)
        } else {
            String::from(i18n::APP_NAME)
        }
    }

    fn theme(&self, _id: window::Id) -> Theme {
        theme::iced_theme(self.view_state().is_dark())
    }

    fn style(&self, _theme: &Theme) -> iced::theme::Style {
        let p = Palette::from_config(
            self.view_state().is_dark(),
            self.core.state().accent,
            self.core.state().surface_opacity,
        );
        iced::theme::Style {
            background_color: Color::TRANSPARENT,
            text_color: p.text_primary,
        }
    }

    fn subscription(&self) -> Subscription<ShellMessage> {
        let win_sub = window::events().map(|(id, event)| ShellMessage::WindowEvent(id, event));
        let key_sub = keyboard::listen().map(ShellMessage::KeyEvent);
        let os_sub = Subscription::run(os_requests);
        let sys_theme_sub = system::theme_changes()
            .map(|mode| ShellMessage::Screen(ScreenAction::SystemThemeChanged(is_mode_dark(mode))));

        let mut subs = vec![
            win_sub,
            key_sub,
            os_sub,
            sys_theme_sub,
            self.sip_events
                .as_ref()
                .map_or_else(Subscription::none, SipEvents::subscription),
        ];

        if !HAS_NATIVE_DIAL_MENU {
            // The menu drawn by the app opens where the mouse is.
            subs.push(event::listen_with(|ev, _, _| match ev {
                Event::Mouse(mouse::Event::CursorMoved { position }) => {
                    Some(ShellMessage::CursorMoved(position))
                }
                _ => None,
            }));
        }

        if self.windows == AppWindows::Shown {
            subs.push(
                time::every(CONTACTS_CHECK_INTERVAL)
                    .map(|_| ShellMessage::Action(AppAction::CheckContactsFile)),
            );
        }

        if self.may_be_minimized() {
            subs.push(time::every(MINIMIZED_CHECK_INTERVAL).map(|_| ShellMessage::CheckMinimized));
        }

        if let Some(interval) = THEME_CHECK_INTERVAL
            && self.core.state().theme_mode == ThemeMode::System
        {
            subs.push(time::every(interval).map(|_| ShellMessage::CheckSystemTheme));
        }

        if WATCHES_TRAY {
            subs.push(time::every(TRAY_CHECK_INTERVAL).map(|_| ShellMessage::CheckTray));
        }

        if self.view_state().needs_animation_frames() {
            subs.push(window::frames().map(|_| ShellMessage::Screen(ScreenAction::TickAnim)));
        }

        subs.push(self.ring_subscription());
        subs.push(self.device_watch_subscription());
        subs.push(self.clock_subscription());

        Subscription::batch(subs)
    }

    fn view(&self, id: window::Id) -> Element<'_, ShellMessage> {
        let p = Palette::from_config(
            self.view_state().is_dark(),
            self.core.state().accent,
            self.core.state().surface_opacity,
        );
        if Some(id) == self.incoming_id {
            return widgets::in_call::floating::incoming_popup_view(
                self.view_state(),
                p,
                ShellMessage::AcceptIncomingAndShow,
                ShellMessage::Action(AppAction::HangupCall),
                ShellMessage::ShowAndFocusMain,
            );
        }
        if Some(id) == self.mini_call_id {
            return widgets::in_call::floating::mini_call_view(
                self.view_state(),
                p,
                ShellMessage::Action(AppAction::ToggleMute),
                ShellMessage::Action(AppAction::ToggleHold),
                ShellMessage::Action(AppAction::ToggleRecording),
                ShellMessage::Action(AppAction::HangupCall),
                ShellMessage::ShowAndFocusMain,
            );
        }
        let inner = if Some(id) == self.blf_id {
            widgets::console::view(self.view_state(), p).map(ShellMessage::Screen)
        } else if Some(id) == self.settings_id {
            widgets::settings::window_view(self.view_state(), p).map(ShellMessage::Screen)
        } else if let Some(call_id) = self.statistics_call(id) {
            widgets::statistics::view(self.view_state(), call_id, p).map(ShellMessage::Screen)
        } else {
            let phone = phone_view(
                self.view_state(),
                p,
                self.blf_id.is_some(),
                self.context_menu_pos,
            );
            widgets::quit_question::over(phone, self.view_state(), p).map(ShellMessage::Screen)
        };
        // Where the keys were pressed.
        container(ui_keys::root(id, inner))
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| container::Style {
                background: Some(p.window_bg.into()),
                ..Default::default()
            })
            .into()
    }
}

/// One message whenever the OS has left something for the app.
fn os_requests() -> impl iced::futures::Stream<Item = ShellMessage> {
    iced::futures::stream::unfold((), |()| async {
        woken().await;
        Some((ShellMessage::OsRequest, ()))
    })
}
