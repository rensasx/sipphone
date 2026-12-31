//! Tray icon and menu for macOS, Windows and Linux (Linux: StatusNotifierItem over D-Bus).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Once, PoisonError};

use tray_icon::menu::{
    CheckMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu,
};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use super::{TrayAction, TrayLineItem};
use crate::backend::wake::wake;

/// Holds the active `TrayIcon` and menu item IDs for event matching.
pub struct AppTray {
    _tray: TrayIcon,
    show_id: MenuId,
    dnd_id: MenuId,
    quit_id: MenuId,
    line_ids: Vec<(MenuId, usize)>,
}

impl AppTray {
    /// Initializes the macOS menu bar icon and dropdown menu.
    pub fn init(
        active_line_summary: &str,
        dnd: bool,
        lines: &[TrayLineItem],
    ) -> crate::error::ShellResult<Self> {
        watch_menu_events();
        let (menu, show_id, dnd_id, quit_id, line_ids) =
            build_tray_menu(active_line_summary, dnd, lines)?;
        let app = app_core::APP_NAME;
        let icon = build_tray_icon()?;

        let builder = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip(format!("{app} — SIP Softphone"));

        #[cfg(target_os = "macos")]
        let builder = builder.with_icon_templated(icon);
        #[cfg(not(target_os = "macos"))]
        let builder = builder.with_icon(icon);

        let tray = builder
            .build()
            .map_err(|err| crate::error::ShellError::Tray(err.to_string()))?;

        Ok(Self {
            _tray: tray,
            show_id,
            dnd_id,
            quit_id,
            line_ids,
        })
    }

    /// Rebuilds the tray dropdown menu with the latest line toggle states.
    pub fn update_menu(
        &mut self,
        active_line_summary: &str,
        dnd: bool,
        lines: &[TrayLineItem],
    ) -> crate::error::ShellResult<()> {
        let (menu, show_id, dnd_id, quit_id, line_ids) =
            build_tray_menu(active_line_summary, dnd, lines)?;
        self._tray.set_menu(Some(Box::new(menu)));
        self.show_id = show_id;
        self.dnd_id = dnd_id;
        self.quit_id = quit_id;
        self.line_ids = line_ids;
        Ok(())
    }

    /// The next thing the user asked for in the tray, if any.
    pub fn poll_action(&self) -> Option<TrayAction> {
        while let Some(id) = take_menu_event() {
            if id == self.show_id {
                return Some(TrayAction::ShowWindow);
            } else if id == self.dnd_id {
                return Some(TrayAction::ToggleDnd);
            } else if id == self.quit_id {
                return Some(TrayAction::Quit);
            } else if let Some((_, idx)) = self.line_ids.iter().find(|(lid, _)| *lid == id) {
                return Some(TrayAction::ToggleLine(*idx));
            }
        }
        ICON_CLICKED
            .swap(false, Ordering::AcqRel)
            .then_some(TrayAction::ShowWindow)
    }
}

/// What was chosen in a native menu and not taken yet, oldest first.
static CHOSEN: Mutex<VecDeque<MenuId>> = Mutex::new(VecDeque::new());
static ICON_CLICKED: AtomicBool = AtomicBool::new(false);

/// From now on a chosen menu item and a click on the icon wake the app, whatever the thread.
pub fn watch_menu_events() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let replaced = MenuEvent::set_event_handler(Some(Arc::new(|event: MenuEvent| {
            let mut chosen = CHOSEN.lock().unwrap_or_else(PoisonError::into_inner);
            chosen.push_back(event.id().clone());
            drop(chosen);
            wake();
        })));
        if replaced.is_some() {
            tracing::warn!("another handler of menu events was replaced");
        }
        TrayIconEvent::set_event_handler(Some(|event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }
            | TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } = event
            {
                ICON_CLICKED.store(true, Ordering::Release);
                wake();
            }
        }));
    });
}

/// The next item chosen in a native menu, if any.
pub fn take_menu_event() -> Option<MenuId> {
    CHOSEN
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .pop_front()
}

type BuiltTrayMenu = (Menu, MenuId, MenuId, MenuId, Vec<(MenuId, usize)>);

fn build_tray_menu(
    active_line_summary: &str,
    dnd: bool,
    lines: &[TrayLineItem],
) -> crate::error::ShellResult<BuiltTrayMenu> {
    let menu = Menu::new();
    let app = app_core::APP_NAME;
    let show_item = MenuItem::new(format!("Open {app}"), true, None);
    let status_item = MenuItem::new(active_line_summary, false, None);
    let dnd_item = CheckMenuItem::new("Do Not Disturb", true, dnd, None);
    let version_item = MenuItem::new(format!("{app} v{}", env!("CARGO_PKG_VERSION")), false, None);
    let quit_item = MenuItem::new(format!("Quit {app}"), true, None);

    let line_checks: Vec<CheckMenuItem> = lines
        .iter()
        .map(|l| {
            let title = if l.extension.is_empty() {
                l.label.clone()
            } else {
                format!("{} · {}", l.label, l.extension)
            };
            CheckMenuItem::new(title, true, l.enabled, None)
        })
        .collect();
    let line_ids: Vec<(MenuId, usize)> = line_checks
        .iter()
        .enumerate()
        .map(|(idx, item)| (item.id().clone(), idx))
        .collect();

    let sep1 = PredefinedMenuItem::separator();
    let sep2 = PredefinedMenuItem::separator();
    let sep3 = PredefinedMenuItem::separator();

    let to_err = |err: tray_icon::menu::Error| crate::error::ShellError::Tray(err.to_string());
    menu.append(&show_item).map_err(to_err)?;
    menu.append(&status_item).map_err(to_err)?;
    menu.append(&sep1).map_err(to_err)?;
    menu.append(&dnd_item).map_err(to_err)?;
    if !line_checks.is_empty() {
        let lines_submenu = Submenu::new("Lines", true);
        for item in &line_checks {
            lines_submenu.append(item).map_err(to_err)?;
        }
        menu.append(&sep2).map_err(to_err)?;
        menu.append(&lines_submenu).map_err(to_err)?;
    }
    menu.append(&sep3).map_err(to_err)?;
    menu.append(&version_item).map_err(to_err)?;
    menu.append(&quit_item).map_err(to_err)?;

    Ok((
        menu,
        show_item.id().clone(),
        dnd_item.id().clone(),
        quit_item.id().clone(),
        line_ids,
    ))
}

/// Generates a crisp 32x32 tray icon (monochrome circle-handset on macOS, color circle on Windows/Linux).
fn build_tray_icon() -> crate::error::ShellResult<Icon> {
    const SIZE: u32 = 32;
    let monochrome = cfg!(target_os = "macos");
    let rgba = crate::backend::icon::render_tray_icon_rgba(SIZE, monochrome);
    Icon::from_rgba(rgba, SIZE, SIZE).map_err(|err| crate::error::ShellError::Tray(err.to_string()))
}
