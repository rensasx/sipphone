//! OS-level Light/Dark appearance for platforms where `winit` suppresses `ThemeChanged`.

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
mod fallback;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub use fallback::{
    ASKS_OS_THEME, THEME_CHECK_INTERVAL, query_os_dark_mode, take_theme_changed, watch_os_theme,
};
#[cfg(target_os = "macos")]
pub use macos::{
    ASKS_OS_THEME, THEME_CHECK_INTERVAL, query_os_dark_mode, take_theme_changed, watch_os_theme,
};
#[cfg(target_os = "windows")]
pub use windows::{
    ASKS_OS_THEME, THEME_CHECK_INTERVAL, query_os_dark_mode, take_theme_changed, watch_os_theme,
};
