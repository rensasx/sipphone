//! No global menu bar outside macOS.

use super::AppMenuLabels;
use crate::error::ShellResult;

pub struct AppMenu;

impl AppMenu {
    pub fn install(_app_name: &str, _labels: AppMenuLabels) -> ShellResult<Self> {
        Ok(Self)
    }
}
