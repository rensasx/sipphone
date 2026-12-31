//! The native dialer menu, shared by macOS and Windows; only the call that shows it differs.

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use tray_icon::menu::{CheckMenuItem, ContextMenu, Menu, MenuItem, PredefinedMenuItem, Submenu};

use super::{DialMenuLabels, DialMenuLine};
use crate::backend::tray::{take_menu_event, watch_menu_events};
use crate::screen::ScreenAction;
use app_core::AppAction;

pub const HAS_NATIVE_DIAL_MENU: bool = true;

/// Shows a native OS context menu at the cursor on macOS (`NSMenu`) and Windows (`HMENU`).
/// Returns `Some(action)` when the user selects an item, or `None` if cancelled/unsupported.
pub fn show_native_dial_menu(
    window: &dyn HasWindowHandle,
    has_input: bool,
    lines: &[DialMenuLine],
    labels: DialMenuLabels,
) -> Option<ScreenAction> {
    let paste_item = MenuItem::with_id("dial.paste", labels.paste, true, None);
    let paste_call_item = MenuItem::with_id("dial.paste_call", labels.paste_call, true, None);
    let copy_item = MenuItem::with_id("dial.copy", labels.copy, has_input, None);
    let clear_item = MenuItem::with_id("dial.clear", labels.clear, has_input, None);

    let active_sub = Submenu::new(labels.active_line, true);
    for (idx, line) in lines.iter().enumerate().filter(|(_, l)| l.enabled) {
        let item = CheckMenuItem::with_id(
            format!("dial.line.select.{idx}"),
            &line.title,
            true,
            line.active,
            None,
        );
        if let Err(err) = active_sub.append(&item) {
            tracing::warn!(%err, "failed to append active line menu item");
        }
    }

    let toggle_sub = Submenu::new(labels.lines_toggle, true);
    for (idx, line) in lines.iter().enumerate() {
        let item = CheckMenuItem::with_id(
            format!("dial.line.toggle.{idx}"),
            &line.title,
            true,
            line.enabled,
            None,
        );
        if let Err(err) = toggle_sub.append(&item) {
            tracing::warn!(%err, "failed to append toggle line menu item");
        }
    }

    let menu = Menu::new();
    if let Err(err) = menu.append_items(&[
        &paste_item,
        &paste_call_item,
        &PredefinedMenuItem::separator(),
        &copy_item,
        &clear_item,
        &PredefinedMenuItem::separator(),
        &active_sub,
        &toggle_sub,
    ]) {
        tracing::warn!(%err, "failed to populate dial context menu");
    }

    watch_menu_events();
    let picked = match window.window_handle().map(|handle| handle.as_raw()) {
        #[cfg(target_os = "macos")]
        Ok(RawWindowHandle::AppKit(appkit)) if objc2::MainThreadMarker::new().is_some() => {
            // SAFETY: `window` is borrowed, so its view is alive, and this is the main thread.
            unsafe { menu.show_context_menu_for_nsview(appkit.ns_view.as_ptr(), None) }
        }
        #[cfg(target_os = "windows")]
        Ok(RawWindowHandle::Win32(win32)) => {
            // SAFETY: `window` is borrowed, so its handle is valid.
            unsafe { menu.show_context_menu_for_hwnd(win32.hwnd.get(), None) }
        }
        _ => false,
    };

    if !picked {
        return None;
    }

    while let Some(chosen) = take_menu_event() {
        let id = chosen.as_ref();
        match id {
            "dial.paste" => return Some(ScreenAction::PasteToDialer),
            "dial.paste_call" => return Some(ScreenAction::PasteAndCall),
            "dial.copy" => return Some(ScreenAction::CopyDialInput),
            "dial.clear" => return Some(ScreenAction::ClearDial),
            _ => {
                if let Some(rest) = id.strip_prefix("dial.line.select.")
                    && let Ok(idx) = rest.parse::<usize>()
                {
                    return Some(ScreenAction::App(AppAction::SelectLine(idx)));
                }
                if let Some(rest) = id.strip_prefix("dial.line.toggle.")
                    && let Ok(idx) = rest.parse::<usize>()
                {
                    return Some(ScreenAction::App(AppAction::ToggleLineEnabled(idx)));
                }
            }
        }
    }

    None
}
