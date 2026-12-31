//! Native application menu bar (About / Hide / Quit, Edit, Window): macOS only.
//!
//! Windows and Linux have no global menu bar: the in-app menu (`ui/widgets/app_menu.rs`) and the
//! right-click context menu (`context_menu/`) provide the same basic actions.

#[cfg(not(target_os = "macos"))]
mod fallback;
#[cfg(target_os = "macos")]
mod macos;

#[cfg(not(target_os = "macos"))]
pub use fallback::AppMenu;
#[cfg(target_os = "macos")]
pub use macos::AppMenu;

/// Translated titles for the top-level menus (item labels come from the OS).
#[derive(Clone, Copy)]
#[allow(dead_code, reason = "read only where the OS has a menu bar")]
pub struct AppMenuLabels {
    pub edit: &'static str,
    pub window: &'static str,
}
