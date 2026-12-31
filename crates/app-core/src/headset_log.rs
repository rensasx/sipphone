//! `headset.log`: what a USB headset sent and the shell did not understand, so that support for its
//! buttons can be added without having the headset.

use std::fs;
use std::io::Write;
use std::path::Path;

use crate::models::HeadsetSignal;
use crate::{AppError, AppResult};

const FILE_NAME: &str = "headset.log";
/// A file that is longer is started anew.
const MAX_FILE_BYTES: u64 = 256 * 1024;

fn lines(signal: &HeadsetSignal, time: &str) -> String {
    let name = signal.headset.replace(char::is_control, " ");
    let (vendor, product) = (signal.vendor, signal.product);
    let from = format!("{time} {name} ({vendor:04x}:{product:04x})");
    let mut lines = String::new();
    if let Some(descriptor) = &signal.descriptor {
        lines.push_str(&format!("{from} descriptor {}\n", hex(descriptor)));
    }
    lines.push_str(&format!("{from} report {}\n", hex(&signal.report)));
    lines
}

fn hex(bytes: &[u8]) -> String {
    let bytes: Vec<String> = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
    bytes.join(" ")
}

pub(crate) fn append(data_dir: Option<&Path>, signal: &HeadsetSignal) -> AppResult<()> {
    let dir = data_dir.ok_or(AppError::NoDataDir)?;
    fs::create_dir_all(dir)?;
    let path = dir.join(FILE_NAME);
    let is_full = fs::metadata(&path).is_ok_and(|file| file.len() > MAX_FILE_BYTES);
    let mut file = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(!is_full)
        .truncate(is_full)
        .open(&path)?;
    let time = chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string();
    file.write_all(lines(signal, &time).as_bytes())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signal() -> HeadsetSignal {
        HeadsetSignal {
            headset: String::from("Head\nset"),
            vendor: 0x047F,
            product: 0xC024,
            report: vec![0x1F, 0x01],
            descriptor: Some(vec![0x05, 0x0B]),
        }
    }

    #[test]
    fn a_signal_is_written_so_that_it_can_be_read_by_people() {
        assert_eq!(
            lines(&signal(), "12:00"),
            "12:00 Head set (047f:c024) descriptor 05 0b\n12:00 Head set (047f:c024) report 1f 01\n"
        );
    }

    #[test]
    fn signals_are_added_until_the_file_is_full() {
        let dir = std::env::temp_dir().join(format!("sipphone-headset-log-{}", std::process::id()));
        let read = || fs::read_to_string(dir.join(FILE_NAME)).expect("the file");
        append(Some(&dir), &signal()).expect("written");
        append(Some(&dir), &signal()).expect("written");
        assert_eq!(read().lines().count(), 4);

        let full = vec![b'x'; MAX_FILE_BYTES as usize + 1];
        fs::write(dir.join(FILE_NAME), full).expect("written");
        append(Some(&dir), &signal()).expect("written");
        assert_eq!(read().lines().count(), 2);
        fs::remove_dir_all(&dir).expect("removed");
    }
}
