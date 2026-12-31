//! The whole window as text, for support: the phone first, then every row of the call. In English
//! whatever the language of the window is, like the rest of what support gets.

use super::rows::sections;
use crate::screen::support_info;
use crate::ui::i18n;
use app_core::{AppState, Language};

/// `None` before the first report of the call.
pub fn report(app: &AppState, call_id: u64) -> Option<String> {
    let statistics = app.call_statistics(call_id)?;
    let s = &i18n::strings(Language::En).statistics;
    let mut report = support_info(app);
    for (title, lines) in sections(statistics, None, s) {
        report.push_str(&format!("\n{title}\n"));
        for line in lines {
            // A fingerprint stands on two lines in the window only.
            let value = line.value.replace('\n', "");
            report.push_str(&format!("  {}: {value}\n", line.label));
        }
    }
    Some(report)
}
