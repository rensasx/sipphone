//! Moments and lengths of time in words.

use chrono::{DateTime, Local};

use crate::ui::i18n::Strings;

const TIME_FORMAT: &str = "%H:%M";
const DAY_AND_TIME_FORMAT: &str = "%m-%d %H:%M";

/// A moment given in seconds since the Unix epoch, in local time.
pub fn local_time(epoch_secs: u64) -> Option<DateTime<Local>> {
    let secs = i64::try_from(epoch_secs).ok()?;
    Some(DateTime::from_timestamp(secs, 0)?.with_timezone(&Local))
}

/// "until 15:40", with the date if that is another day.
pub fn until(epoch_secs: Option<u64>, s: &'static Strings) -> Option<String> {
    let end = local_time(epoch_secs?)?;
    let is_today = end.date_naive() == Local::now().date_naive();
    let format = if is_today {
        TIME_FORMAT
    } else {
        DAY_AND_TIME_FORMAT
    };
    let time = end.format(format).to_string();
    Some(s.status.until.replace("{time}", &time))
}

/// How long something lasts; 0: until it is ended.
pub fn length(minutes: u32, s: &'static Strings) -> String {
    match minutes {
        0 => s.status.until_ended.to_owned(),
        whole if whole % 60 == 0 => format!("{} {}", whole / 60, s.status.hours),
        part => format!("{part} {}", s.status.minutes),
    }
}
