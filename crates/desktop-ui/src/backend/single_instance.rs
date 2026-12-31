//! One running app for each data folder. A second one would register the same lines again and write
//! over the same files, so it asks the first to show its window, and ends.
//!
//! The OS holds the lock and drops it however the app ends, so a crash never locks the user out.
//! The request goes through a port of this computer only, because every OS has that; its number is
//! in a file beside the lock.

use std::fs::{self, File, TryLockError};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use super::wake::wake;

const LOCK_FILE: &str = "instance.lock";
const PORT_FILE: &str = "instance.port";
/// What the second app sends; anything else that connects is ignored.
const SHOW_REQUEST: &[u8] = b"show the window of the softphone\n";
const REQUEST_TIMEOUT: Duration = Duration::from_secs(1);
/// The first app may still be starting: how often the second asks, and how long it waits between.
const ASK_ATTEMPTS: u32 = 10;
const ASK_PAUSE: Duration = Duration::from_millis(200);

static SHOW_REQUESTED: AtomicBool = AtomicBool::new(false);

/// Whether this app may run.
pub enum Claim {
    /// It is the only one for as long as the lock is kept.
    Only(InstanceLock),
    /// Another one runs and was asked to show its window.
    Taken,
}

/// Keeps other apps out until it is dropped.
pub struct InstanceLock {
    _file: File,
}

/// Claims the data folder, or asks the app that has it to show its window.
pub fn claim(data_dir: &Path) -> io::Result<Claim> {
    fs::create_dir_all(data_dir)?;
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(data_dir.join(LOCK_FILE))?;
    let port_file = data_dir.join(PORT_FILE);
    match file.try_lock() {
        Ok(()) => {
            // The lock is what matters: without the port a second app still ends, only silently.
            if let Err(err) = listen(&port_file) {
                tracing::warn!(%err, "a second start will not show the window");
            }
            Ok(Claim::Only(InstanceLock { _file: file }))
        }
        Err(TryLockError::WouldBlock) => {
            if let Err(err) = ask_to_show(&port_file) {
                tracing::warn!(%err, "the running app did not take the request to show its window");
            }
            Ok(Claim::Taken)
        }
        Err(TryLockError::Error(err)) => Err(err),
    }
}

/// A second app was started since the last call.
pub fn take_show_requested() -> bool {
    SHOW_REQUESTED.swap(false, Ordering::AcqRel)
}

fn listen(port_file: &Path) -> io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    fs::write(port_file, listener.local_addr()?.port().to_string())?;
    // Sleeps in `accept` until somebody connects.
    thread::Builder::new()
        .name(String::from("single-instance"))
        .spawn(move || {
            for stream in listener.incoming() {
                match stream.and_then(|stream| is_show_request(&stream)) {
                    Ok(true) => {
                        SHOW_REQUESTED.store(true, Ordering::Release);
                        wake();
                    }
                    Ok(false) => tracing::debug!("an unknown request on the port of the app"),
                    Err(err) => {
                        tracing::debug!(%err, "a failed request on the port of the app");
                        // An error of `accept` itself could repeat at once.
                        thread::sleep(ASK_PAUSE);
                    }
                }
            }
        })?;
    Ok(())
}

fn is_show_request(mut stream: &TcpStream) -> io::Result<bool> {
    // For the whole request: whoever sends one byte at a time must not keep the next one waiting.
    let until = Instant::now() + REQUEST_TIMEOUT;
    let mut request = [0; SHOW_REQUEST.len()];
    let mut heard = 0;
    while heard < request.len() {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::Error::from(io::ErrorKind::TimedOut));
        }
        stream.set_read_timeout(Some(left))?;
        match stream.read(&mut request[heard..])? {
            0 => return Err(io::Error::from(io::ErrorKind::UnexpectedEof)),
            more => heard += more,
        }
    }
    let known = request == SHOW_REQUEST;
    if known {
        // The answer tells the second app that this port is still ours.
        stream.write_all(SHOW_REQUEST)?;
    }
    Ok(known)
}

fn ask_to_show(port_file: &Path) -> io::Result<()> {
    let mut last = Ok(());
    for attempt in 0..ASK_ATTEMPTS {
        if attempt > 0 {
            thread::sleep(ASK_PAUSE);
        }
        last = ask_once(port_file);
        if last.is_ok() {
            break;
        }
    }
    last
}

fn ask_once(port_file: &Path) -> io::Result<()> {
    let port: u16 = fs::read_to_string(port_file)?
        .trim()
        .parse()
        .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    let address = (Ipv4Addr::LOCALHOST, port).into();
    let mut stream = TcpStream::connect_timeout(&address, REQUEST_TIMEOUT)?;
    stream.set_read_timeout(Some(REQUEST_TIMEOUT))?;
    stream.set_write_timeout(Some(REQUEST_TIMEOUT))?;
    stream.write_all(SHOW_REQUEST)?;
    let mut answer = [0; SHOW_REQUEST.len()];
    stream.read_exact(&mut answer)?;
    if answer == SHOW_REQUEST {
        Ok(())
    } else {
        Err(io::Error::from(io::ErrorKind::InvalidData))
    }
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::net::{Ipv4Addr, TcpStream};

    use super::*;

    fn wait_for_request() -> bool {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(5) {
            if take_show_requested() {
                return true;
            }
            thread::sleep(Duration::from_millis(5));
        }
        false
    }

    /// One test, because the request is a flag of the whole process.
    #[test]
    fn a_second_app_shows_the_first_and_never_runs_beside_it() {
        let dir = std::env::temp_dir().join(format!("single-instance-{}", std::process::id()));
        let other_dir = dir.join("other");
        let first = claim(&dir).unwrap();
        assert!(matches!(first, Claim::Only(_)));
        assert!(!take_show_requested());

        // A stranger on the port changes nothing, and the app still listens afterwards.
        let port: u16 = fs::read_to_string(dir.join(PORT_FILE))
            .unwrap()
            .parse()
            .unwrap();
        let mut stranger = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        stranger
            .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .unwrap();
        assert!(stranger.read_exact(&mut [0; 1]).is_err());
        assert!(!take_show_requested());

        // Neither does one that sends the right words, but one byte at a time.
        let mut slow = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        let sending = thread::spawn(move || {
            let started = Instant::now();
            for byte in SHOW_REQUEST {
                if slow.write_all(&[*byte]).is_err() {
                    break;
                }
                thread::sleep(REQUEST_TIMEOUT / 8);
            }
            started.elapsed()
        });

        assert!(matches!(claim(&dir).unwrap(), Claim::Taken));
        assert!(wait_for_request());
        assert!(sending.join().unwrap() < 3 * REQUEST_TIMEOUT, "cut off");
        // Another data folder is another phone.
        assert!(matches!(claim(&other_dir).unwrap(), Claim::Only(_)));

        // The files that are left do not keep the next app out.
        drop(first);
        assert!(matches!(claim(&dir).unwrap(), Claim::Only(_)));
        fs::remove_dir_all(&dir).unwrap();
    }
}
