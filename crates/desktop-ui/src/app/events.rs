//! Shell event loop (`update`), window/keyboard/tray events, and native dial context menu.

use iced::{Point, Size, Task, window};

use super::actions::ShellSettings;
use super::hiding::AppWindows;
use super::sip::SipEvents;
use super::tasks::{check_tray_task, detect_system_theme_task, run_jobs};
use super::windows::native_window_settings;
use super::{CONSOLE_WIDTH, Shell, ShellMessage, WINDOW_GAP_PX};
use crate::backend::wake::wake;
use crate::backend::{
    AppTray, DialMenuLabels, DialMenuLine, HAS_NATIVE_DIAL_MENU, TrayAction, TrayLineItem,
    WATCHES_TRAY, elevate_floating_window, install_app_handlers, set_dock_icon,
    show_native_dial_menu, take_dock_reopen_requested, take_quit_asked, take_quit_requested,
    take_show_requested, take_theme_changed, watch_os_theme,
};
use crate::screen::{CallOnScreen, ScreenAction};
use crate::ui::i18n;
use crate::ui::widgets::WINDOW_HEIGHT;
use app_core::{AppAction, ThemeMode};

impl Shell {
    pub(super) fn update(&mut self, message: ShellMessage) -> Task<ShellMessage> {
        match message {
            ShellMessage::MainOpened(id) => {
                self.main_id = id;
                self.focused_window = Some(id);
                set_dock_icon();
                install_app_handlers();
                watch_os_theme();
                self.refresh_app_menu();
                if self.tray.is_none() {
                    let (summary, items) = self.tray_menu_snapshot();
                    match AppTray::init(&summary, self.core.state().dnd, &items) {
                        Ok(tray) => {
                            self.tray = Some(tray);
                            self.tray_visible = !WATCHES_TRAY;
                        }
                        Err(err) => tracing::warn!(%err, "failed to initialize tray icon"),
                    }
                }
                let tray_task = if WATCHES_TRAY {
                    check_tray_task()
                } else {
                    Task::none()
                };
                Task::batch([
                    window::monitor_size(id).map(ShellMessage::MonitorSize),
                    self.finish_reopening_task(),
                    self.sync_settings(),
                    tray_task,
                ])
            }
            ShellMessage::BlfOpened(id) => {
                self.blf_id = Some(id);
                Task::none()
            }
            ShellMessage::IncomingOpened(id) => {
                self.incoming_id = Some(id);
                elevate_floating_window_task(id)
            }
            ShellMessage::MiniCallOpened(id) => {
                self.mini_call_id = Some(id);
                elevate_floating_window_task(id)
            }
            ShellMessage::MonitorSize(size) => {
                self.monitor_size = size;
                Task::none()
            }
            ShellMessage::WindowMinimized(id, minimized) => self.window_minimized(id, minimized),
            ShellMessage::CheckTray => check_tray_task(),
            ShellMessage::TrayVisibilityChecked(visible) => self.tray_visibility_checked(visible),
            ShellMessage::AcceptIncomingAndShow => {
                let accept_task = self.update(ShellMessage::Action(AppAction::AcceptCall));
                let restore_task = self.restore_all_windows_task();
                Task::batch([accept_task, restore_task])
            }
            ShellMessage::ShowAndFocusMain => self.restore_all_windows_task(),
            ShellMessage::OpenBlfAt(pos, size) => self.open_console_window(pos, size),
            ShellMessage::OpenSettingsBeside(main) => self.open_settings_window(main),
            ShellMessage::OpenStatisticsBeside(main) => self.open_statistics_windows(main),
            ShellMessage::WindowEvent(id, event) => self.handle_window_event(id, event),
            ShellMessage::KeyEvent(event) => self.handle_key_event(event),
            ShellMessage::CursorMoved(pos) => {
                self.cursor_pos = pos;
                Task::none()
            }
            ShellMessage::OsRequest => self.take_os_requests(),
            ShellMessage::CheckMinimized => self.check_minimized_task(),
            ShellMessage::CheckAway => {
                self.check_away();
                Task::none()
            }
            ShellMessage::Quit => iced::exit(),
            ShellMessage::CheckSystemTheme => detect_system_theme_task(),
            ShellMessage::Actions(actions) => Task::batch(
                actions
                    .into_iter()
                    .map(|action| self.dispatch(action))
                    .collect::<Vec<_>>(),
            ),
            ShellMessage::Action(action) => self.dispatch(action),
            ShellMessage::Screen(action) => self.dispatch_screen(action),
        }
    }

    /// Changes the screen, then does what that asks of `app-core` and of the shell.
    pub(super) fn dispatch_screen(&mut self, action: ScreenAction) -> Task<ShellMessage> {
        if matches!(action, ScreenAction::OpenDialContextMenu) {
            if HAS_NATIVE_DIAL_MENU {
                return self.open_native_dial_menu();
            }
            self.context_menu_pos = self.cursor_pos;
        }
        let asked = self.screen.apply(action.clone(), self.core.state());
        let mut tasks: Vec<_> = asked.into_iter().map(|a| self.dispatch(a)).collect();
        tasks.push(self.follow_screen_action(&action));
        tasks.push(self.sync_settings());
        Task::batch(tasks)
    }

    /// Hands an action to `app-core`, then lets the screen, the windows and the menus follow.
    pub(super) fn dispatch(&mut self, action: AppAction) -> Task<ShellMessage> {
        let before = CallOnScreen::of(self.core.state());
        let dnd_before = self.core.state().dnd;
        let settings_before = ShellSettings::of(self.core.state());
        let jobs = self.core.handle(action.clone());
        self.screen.follow(&action, before, self.core.state());
        if let Some(events) = self.core.take_events() {
            self.sip_events = Some(SipEvents::new(events));
        }
        let own_task = self.follow_settings(settings_before);
        self.sync_headset();
        if matches!(
            action,
            AppAction::LinesLoaded(_)
                | AppAction::ToggleLineEnabled(_)
                | AppAction::SaveLine { .. }
                | AppAction::DeleteLine(_)
                | AppAction::SelectLine(_)
        ) || self.core.state().dnd != dnd_before
        {
            self.refresh_tray_menu();
        }
        Task::batch([
            run_jobs(jobs),
            own_task,
            self.sync_floating_windows(),
            self.sync_statistics(),
        ])
    }

    /// Opens the console window next to the main one, wherever that is now.
    pub(super) fn open_console_beside_main_task(&self) -> Task<ShellMessage> {
        let main_id = self.main_id;
        window::position(main_id).then(move |pos| {
            window::size(main_id).map(move |size| ShellMessage::OpenBlfAt(pos, Some(size)))
        })
    }

    fn open_console_window(
        &mut self,
        pos: Option<Point>,
        size: Option<Size>,
    ) -> Task<ShellMessage> {
        if self.blf_id.is_some() {
            return Task::none();
        }
        let position = match (pos, size) {
            (Some(p), Some(s)) => {
                window::Position::Specific(Point::new(p.x + s.width + WINDOW_GAP_PX, p.y))
            }
            _ => window::Position::Default,
        };
        let on_top = self.core.state().always_on_top;
        let blf_settings =
            native_window_settings(Size::new(CONSOLE_WIDTH, WINDOW_HEIGHT), position, on_top);
        let (blf_id, open_task) = window::open(blf_settings);
        self.blf_id = Some(blf_id);
        open_task.map(ShellMessage::BlfOpened)
    }

    fn close_requested(&mut self, id: window::Id) -> Task<ShellMessage> {
        if id == self.main_id {
            if cfg!(any(target_os = "android", target_os = "ios")) {
                self.quit_task()
            } else {
                self.put_windows_away_task()
            }
        } else if Some(id) == self.blf_id {
            self.blf_id = None;
            window::close(id)
        } else if Some(id) == self.incoming_id {
            self.incoming_id = None;
            window::close(id)
        } else if Some(id) == self.mini_call_id {
            self.mini_call_id = None;
            window::close(id)
        } else if Some(id) == self.settings_id {
            self.dispatch_screen(ScreenAction::CloseSettings)
        } else if let Some(call_id) = self.statistics_call(id) {
            self.update(ShellMessage::Action(AppAction::CloseStatistics(call_id)))
        } else {
            Task::none()
        }
    }

    fn window_closed(&mut self, id: window::Id) -> Task<ShellMessage> {
        if Some(id) == self.blf_id {
            self.blf_id = None;
            Task::none()
        } else if Some(id) == self.incoming_id {
            self.incoming_id = None;
            Task::none()
        } else if Some(id) == self.mini_call_id {
            self.mini_call_id = None;
            Task::none()
        } else if Some(id) == self.settings_id {
            self.settings_id = None;
            self.dispatch_screen(ScreenAction::CloseSettings)
        } else if let Some(call_id) = self.statistics_call(id) {
            self.statistics_windows.remove(&call_id);
            self.update(ShellMessage::Action(AppAction::CloseStatistics(call_id)))
        } else if id == self.main_id && self.windows != AppWindows::Hidden {
            self.quit_task()
        } else {
            Task::none()
        }
    }

    fn handle_window_event(&mut self, id: window::Id, event: window::Event) -> Task<ShellMessage> {
        match event {
            window::Event::CloseRequested => self.close_requested(id),
            window::Event::Closed => self.window_closed(id),
            window::Event::Resized(size) if id == self.main_id => {
                self.main_width = size.width;
                Task::none()
            }
            window::Event::Moved(pos) if id == self.main_id => {
                if self.core.state().dock_console
                    && let Some(blf_id) = self.blf_id
                {
                    return window::move_to(
                        blf_id,
                        Point::new(pos.x + self.main_width + WINDOW_GAP_PX, pos.y),
                    );
                }
                Task::none()
            }
            window::Event::Focused => {
                self.focused_window = Some(id);
                let raise_task = self.raise_windows_task(id);
                let floating_task = if id == self.main_id || Some(id) == self.blf_id {
                    self.window_is_back()
                } else {
                    self.sync_floating_windows()
                };
                if self.core.state().theme_mode == ThemeMode::System {
                    Task::batch([detect_system_theme_task(), raise_task, floating_task])
                } else {
                    Task::batch([raise_task, floating_task])
                }
            }
            window::Event::Unfocused => {
                if self.focused_window == Some(id) {
                    self.focused_window = None;
                }
                Task::batch([
                    self.check_away_soon_task(),
                    self.check_minimized_soon_task(),
                ])
            }
            _ => Task::none(),
        }
    }

    /// Takes what the OS has left for the app: a button of the headset, a tray menu item, a
    /// click on the Dock, a quit request or another appearance.
    fn take_os_requests(&mut self) -> Task<ShellMessage> {
        // The installer has asked the user already.
        if take_quit_asked() {
            return self.quit_task();
        }
        let mut tasks = vec![self.take_headset_buttons()];
        if take_quit_requested() {
            tasks.push(self.dispatch_screen(ScreenAction::AskQuit));
        }
        if take_theme_changed() && self.core.state().theme_mode == ThemeMode::System {
            tasks.push(detect_system_theme_task());
        }
        if let Some(action) = self.tray.as_ref().and_then(AppTray::poll_action) {
            // There may be more: one wake can stand for several requests.
            wake();
            tasks.push(match action {
                TrayAction::ShowWindow => self.restore_all_windows_task(),
                TrayAction::ToggleDnd => self.update(ShellMessage::Action(AppAction::ToggleDnd)),
                TrayAction::ToggleLine(idx) => {
                    self.update(ShellMessage::Action(AppAction::ToggleLineEnabled(idx)))
                }
                TrayAction::Quit => self.dispatch_screen(ScreenAction::AskQuit),
            });
        }
        let reopened = self.windows == AppWindows::Hidden && take_dock_reopen_requested();
        if take_show_requested() || reopened {
            tasks.push(self.restore_all_windows_task());
        }
        Task::batch(tasks)
    }

    fn open_native_dial_menu(&self) -> Task<ShellMessage> {
        let has_input = !self.screen.dial_input.is_empty();
        let lines: Vec<DialMenuLine> = self
            .core
            .state()
            .lines
            .iter()
            .enumerate()
            .map(|(idx, l)| DialMenuLine {
                title: format!("{} · {}", l.label, l.extension),
                enabled: l.enabled,
                active: idx == self.core.state().active_line,
            })
            .collect();
        let s = i18n::strings(self.core.state().language);
        let labels = DialMenuLabels {
            paste: s.menu_paste,
            paste_call: s.menu_paste_call,
            copy: s.menu_copy,
            clear: s.menu_clear,
            active_line: s.menu_active_line,
            lines_toggle: s.menu_lines_toggle,
        };
        window::run(self.main_id, move |win| {
            show_native_dial_menu(win, has_input, &lines, labels)
        })
        .then(|picked| {
            picked.map_or_else(Task::none, |action| {
                Task::done(ShellMessage::Screen(action))
            })
        })
    }

    fn tray_menu_snapshot(&self) -> (String, Vec<TrayLineItem>) {
        let summary = if let Some(line) = self.core.state().current_line() {
            format!("{} · {}@{}", line.label, line.extension, line.domain)
        } else {
            String::from("No SIP line configured")
        };
        let items = self
            .core
            .state()
            .lines
            .iter()
            .map(|l| TrayLineItem {
                label: l.label.clone(),
                extension: l.extension.clone(),
                enabled: l.enabled,
            })
            .collect();
        (summary, items)
    }

    fn refresh_tray_menu(&mut self) {
        let (summary, items) = self.tray_menu_snapshot();
        if let Some(tray) = self.tray.as_mut()
            && let Err(err) = tray.update_menu(&summary, self.core.state().dnd, &items)
        {
            tracing::warn!(%err, "failed to update tray menu");
        }
    }
}

fn elevate_floating_window_task(id: window::Id) -> Task<ShellMessage> {
    window::run(id, |win| elevate_floating_window(win)).discard()
}
