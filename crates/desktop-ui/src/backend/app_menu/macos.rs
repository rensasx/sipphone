//! The macOS menu bar.

use tray_icon::menu::{AboutMetadata, Menu, PredefinedMenuItem, Submenu};

use super::AppMenuLabels;
use crate::error::{ShellError, ShellResult};

/// Keeps the native menu alive for the lifetime of the app (dropping it removes the menu).
pub struct AppMenu {
    _menu: Menu,
}

impl AppMenu {
    /// Builds and installs the menu bar. Must be called on the main thread.
    pub fn install(app_name: &str, labels: AppMenuLabels) -> ShellResult<Self> {
        let to_err = |err: tray_icon::menu::Error| ShellError::Tray(err.to_string());

        let about = PredefinedMenuItem::about(
            None,
            Some(AboutMetadata {
                name: Some(app_name.to_owned()),
                version: Some(env!("CARGO_PKG_VERSION").to_owned()),
                ..Default::default()
            }),
        );
        let sep = PredefinedMenuItem::separator();
        let services = PredefinedMenuItem::services(None);
        let hide = PredefinedMenuItem::hide(None);
        let hide_others = PredefinedMenuItem::hide_others(None);
        let show_all = PredefinedMenuItem::show_all(None);
        let quit = PredefinedMenuItem::quit(None);

        let app_menu = Submenu::with_items(
            app_name,
            true,
            &[
                &about,
                &sep,
                &services,
                &PredefinedMenuItem::separator(),
                &hide,
                &hide_others,
                &show_all,
                &PredefinedMenuItem::separator(),
                &quit,
            ],
        )
        .map_err(to_err)?;

        let edit_menu = Submenu::with_items(
            labels.edit,
            true,
            &[
                &PredefinedMenuItem::undo(None),
                &PredefinedMenuItem::redo(None),
                &PredefinedMenuItem::separator(),
                &PredefinedMenuItem::cut(None),
                &PredefinedMenuItem::copy(None),
                &PredefinedMenuItem::paste(None),
                &PredefinedMenuItem::select_all(None),
            ],
        )
        .map_err(to_err)?;

        let window_menu = Submenu::with_items(
            labels.window,
            true,
            &[
                &PredefinedMenuItem::minimize(None),
                &PredefinedMenuItem::maximize(None),
                &PredefinedMenuItem::separator(),
                &PredefinedMenuItem::bring_all_to_front(None),
                &PredefinedMenuItem::close_window(None),
            ],
        )
        .map_err(to_err)?;

        let menu = Menu::with_items(&[&app_menu, &edit_menu, &window_menu]).map_err(to_err)?;
        menu.init_for_nsapp();
        window_menu.set_as_windows_menu_for_nsapp();

        Ok(Self { _menu: menu })
    }
}
