//! Windows appearance from the registry.

use std::time::Duration;

use windows_registry::CURRENT_USER;

/// Whether the app asks the OS for its appearance by itself.
///
/// WORKAROUND(iced 0.14.0): it fixes the appearance of its windows, so `winit` does not report that the
/// OS has changed its own. Delete when `iced` reports it all the same; then this OS uses `fallback.rs`.
pub const ASKS_OS_THEME: bool = true;

/// Reading one registry value costs next to nothing, so a change is noticed while the app is in
/// the background too; in front it is read at once.
pub const THEME_CHECK_INTERVAL: Option<Duration> = Some(Duration::from_secs(30));

const PERSONALIZE: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

pub fn watch_os_theme() {}

pub fn take_theme_changed() -> bool {
    false
}

pub fn query_os_dark_mode() -> Option<bool> {
    let light = CURRENT_USER
        .open(PERSONALIZE)
        .and_then(|key| key.get_u32("AppsUseLightTheme"));
    // Without the value Windows is light.
    Some(light.is_ok_and(|light| light == 0))
}
