//! System tray / menu bar icon and menu: `tray-icon` on desktop, a no-op on mobile.

#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod desktop;
#[cfg(not(target_os = "linux"))]
mod fallback;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(any(target_os = "android", target_os = "ios"))]
mod mobile;

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub use desktop::AppTray;
#[cfg(any(target_os = "macos", target_os = "windows"))]
pub use desktop::{take_menu_event, watch_menu_events};
#[cfg(not(target_os = "linux"))]
pub use fallback::{WATCHES_TRAY, query_tray_visible};
#[cfg(target_os = "linux")]
pub use linux::{WATCHES_TRAY, query_tray_visible};
#[cfg(any(target_os = "android", target_os = "ios"))]
pub use mobile::AppTray;

/// Line summary shown in the system tray / menu bar dropdown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrayLineItem {
    pub label: String,
    pub extension: String,
    pub enabled: bool,
}

/// Actions triggered from the macOS menu bar / desktop tray dropdown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    ShowWindow,
    ToggleDnd,
    ToggleLine(usize),
    Quit,
}
