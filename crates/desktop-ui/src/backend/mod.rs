//! Platform and OS integrations (tray, native menus, file pickers, theme).

pub mod app_menu;
pub mod context_menu;
pub mod file_dialog;
pub mod headset;
pub mod icon;
pub mod os_shell;
pub mod pickers;
pub mod signals;
pub mod single_instance;
pub mod system_theme;
pub mod tray;
pub mod wake;

pub use app_menu::{AppMenu, AppMenuLabels};
pub use context_menu::{DialMenuLabels, DialMenuLine, HAS_NATIVE_DIAL_MENU, show_native_dial_menu};
pub use headset::{Headset, HeadsetButton, HeadsetLights};
pub use icon::render_app_icon_rgba;
pub use os_shell::{
    WindowTraits, elevate_floating_window, install_app_handlers, set_dock_icon, set_quitting,
    take_dock_reopen_requested, take_quit_requested,
};
pub use pickers::{
    export_bundle_with_dialog, import_bundle_with_dialog, pick_recording_dir_with_dialog,
};
pub use signals::quit_signal;
pub use single_instance::{
    Claim, ask_to_quit, claim, is_running, take_quit_asked, take_show_requested,
};
pub use system_theme::{
    ASKS_OS_THEME, THEME_CHECK_INTERVAL, query_os_dark_mode, take_theme_changed, watch_os_theme,
};
pub use tray::{AppTray, TrayAction, TrayLineItem, WATCHES_TRAY, query_tray_visible};
