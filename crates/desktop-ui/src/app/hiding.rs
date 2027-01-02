//! The app windows go together: away to the tray or minimized, back again, and in front of the
//! windows of other programs. The popups of a call are not among them.
//!
//! Linux under Wayland lets no program raise its windows or see that one was minimized: there they
//! only go away and come back together.

use iced::{Size, Task, window};

use super::windows::native_window_settings;
use super::{AWAY_CHECK_DELAY, MINIMIZED_CHECK_DELAY, PHONE_WIDTH, Shell, ShellMessage};
use crate::backend::take_dock_reopen_requested;
use crate::ui::widgets::WINDOW_HEIGHT;

/// Where the main and console windows are. Calls keep running in every state.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AppWindows {
    Shown,
    /// In the task bar: nothing else on this desktop could bring a hidden window back.
    Minimized,
    /// Only the tray icon (or the macOS Dock) is left.
    Hidden,
}

impl Shell {
    /// Every open window of the app, the main one last.
    pub(super) fn app_windows(&self) -> impl Iterator<Item = window::Id> + '_ {
        let statistics = self.statistics_windows.values().copied();
        let others = self.blf_id.into_iter().chain(self.settings_id);
        others.chain(statistics).chain([self.main_id])
    }

    fn is_app_window(&self, id: window::Id) -> bool {
        self.app_windows().any(|window| window == id)
    }

    /// Looks, once the focus has had time to move, whether it left the app.
    pub(super) fn check_away_soon_task(&self) -> Task<ShellMessage> {
        // The timer is made inside the future: only there a Tokio runtime surely runs.
        let wait = async { tokio::time::sleep(AWAY_CHECK_DELAY).await };
        Task::perform(wait, |()| ShellMessage::CheckAway)
    }

    pub(super) fn check_away(&mut self) {
        self.away |= self.focused_window.is_none();
    }

    /// The user came to `front` from another program: the other windows come along, `front` stays
    /// on top. Moves of the focus between the windows of the app change nothing.
    pub(super) fn raise_windows_task(&mut self, front: window::Id) -> Task<ShellMessage> {
        if !self.is_app_window(front) || !std::mem::take(&mut self.away) {
            return Task::none();
        }
        let others: Vec<_> = self.app_windows().filter(|id| *id != front).collect();
        if others.is_empty() {
            return Task::none();
        }
        others
            .into_iter()
            .chain([front])
            .fold(Task::none(), |raised, id| {
                raised
                    .chain(window::minimize(id, false))
                    .chain(window::gain_focus(id))
            })
    }

    /// A window may disappear only while something visible can bring it back.
    fn can_hide(&self) -> bool {
        self.window_traits.has_dock || self.tray_visible
    }

    /// The user closed the main window: hide everything to the tray, or minimize without one.
    pub(super) fn put_windows_away_task(&mut self) -> Task<ShellMessage> {
        if self.can_hide() {
            return self.hide_all_windows_task();
        }
        let mut tasks = vec![window::minimize(self.main_id, true)];
        if let Some(blf_id) = self.blf_id {
            tasks.push(window::minimize(blf_id, true));
        }
        tasks.push(self.windows_went_away(AppWindows::Minimized));
        Task::batch(tasks)
    }

    fn windows_went_away(&mut self, windows: AppWindows) -> Task<ShellMessage> {
        self.windows = windows;
        self.focused_window = None;
        self.sync_windows()
    }

    /// Makes the windows that depend on the others follow them.
    fn sync_windows(&mut self) -> Task<ShellMessage> {
        Task::batch([
            self.sync_floating_windows(),
            self.sync_settings(),
            self.sync_statistics(),
        ])
    }

    fn hide_all_windows_task(&mut self) -> Task<ShellMessage> {
        let _ = take_dock_reopen_requested();
        let floating_task = self.windows_went_away(AppWindows::Hidden);
        let mut tasks = Vec::new();
        if self.window_traits.hides_by_closing {
            // The mini call window, if any, opens before the last app window is gone.
            tasks.push(floating_task);
            tasks.push(window::close(self.main_id));
            if let Some(blf_id) = self.blf_id.take() {
                self.reopen_console = true;
                tasks.push(window::close(blf_id));
            }
        } else {
            tasks.push(window::set_mode(self.main_id, window::Mode::Hidden));
            if let Some(blf_id) = self.blf_id {
                tasks.push(window::set_mode(blf_id, window::Mode::Hidden));
            }
            tasks.push(floating_task);
        }
        Task::batch(tasks)
    }

    /// Whether a window can have been minimized without the app being told. The one in front has
    /// not, and hidden ones cannot be.
    pub(super) fn may_be_minimized(&self) -> bool {
        !cfg!(any(target_os = "android", target_os = "ios"))
            && self.windows != AppWindows::Hidden
            && (self.app_windows().count() > 1 || self.focused_window != Some(self.main_id))
    }

    /// A window that is minimized loses the focus first.
    pub(super) fn check_minimized_soon_task(&self) -> Task<ShellMessage> {
        if !self.may_be_minimized() {
            return Task::none();
        }
        let wait = async { tokio::time::sleep(MINIMIZED_CHECK_DELAY).await };
        Task::perform(wait, |()| ShellMessage::CheckMinimized)
    }

    pub(super) fn check_minimized_task(&self) -> Task<ShellMessage> {
        let ask = |id| window::is_minimized(id).map(move |m| ShellMessage::WindowMinimized(id, m));
        Task::batch(self.app_windows().map(ask))
    }

    /// The OS reported whether a window is minimized (`None`: this OS cannot tell).
    pub(super) fn window_minimized(
        &mut self,
        id: window::Id,
        minimized: Option<bool>,
    ) -> Task<ShellMessage> {
        let is_main = id == self.main_id;
        match (minimized, self.windows) {
            (Some(true), AppWindows::Shown) if self.is_app_window(id) => {
                self.put_windows_away_task()
            }
            (Some(true), AppWindows::Minimized) if self.can_hide() && self.is_app_window(id) => {
                self.hide_all_windows_task()
            }
            (Some(false), AppWindows::Minimized) if is_main => self.window_is_back(),
            _ => Task::none(),
        }
    }

    /// The user brought a minimized window back from the task bar.
    pub(super) fn window_is_back(&mut self) -> Task<ShellMessage> {
        if self.windows == AppWindows::Minimized {
            self.windows = AppWindows::Shown;
        }
        self.sync_windows()
    }

    /// Restores the main window and any open console window from wherever they were put.
    pub(super) fn restore_all_windows_task(&mut self) -> Task<ShellMessage> {
        let _ = take_dock_reopen_requested();
        if self.window_traits.hides_by_closing && self.windows != AppWindows::Shown {
            return self.reopen_windows_task(AppWindows::Shown);
        }
        self.windows = AppWindows::Shown;

        let mut tasks = Vec::new();
        for id in self.blf_id.into_iter().chain([self.main_id]) {
            tasks.push(window::set_mode(id, window::Mode::Windowed));
            tasks.push(window::minimize(id, false));
            tasks.push(window::gain_focus(id));
        }
        tasks.push(self.sync_windows());
        Task::batch(tasks)
    }

    /// Opens a new main window in place of one that was closed or cannot be un-minimized.
    fn reopen_windows_task(&mut self, windows: AppWindows) -> Task<ShellMessage> {
        let leftover = (self.windows == AppWindows::Minimized).then_some(self.main_id);
        let leftover_console = self.blf_id.take();
        self.reopen_console |= leftover_console.is_some();

        let settings = native_window_settings(
            Size::new(PHONE_WIDTH, WINDOW_HEIGHT),
            window::Position::Centered,
            self.core.state().always_on_top,
        );
        let (main_id, open_task) = window::open(settings);
        self.main_id = main_id;
        self.main_width = PHONE_WIDTH;
        self.windows = windows;
        self.focused_window = (windows == AppWindows::Shown).then_some(main_id);

        let mut tasks = vec![open_task.map(ShellMessage::MainOpened)];
        tasks.extend(
            leftover
                .into_iter()
                .chain(leftover_console)
                .map(window::close),
        );
        tasks.push(self.sync_floating_windows());
        Task::batch(tasks)
    }

    /// What is left to do once a (re)opened main window exists.
    pub(super) fn finish_reopening_task(&mut self) -> Task<ShellMessage> {
        if self.windows == AppWindows::Minimized {
            return window::minimize(self.main_id, true);
        }
        if std::mem::take(&mut self.reopen_console) {
            return self.open_console_beside_main_task();
        }
        Task::none()
    }

    /// The desktop said whether it shows tray icons (`None`: no answer, keep the last one).
    pub(super) fn tray_visibility_checked(&mut self, visible: Option<bool>) -> Task<ShellMessage> {
        let Some(visible) = visible else {
            return Task::none();
        };
        self.tray_visible = visible && self.tray.is_some();
        if self.windows == AppWindows::Hidden && !self.can_hide() {
            tracing::warn!("the tray is gone; the hidden window returns to the task bar");
            return self.reopen_windows_task(AppWindows::Minimized);
        }
        Task::none()
    }
}
