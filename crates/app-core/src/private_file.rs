//! Files of the user that nobody else on the computer may read. They get that right when they are
//! created, not after something has been written into them.

use std::fs::{File, OpenOptions};
use std::io::Write as _;
use std::path::Path;

use crate::AppResult;

/// Only its owner reads and writes the file. On Windows the user's folders already see to that.
#[cfg(unix)]
const OWNER_ONLY: u32 = 0o600;

/// Opens an empty file for writing and reading back; one that exists is emptied.
pub(crate) fn create(path: &Path) -> AppResult<File> {
    let file = open(path)?;
    file.set_len(0)?;
    Ok(file)
}

/// Writes the whole file and waits until it is on the disk, so a power cut after it leaves no empty file.
pub(crate) fn write(path: &Path, text: &str) -> AppResult<()> {
    let mut file = create(path)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    Ok(())
}

/// Makes sure that the file exists and is private; what is in it stays.
pub(crate) fn claim(path: &Path) -> AppResult<()> {
    open(path)?;
    Ok(())
}

fn open(path: &Path) -> AppResult<File> {
    let mut options = OpenOptions::new();
    options.create(true).truncate(false).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
        let file = options.mode(OWNER_ONLY).open(path)?;
        // One left by an older version may be open to everybody.
        file.set_permissions(std::fs::Permissions::from_mode(OWNER_ONLY))?;
        Ok(file)
    }
    #[cfg(not(unix))]
    Ok(options.open(path)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn folder(name: &str) -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("sipphone-private-{name}-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_file_is_written_whole_and_claiming_keeps_what_is_in_it() {
        let dir = folder("content");
        let path = dir.join("file.txt");
        write(&path, "a long first text").unwrap();
        write(&path, "short").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "short");
        claim(&path).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "short");
        fs::remove_dir_all(dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn only_the_owner_may_read_new_files_and_those_of_older_versions() {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
        let dir = folder("mode");
        let new = dir.join("new.txt");
        write(&new, "x").unwrap();
        assert_eq!(mode(&new), 0o600);

        for (name, open_it) in [
            ("written", (|p: &Path| write(p, "y").unwrap()) as fn(&Path)),
            ("claimed", |p: &Path| claim(p).unwrap()),
        ] {
            let old = dir.join(name);
            fs::write(&old, "x").unwrap();
            fs::set_permissions(&old, fs::Permissions::from_mode(0o644)).unwrap();
            open_it(&old);
            assert_eq!(mode(&old), 0o600, "{name}");
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
