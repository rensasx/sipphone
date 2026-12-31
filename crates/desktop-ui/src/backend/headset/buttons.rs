//! Tells what was pressed on a headset from the reports it sends.
//!
//! The hook switch is the difficult one. It is a state, not a press, and a headset that is told
//! about a call takes over that state: some report it at once, as if the button had been pressed
//! (Plantronics C320), some only with the next report, such as that of the mute button, and some
//! never. So a hook that is up or down means nothing by itself.

use std::time::{Duration, Instant};

use super::HeadsetButton;
use super::descriptor::{Button, Layout, PRESSES, Press};

/// How long a headset may take to report back what it was told, or to calm down after a press.
const SETTLE_TIME: Duration = Duration::from_millis(500);

#[derive(Debug, Default)]
pub struct Buttons {
    /// The last states the headset reported.
    hook: Option<bool>,
    down: [bool; PRESSES.len()],
    /// What it was told about the hook.
    told_off_hook: bool,
    settles_until: Option<Instant>,
}

impl Buttons {
    /// The headset was told whether there is a call.
    pub fn told(&mut self, off_hook: bool, now: Instant) {
        self.told_off_hook = off_hook;
        self.settles_until = Some(now + SETTLE_TIME);
    }

    /// The button this report tells of, if any.
    pub fn pressed(
        &mut self,
        layout: &Layout,
        report: &[u8],
        now: Instant,
    ) -> Option<HeadsetButton> {
        // Every state is taken over, also when only one of them is a press.
        let hook = self.hook_pressed(layout, report, now);
        let mut others_moved = false;
        let mut pressed = None;
        for ((button, was_down), meaning) in layout.presses.iter().zip(&mut self.down).zip(&PRESSES)
        {
            let moved = moved(layout, *button, was_down, report);
            others_moved |= moved.is_some();
            if moved == Some(true) {
                pressed = Some(meaning.button);
            }
        }
        // The hook beside a button that moved is only the state it has.
        if others_moved || !hook {
            return pressed;
        }
        self.settles_until = Some(now + SETTLE_TIME);
        Some(if self.told_off_hook {
            HeadsetButton::HangUp
        } else {
            HeadsetButton::Answer
        })
    }

    fn hook_pressed(&mut self, layout: &Layout, report: &[u8], now: Instant) -> bool {
        let Some(is_up) = layout.state(layout.hook, report) else {
            return false;
        };
        let moved = self
            .hook
            .replace(is_up)
            .is_some_and(|before| before != is_up);
        let is_news = is_up != self.told_off_hook;
        let settles = self.settles_until.is_some_and(|until| now < until);
        match layout.hook.map(|hook| hook.press) {
            Some(Press::Pulse) => is_up,
            Some(Press::Held) => is_up && moved && !settles,
            _ if settles => moved && is_news,
            _ => moved || is_news,
        }
    }
}

/// Whether the button was pressed or let go; `None` when it did not move.
fn moved(
    layout: &Layout,
    button: Option<Button>,
    was_down: &mut bool,
    report: &[u8],
) -> Option<bool> {
    let is_down = layout.state(button, report)?;
    let moved = std::mem::replace(was_down, is_down) != is_down;
    match button?.press {
        Press::Pulse if is_down => Some(true),
        Press::Pulse | Press::Held => moved.then_some(is_down),
        Press::Latched => moved.then_some(true),
    }
}

#[cfg(test)]
mod tests;
