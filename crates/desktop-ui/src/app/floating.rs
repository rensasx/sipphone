//! Floating call windows: the incoming call popup and the mini call pill.

use iced::{Point, Size, Task, window};

use super::hiding::AppWindows;
use super::{Shell, ShellMessage};
use crate::ui::widgets::in_call::floating::{
    INCOMING_POPUP_HEIGHT, INCOMING_POPUP_WIDTH, MINI_CALL_HEIGHT, MINI_CALL_WIDTH,
};
use app_core::CallState;

impl Shell {
    /// Opens or closes the floating Incoming Call popup and Mini Call pill to match call/window state.
    pub(super) fn sync_floating_windows(&mut self) -> Task<ShellMessage> {
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            return Task::none();
        }
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            // The next call is a moment away; closing its window now would only make it flash.
            if self.core.state().is_between_calls() {
                return Task::none();
            }
            let mut tasks = Vec::new();
            let app_window_focused = self.windows == AppWindows::Shown
                && self.focused_window.is_some_and(|f| {
                    f == self.main_id
                        || Some(f) == self.blf_id
                        || Some(f) == self.settings_id
                        || self.statistics_call(f).is_some()
                });

            let want_incoming = matches!(self.core.state().call_state, CallState::Incoming { .. })
                && !app_window_focused;
            let want_mini = !want_incoming
                && self.windows != AppWindows::Shown
                && matches!(
                    self.core.state().call_state,
                    CallState::Dialing { .. } | CallState::Active { .. }
                );

            if want_incoming {
                if let Some(mini_id) = self.mini_call_id.take() {
                    tasks.push(window::close(mini_id));
                }
                if self.incoming_id.is_none() {
                    let pos = self.incoming_popup_position();
                    let settings = floating_window_settings(
                        Size::new(INCOMING_POPUP_WIDTH, INCOMING_POPUP_HEIGHT),
                        pos,
                    );
                    let (id, open_task) = window::open(settings);
                    self.incoming_id = Some(id);
                    tasks.push(open_task.map(ShellMessage::IncomingOpened));
                }
            } else if want_mini {
                if let Some(inc_id) = self.incoming_id.take() {
                    tasks.push(window::close(inc_id));
                }
                if self.mini_call_id.is_none() {
                    let pos = self.mini_call_position();
                    let settings =
                        floating_window_settings(Size::new(MINI_CALL_WIDTH, MINI_CALL_HEIGHT), pos);
                    let (id, open_task) = window::open(settings);
                    self.mini_call_id = Some(id);
                    tasks.push(open_task.map(ShellMessage::MiniCallOpened));
                }
            } else {
                if let Some(inc_id) = self.incoming_id.take() {
                    tasks.push(window::close(inc_id));
                }
                if let Some(mini_id) = self.mini_call_id.take() {
                    tasks.push(window::close(mini_id));
                }
            }

            if tasks.is_empty() {
                Task::none()
            } else {
                Task::batch(tasks)
            }
        }
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    fn incoming_popup_position(&self) -> window::Position {
        match self.monitor_size {
            Some(mon) => {
                let x = (mon.width - INCOMING_POPUP_WIDTH - 18.0).max(16.0);
                let y = 38.0;
                window::Position::Specific(Point::new(x, y))
            }
            None => window::Position::Default,
        }
    }

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    fn mini_call_position(&self) -> window::Position {
        match self.monitor_size {
            Some(mon) => {
                let x = ((mon.width - MINI_CALL_WIDTH) * 0.5).max(16.0);
                let y = 36.0;
                window::Position::Specific(Point::new(x, y))
            }
            None => window::Position::Default,
        }
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn floating_window_settings(size: Size, position: window::Position) -> window::Settings {
    window::Settings {
        size,
        position,
        resizable: false,
        closeable: false,
        minimizable: false,
        decorations: false,
        transparent: true,
        blur: true,
        level: window::Level::AlwaysOnTop,
        exit_on_close_request: false,
        #[cfg(target_os = "macos")]
        platform_specific: window::settings::PlatformSpecific {
            title_hidden: true,
            titlebar_transparent: true,
            fullsize_content_view: true,
        },
        ..Default::default()
    }
}
