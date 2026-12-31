//! Reads a file that the user, or a backup, has named: it may be anything, also one that never ends.

use std::fs::{self, File};
use std::io::{self, Read as _};
use std::path::Path;

/// The whole file, which has to be an ordinary one of at most `most` bytes.
pub fn read(path: &Path, most: u64) -> io::Result<Vec<u8>> {
    // Opening a pipe would wait for somebody who writes, and a device has no end.
    let about = fs::metadata(path)?;
    if !about.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a file"));
    }
    let too_large = || io::Error::new(io::ErrorKind::FileTooLarge, "the file is too large");
    if about.len() > most {
        return Err(too_large());
    }
    // Room for all of it: growing would leave copies of a key or a password in memory.
    let room = usize::try_from(about.len()).map_err(|_| too_large())?;
    let mut bytes = Vec::with_capacity(room + 1);
    File::open(path)?.take(most + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > most {
        return Err(too_large());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_ordinary_file_of_a_sensible_size_is_read() {
        let dir = std::env::temp_dir().join(format!("sipphone-outside-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("ca.pem");
        fs::write(&path, b"1234").unwrap();
        assert_eq!(read(&path, 4).unwrap(), b"1234");
        assert_eq!(
            read(&path, 3).unwrap_err().kind(),
            io::ErrorKind::FileTooLarge
        );
        let folder = read(&dir, 4).unwrap_err();
        assert_eq!(folder.kind(), io::ErrorKind::InvalidInput);
        let missing = read(&dir.join("none"), 4).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
        fs::remove_dir_all(&dir).unwrap();
    }

    /// Reading it to its end would take all of the memory.
    #[cfg(unix)]
    #[test]
    fn a_device_is_not_a_file() {
        let endless = read(Path::new("/dev/zero"), 4).unwrap_err();
        assert_eq!(endless.kind(), io::ErrorKind::InvalidInput);
    }
}
