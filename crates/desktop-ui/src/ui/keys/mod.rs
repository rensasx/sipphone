//! Using the app with the keyboard alone: every control of one window can have the focus.
//!
//! WORKAROUND(iced 0.14.0): it moves the focus only between text fields, and over all windows at once.
//! Delete when its buttons, switches and lists take the focus and it can be moved in one window; then
//! its own widgets replace this module.
//!
//! - Tab and Shift+Tab go through the controls (`focus.rs`).
//! - Space presses the control that has the focus, Enter does it for a button.
//! - The arrows change a value or go through choices (`control.rs`).

mod control;
mod field;
mod focus;

pub use control::{button, choice, drop_down, switch};
pub use field::field;
pub use focus::{Direction, Scroll, move_focus, root, scroll};

#[cfg(test)]
mod tests;
#[cfg(test)]
pub use tests::{headless_renderer, next_control};
