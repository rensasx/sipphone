//! Copies of the user's files as another version of the app wrote them, next to the file itself:
//! `lines.toml.old-20261228-193000`. They may hold passwords, so they are private and do not stay
//! for ever. No other file is ever touched.

use std::fs;
use std::path::Path;

use chrono::{Duration, NaiveDateTime};

use crate::private_file;
use crate::{AppError, AppResult};

const MARK: &str = ".old-";
const TIME: &str = "%Y%m%d-%H%M%S";

/// Keeps `text`, which was in `file`, and returns the name of the copy.
pub(crate) fn keep(file: &Path, text: &str, now: NaiveDateTime) -> AppResult<String> {
    let name = format!("{}{}", start_of_name(file)?, now.format(TIME));
    private_file::write(&file.with_file_name(&name), text)?;
    Ok(name)
}

/// Removes the copies of `file` that are at least `days` old.
pub(crate) fn remove_older(file: &Path, days: u32, now: NaiveDateTime) -> AppResult<()> {
    let start = start_of_name(file)?;
    let oldest = now.checked_sub_signed(Duration::days(i64::from(days)));
    let (Some(oldest), Some(dir)) = (oldest, file.parent()) else {
        return Ok(());
    };
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let name = entry.file_name();
        let made = name
            .to_str()
            .and_then(|name| name.strip_prefix(&start))
            .and_then(|time| NaiveDateTime::parse_from_str(time, TIME).ok());
        if made.is_some_and(|made| made <= oldest) {
            fs::remove_file(entry.path())?;
        }
    }
    Ok(())
}

fn start_of_name(file: &Path) -> AppResult<String> {
    let name = file.file_name().ok_or(AppError::NoDataDir)?;
    Ok(format!("{}{MARK}", name.to_string_lossy()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(day: u32) -> NaiveDateTime {
        let date = chrono::NaiveDate::from_ymd_opt(2026, 12, day).expect("date");
        date.and_hms_opt(12, 0, 0).expect("time")
    }

    #[test]
    fn copies_go_when_they_are_old_and_nothing_else_does() {
        let dir = std::env::temp_dir().join(format!("sipphone-old-copies-{}", std::process::id()));
        fs::create_dir_all(&dir).expect("temp dir");
        let file = dir.join("lines.toml");
        let first = keep(&file, "one", day(1)).expect("copy");
        let second = keep(&file, "two", day(9)).expect("copy");
        assert_eq!(first, "lines.toml.old-20261201-120000");
        let others = [
            "lines.toml",
            "lines.toml.bak-20200101-000000",
            "lines.toml.old-mine",
            "config.toml.old-20200101-000000",
        ];
        for name in others {
            fs::write(dir.join(name), "").expect("other file");
        }

        remove_older(&file, 30, day(20)).expect("clean");
        assert!(dir.join(&first).exists(), "not old yet");
        remove_older(&file, 11, day(12)).expect("clean");
        assert!(!dir.join(&first).exists() && dir.join(&second).exists());
        remove_older(&file, u32::MAX, day(12)).expect("clean");
        assert!(dir.join(&second).exists());
        remove_older(&file, 0, day(12)).expect("clean");
        assert!(!dir.join(&second).exists(), "0 keeps none");
        assert!(others.iter().all(|name| dir.join(name).exists()));
        fs::remove_dir_all(dir).expect("cleanup");
    }
}
