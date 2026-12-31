//! The settings window, following `ScreenState::settings_open`.

use iced::{Point, Size, Task, window};

use super::hiding::AppWindows;
use super::windows::native_window_settings;
use super::{Shell, ShellMessage};
use crate::screen::SETTINGS_WINDOW;
use crate::ui::widgets::{WINDOW_HEIGHT, settings::WINDOW_WIDTH};

impl Shell {
    /// Put away with the other windows, it comes back with them as it was.
    fn wants_settings_window(&self) -> bool {
        SETTINGS_WINDOW && self.screen.settings_open && self.windows == AppWindows::Shown
    }

    /// Makes the window follow the screen and the other windows.
    pub(super) fn sync_settings(&mut self) -> Task<ShellMessage> {
        if !self.wants_settings_window() {
            return self
                .settings_id
                .take()
                .map_or_else(Task::none, window::close);
        }
        if self.settings_id.is_some() {
            return Task::none();
        }
        window::position(self.main_id).map(ShellMessage::OpenSettingsBeside)
    }

    /// Opens the window beside the main one, or in the middle of the screen without room there.
    pub(super) fn open_settings_window(&mut self, main: Option<Point>) -> Task<ShellMessage> {
        if self.settings_id.is_some() || !self.wants_settings_window() {
            return Task::none();
        }
        let position = main
            .and_then(|main| self.place_beside(main, WINDOW_WIDTH))
            .map_or(window::Position::Centered, window::Position::Specific);
        let mut settings = native_window_settings(Size::new(WINDOW_WIDTH, WINDOW_HEIGHT), position);
        if self.core.state().always_on_top {
            settings.level = window::Level::AlwaysOnTop;
        }
        let (id, open_task) = window::open(settings);
        self.settings_id = Some(id);
        open_task.discard()
    }

    /// Brings a window that is already open to the front.
    pub(super) fn raise_settings_task(&self) -> Task<ShellMessage> {
        self.settings_id.map_or_else(Task::none, |id| {
            Task::batch([window::minimize(id, false), window::gain_focus(id)])
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{escape_key, test_shell};
    use super::*;
    use crate::screen::ScreenAction;

    fn shell_with_settings() -> (Shell, window::Id) {
        let mut shell = test_shell();
        let _ = shell.update(ShellMessage::Screen(ScreenAction::OpenSettings));
        let _ = shell.update(ShellMessage::OpenSettingsBeside(None));
        let id = shell.settings_id.expect("an open window");
        (shell, id)
    }

    #[test]
    fn settings_have_one_window_and_closing_it_closes_them() {
        let (mut shell, id) = shell_with_settings();
        // Asked for twice before the first position arrived.
        let _ = shell.update(ShellMessage::OpenSettingsBeside(None));
        assert_eq!(shell.settings_id, Some(id));

        let _ = shell.update(ShellMessage::WindowEvent(id, window::Event::CloseRequested));
        assert!(shell.settings_id.is_none() && !shell.screen.settings_open);
        let _ = shell.update(ShellMessage::OpenSettingsBeside(None));
        assert!(shell.settings_id.is_none(), "closed before it opened");
    }

    #[test]
    fn settings_put_away_with_the_phone_come_back_with_their_draft() {
        let (mut shell, _) = shell_with_settings();
        let _ = shell.update(ShellMessage::Screen(ScreenAction::OpenNewLineModal));
        shell.windows = AppWindows::Hidden;
        let _ = shell.sync_settings();
        assert!(shell.settings_id.is_none());
        assert!(shell.screen.settings_open && shell.screen.line_modal.is_some());

        shell.windows = AppWindows::Shown;
        let _ = shell.sync_settings();
        let _ = shell.update(ShellMessage::OpenSettingsBeside(None));
        assert!(shell.settings_id.is_some());
    }

    #[test]
    fn keys_typed_into_settings_do_not_reach_the_phone() {
        let (mut shell, id) = shell_with_settings();
        shell.focused_window = Some(id);
        shell.screen.dial_input = String::from("10");
        let _ = shell.update(escape_key());
        assert!(!shell.screen.settings_open);
        assert_eq!(shell.screen.dial_input, "10");
    }
}
