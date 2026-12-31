//! macOS and Windows always show the tray, and mobile never uses one: nothing to watch.

pub const WATCHES_TRAY: bool = false;

pub fn query_tray_visible() -> Option<bool> {
    None
}
