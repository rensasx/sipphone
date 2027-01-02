//! Windows, Linux and mobile have no Dock; the window icon and `AlwaysOnTop` come from the window
//! settings, so there is nothing to do here.

use raw_window_handle::HasWindowHandle;

pub fn set_dock_icon() {}

pub fn install_app_handlers() {}

pub fn take_dock_reopen_requested() -> bool {
    false
}

/// A tray, a menu or a signal asks for it instead.
pub fn take_quit_requested() -> bool {
    false
}

/// Nothing of the OS has to be told.
pub fn set_quitting() {}

pub fn elevate_floating_window(_window: &dyn HasWindowHandle) {}
