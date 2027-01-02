//! Dock and window-level integration that only some desktop shells have.

#[cfg(not(target_os = "macos"))]
mod fallback;
#[cfg(target_os = "macos")]
mod macos;

#[cfg(not(target_os = "macos"))]
pub use fallback::{
    elevate_floating_window, install_app_handlers, set_dock_icon, set_quitting,
    take_dock_reopen_requested, take_quit_requested,
};
#[cfg(target_os = "macos")]
pub use macos::{
    elevate_floating_window, install_app_handlers, set_dock_icon, set_quitting,
    take_dock_reopen_requested, take_quit_requested,
};

/// What the OS lets the app do with a window the user closes.
#[derive(Debug, Clone, Copy)]
pub struct WindowTraits {
    /// A Dock icon always brings hidden windows back, even without a tray.
    pub has_dock: bool,
    /// Wayland can neither hide a window nor restore a minimized one, so on Linux a window is
    /// put away by closing it and brought back by opening a new one.
    pub hides_by_closing: bool,
}

impl WindowTraits {
    pub const CURRENT: Self = Self {
        has_dock: cfg!(target_os = "macos"),
        hides_by_closing: cfg!(target_os = "linux"),
    };
}
