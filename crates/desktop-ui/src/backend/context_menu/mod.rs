//! Native OS right-click context menu for the dialer (macOS `NSMenu`, Windows `HMENU`).
//! Elsewhere the app shows its own popover.

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod fallback;
#[cfg(any(target_os = "macos", target_os = "windows"))]
mod native;

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub use fallback::{HAS_NATIVE_DIAL_MENU, show_native_dial_menu};
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub use native::{HAS_NATIVE_DIAL_MENU, show_native_dial_menu};

/// Minimal line snapshot passed into the native context menu builder.
#[derive(Debug, Clone)]
#[allow(dead_code, reason = "read only where the menu is native")]
pub struct DialMenuLine {
    pub title: String,
    pub enabled: bool,
    pub active: bool,
}

/// Localized labels for the native right-click context menu.
#[derive(Debug, Clone, Copy)]
#[allow(dead_code, reason = "read only where the menu is native")]
pub struct DialMenuLabels {
    pub paste: &'static str,
    pub paste_call: &'static str,
    pub copy: &'static str,
    pub clear: &'static str,
    pub active_line: &'static str,
    pub lines_toggle: &'static str,
}
