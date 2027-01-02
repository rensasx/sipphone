//! Modular UI widgets, one component per file.

pub mod app_menu;
pub mod bottom_dock;
pub mod clock;
pub mod confirm;
pub mod console;
pub mod dialer;
pub mod display_unit;
pub mod file_alert;
pub mod history;
pub mod in_call;
pub mod parking;
pub mod quit_question;
pub mod settings;
pub mod state_chip;
pub mod statistics;
pub mod toggle;
pub mod top_bar;
pub mod user_status;
pub mod volume;

/// The phone and every window beside it (console, settings, statistics) are equally high.
pub const WINDOW_HEIGHT: f32 = 780.0;

#[cfg(test)]
mod tests;
