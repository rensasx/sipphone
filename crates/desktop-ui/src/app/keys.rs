//! What a key does that no control of a window has taken.

use iced::keyboard::{self, Key, Modifiers, key::Named};
use iced::{Task, window};

use super::{Shell, ShellMessage};
use crate::screen::{ScreenAction, SettingsTab};
use crate::ui::keys::{self, Direction, Scroll};
use app_core::{AppAction, CallState};

impl Shell {
    pub(super) fn handle_key_event(&mut self, event: keyboard::Event) -> Task<ShellMessage> {
        let keyboard::Event::KeyPressed {
            modified_key: key,
            modifiers,
            text,
            ..
        } = event
        else {
            return Task::none();
        };
        if let Some(task) = self.window_key(&key, modifiers) {
            return task;
        }
        let escape = key == Key::Named(Named::Escape);
        // While it is asked whether to quit, keys are not meant for anything behind the question.
        if self.screen.asking_quit {
            return if escape {
                self.dispatch_screen(ScreenAction::CancelQuit)
            } else {
                Task::none()
            };
        }
        // Keys typed into a statistics window are not meant for the phone.
        if let Some(call_id) = self.focused_statistics_call() {
            return if escape {
                self.update(ShellMessage::Action(AppAction::CloseStatistics(call_id)))
            } else {
                Task::none()
            };
        }
        // Nor those typed into Settings.
        if self.settings_have_keys() {
            return self.settings_key(&key);
        }
        if escape {
            return self.dispatch_screen(ScreenAction::EscapePressed);
        }
        if self.screen.phone_is_covered() || modifiers.command() || modifiers.control() {
            return Task::none();
        }
        self.phone_key(&key, text.as_deref())
    }

    fn settings_have_keys(&self) -> bool {
        self.focused_window.is_some() && self.focused_window == self.settings_id
    }

    /// Keys that mean the same in every window.
    fn window_key(&mut self, key: &Key, modifiers: Modifiers) -> Option<Task<ShellMessage>> {
        let window = self.focused_window?;
        match key {
            Key::Named(Named::Tab) if modifiers.control() => {
                Some(self.next_section(modifiers.shift()))
            }
            Key::Named(Named::Tab) if !modifiers.alt() && !modifiers.logo() => {
                let direction = if modifiers.shift() {
                    Direction::Previous
                } else {
                    Direction::Next
                };
                Some(keys::move_focus(window, direction))
            }
            Key::Named(named) if modifiers.is_empty() => {
                scroll_of(*named).map(|scroll| keys::scroll(window, scroll))
            }
            Key::Character(typed) if modifiers == Modifiers::COMMAND => match typed.as_str() {
                "w" => Some(self.close_window(window)),
                "," => Some(self.dispatch_screen(ScreenAction::OpenSettings)),
                _ => None,
            },
            _ => None,
        }
    }

    fn close_window(&mut self, window: window::Id) -> Task<ShellMessage> {
        self.update(ShellMessage::WindowEvent(
            window,
            window::Event::CloseRequested,
        ))
    }

    /// Ctrl+Tab goes through the sections of Settings, and from the last to the first.
    fn next_section(&mut self, back: bool) -> Task<ShellMessage> {
        if !self.settings_have_keys() || self.screen.line_editor_shown() {
            return Task::none();
        }
        let current = self.screen.settings_tab;
        let section = if back {
            current.previous().unwrap_or(SettingsTab::LAST)
        } else {
            current.next().unwrap_or(SettingsTab::FIRST)
        };
        self.dispatch_screen(ScreenAction::SelectSettingsTab(section))
    }

    fn settings_key(&mut self, key: &Key) -> Task<ShellMessage> {
        match key {
            Key::Named(Named::Escape) => self.dispatch_screen(ScreenAction::SettingsEscapePressed),
            // The default button of the form; an unfinished line is not saved.
            Key::Named(Named::Enter) if self.screen.line_editor_shown() => {
                self.dispatch_screen(ScreenAction::SaveLineModal)
            }
            _ => Task::none(),
        }
    }

    /// Keys of the phone dial, call and answer.
    fn phone_key(&mut self, key: &Key, text: Option<&str>) -> Task<ShellMessage> {
        let idle = matches!(self.core.state().call_state, CallState::Idle);
        match key {
            Key::Named(Named::Backspace) => {
                return self.dispatch_screen(ScreenAction::BackspaceDigit);
            }
            Key::Named(Named::Enter) if idle => {
                return self.dispatch_screen(ScreenAction::StartCall);
            }
            Key::Named(Named::Enter)
                if matches!(self.core.state().call_state, CallState::Incoming { .. }) =>
            {
                return self.dispatch(AppAction::AcceptCall);
            }
            Key::Named(Named::Enter) => return Task::none(),
            _ => {}
        }
        match text.and_then(|text| text.chars().next()) {
            Some(ch @ ('0'..='9' | '*' | '#')) => {
                self.dispatch_screen(ScreenAction::PressDigit(ch))
            }
            Some(ch)
                if idle && (ch.is_alphanumeric() || matches!(ch, '+' | '@' | '.' | '_' | '-')) =>
            {
                self.dispatch_screen(ScreenAction::PressChar(ch))
            }
            _ => Task::none(),
        }
    }
}

fn scroll_of(key: Named) -> Option<Scroll> {
    match key {
        Named::ArrowUp => Some(Scroll::LineUp),
        Named::ArrowDown => Some(Scroll::LineDown),
        Named::PageUp => Some(Scroll::PageUp),
        Named::PageDown => Some(Scroll::PageDown),
        Named::Home => Some(Scroll::Top),
        Named::End => Some(Scroll::Bottom),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
