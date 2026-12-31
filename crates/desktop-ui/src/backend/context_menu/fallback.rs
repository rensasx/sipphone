//! No native dialer menu: Linux and mobile use the in-app popover.

use raw_window_handle::HasWindowHandle;

use super::{DialMenuLabels, DialMenuLine};
use crate::screen::ScreenAction;

pub const HAS_NATIVE_DIAL_MENU: bool = false;

pub fn show_native_dial_menu(
    _window: &dyn HasWindowHandle,
    _has_input: bool,
    _lines: &[DialMenuLine],
    _labels: DialMenuLabels,
) -> Option<ScreenAction> {
    None
}
