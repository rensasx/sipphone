//! Dial pad input, key feedback and the dial context menu.

use std::time::Duration;

use super::*;

/// How long a pressed key stays lit.
const KEY_FLASH: Duration = Duration::from_millis(220);
/// Holding 0 this long types `+`.
const ZERO_HOLD: Duration = Duration::from_millis(450);

impl ScreenState {
    /// Handles dial pad actions; hands back any action it does not own.
    pub(super) fn apply_dialer(
        &mut self,
        action: ScreenAction,
        app: &AppState,
        ask: &mut Vec<AppAction>,
    ) -> Option<ScreenAction> {
        match action {
            ScreenAction::TickAnim => {
                if let Some((_, at)) = self.pressed_key
                    && at.elapsed() >= KEY_FLASH
                {
                    self.pressed_key = None;
                }
                if let Some(at) = self.zero_hold_at
                    && at.elapsed() >= ZERO_HOLD
                {
                    self.zero_hold_at = None;
                    self.pressed_key = Some(('0', Instant::now()));
                    if !matches!(app.call_state, CallState::Active { .. }) {
                        self.dial_input.push('+');
                    }
                }
            }
            ScreenAction::DialInputChanged(val) => {
                if val.len() > self.dial_input.len()
                    && let Some(ch) = val.chars().last()
                    && matches!(ch, '0'..='9' | '*' | '#')
                {
                    self.pressed_key = Some((ch, Instant::now()));
                } else if val.len() < self.dial_input.len() {
                    self.pressed_key = Some(('⌫', Instant::now()));
                }
                self.dial_input = val;
            }
            ScreenAction::PressDigit(ch) => self.press_digit(ch, app, ask),
            ScreenAction::PressChar(ch) => {
                if matches!(ch, '0'..='9' | '*' | '#') {
                    self.pressed_key = Some((ch, Instant::now()));
                }
                self.dial_input.push(ch);
            }
            ScreenAction::ZeroKeyDown => {
                self.zero_hold_at = Some(Instant::now());
                self.pressed_key = Some(('0', Instant::now()));
            }
            ScreenAction::ZeroKeyUp => {
                if self.zero_hold_at.take().is_some() {
                    self.press_digit('0', app, ask);
                }
            }
            ScreenAction::BackspaceDigit => {
                self.pressed_key = Some(('⌫', Instant::now()));
                self.dial_input.pop();
            }
            ScreenAction::ClearDial => {
                self.dial_input.clear();
                self.dial_context_menu = false;
                self.app_menu_open = false;
            }
            ScreenAction::OpenDialContextMenu => {
                self.line_menu_open = false;
                self.app_menu_open = false;
                self.dial_context_menu = true;
            }
            ScreenAction::CloseDialContextMenu => {
                self.dial_context_menu = false;
            }
            action @ (ScreenAction::PasteToDialer
            | ScreenAction::PasteAndCall
            | ScreenAction::CopyDialInput) => {
                if matches!(action, ScreenAction::CopyDialInput) && !self.dial_input.is_empty() {
                    self.copied = None;
                }
                self.dial_context_menu = false;
                self.app_menu_open = false;
            }
            ScreenAction::ApplyPastedText(raw) => {
                self.dial_context_menu = false;
                let cleaned = sanitize_dial_paste(&raw);
                if !cleaned.is_empty() {
                    self.dial_input = cleaned;
                }
            }
            ScreenAction::ApplyPasteAndCall(raw) => {
                self.dial_context_menu = false;
                let cleaned = sanitize_dial_paste(&raw);
                if !cleaned.is_empty() {
                    self.dial_input = cleaned;
                    self.start_call(ask);
                }
            }
            ScreenAction::StartCall => self.start_call(ask),
            other => return Some(other),
        }
        None
    }

    /// A key of the pad: a tone during a call, otherwise a digit of the number.
    fn press_digit(&mut self, digit: char, app: &AppState, ask: &mut Vec<AppAction>) {
        self.pressed_key = Some((digit, Instant::now()));
        if matches!(app.call_state, CallState::Active { .. }) {
            self.dtmf_log.push(digit);
            ask.push(AppAction::SendDtmf(digit));
        } else {
            self.dial_input.push(digit);
        }
    }

    fn start_call(&self, ask: &mut Vec<AppAction>) {
        let number = self.dial_input.trim();
        if !number.is_empty() {
            ask.push(AppAction::DialTarget {
                number: number.to_owned(),
                contact_name: None,
            });
        }
    }
}

fn sanitize_dial_paste(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.contains('@') {
        trimmed.chars().filter(|c| !c.is_whitespace()).collect()
    } else {
        trimmed
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '*' | '#' | '.' | '_' | '-'))
            .collect()
    }
}
