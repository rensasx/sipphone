//! Mobile OSes have no tray.

use super::{TrayAction, TrayLineItem};

/// Mobile no-op tray stub.
pub struct AppTray;

impl AppTray {
    pub fn init(
        _active_line_summary: &str,
        _dnd: bool,
        _lines: &[TrayLineItem],
    ) -> crate::error::ShellResult<Self> {
        Ok(Self)
    }

    pub fn update_menu(
        &mut self,
        _active_line_summary: &str,
        _dnd: bool,
        _lines: &[TrayLineItem],
    ) -> crate::error::ShellResult<()> {
        Ok(())
    }

    pub fn poll_action(&self) -> Option<TrayAction> {
        None
    }
}
