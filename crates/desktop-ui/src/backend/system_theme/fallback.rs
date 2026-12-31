//! Linux reports its appearance through `iced` (the desktop portal), so nothing is queried here.

use std::time::Duration;

pub const ASKS_OS_THEME: bool = false;
pub const THEME_CHECK_INTERVAL: Option<Duration> = None;

pub fn watch_os_theme() {}

pub fn take_theme_changed() -> bool {
    false
}

pub fn query_os_dark_mode() -> Option<bool> {
    None
}
