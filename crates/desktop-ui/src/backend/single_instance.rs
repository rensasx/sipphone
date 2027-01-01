//! One running app for each data folder. A second one would register the same lines again and write
//! over the same files, so it asks the first to show its window, and ends. An installer that is
//! about to replace the program asks it to quit the same way.
//!
//! The OS holds the lock and drops it however the app ends, so a crash never locks the user out.
//! The request goes through a port of this computer only, because every OS has that; its number is
//! in a file beside the lock, with a key that only this user can read and every request must bear, or
//! another user of the computer could have the app quit.

use std::fs::{self, File, TryLockError};
use std::hash::{BuildHasher, RandomState};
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
const SHOW_REQUEST: &[u8; REQUEST_LEN] = b"show the window of the softphone\n";
const QUIT_REQUEST: &[u8; REQUEST_LEN] = b"quit, so the setup may go ahead!\n";
const REQUEST_LEN: usize = 33;
/// The key, in hexadecimal digits, and a whole request: the key and what is asked.
const KEY_LEN: usize = 32;
const MESSAGE_LEN: usize = KEY_LEN + REQUEST_LEN;
/// How long a quit may take: the app hangs up and unregisters first.
const QUIT_TIMEOUT: Duration = Duration::from_secs(20);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(1);
/// The first app may still be starting: how often the second asks, and how long it waits between.
const ASK_ATTEMPTS: u32 = 10;
const ASK_PAUSE: Duration = Duration::from_millis(200);

static SHOW_REQUESTED: AtomicBool = AtomicBool::new(false);
static QUIT_ASKED: AtomicBool = AtomicBool::new(false);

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
            if let Err(err) = ask(&port_file, SHOW_REQUEST) {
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

/// Whether the app runs with this data folder.
pub fn is_running(data_dir: &Path) -> io::Result<bool> {
    let file = match File::options().write(true).open(data_dir.join(LOCK_FILE)) {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(err),
    };
    // A lock taken here is dropped with the file at once.
    match file.try_lock() {
        Ok(()) => Ok(false),
        Err(TryLockError::WouldBlock) => Ok(true),
        Err(TryLockError::Error(err)) => Err(err),
    }
}

/// Asks the running app to quit and waits until it has.
pub fn ask_to_quit(data_dir: &Path) -> io::Result<()> {
    ask(&data_dir.join(PORT_FILE), QUIT_REQUEST)?;
    let until = Instant::now() + QUIT_TIMEOUT;
    while is_running(data_dir)? {
        if Instant::now() >= until {
            return Err(io::Error::from(io::ErrorKind::TimedOut));
        }
        thread::sleep(ASK_PAUSE);
    }
    Ok(())
}

/// Another app asked this one to quit since the last call.
pub fn take_quit_asked() -> bool {
    QUIT_ASKED.swap(false, Ordering::AcqRel)
}

fn listen(port_file: &Path) -> io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let key = new_key();
    let port = listener.local_addr()?.port();
    write_private(port_file, &format!("{port} {key}"))?;
    // Sleeps in `accept` until somebody connects.
    thread::Builder::new()
        .name(String::from("single-instance"))
        .spawn(move || {
            for stream in listener.incoming() {
                match stream.and_then(|stream| read_request(&stream, &key)) {
                    Ok(Some(requested)) => {
                        requested.store(true, Ordering::Release);
                        wake();
                    }
                    Ok(None) => tracing::debug!("an unknown request on the port of the app"),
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

/// Unpredictable to others: the standard library seeds its hashers from the random of the OS.
fn new_key() -> String {
    let word = || RandomState::new().hash_one(0u8);
    format!("{:016x}{:016x}", word(), word())
}

/// Writes a new file that only this user can read.
fn write_private(path: &Path, text: &str) -> io::Result<()> {
    // Anew, so that a file left by an older version does not keep its permissions.
    match fs::remove_file(path) {
        Ok(()) => {}
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    let mut options = File::options();
    options.write(true).create_new(true);
    // On Windows the folder of the user's data is closed to other users already.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)?.write_all(text.as_bytes())
}

/// The flag of what was asked for, if anything known was, with our key.
fn read_request(mut stream: &TcpStream, key: &str) -> io::Result<Option<&'static AtomicBool>> {
    // For the whole request: whoever sends one byte at a time must not keep the next one waiting.
    let until = Instant::now() + REQUEST_TIMEOUT;
    let mut message = [0; MESSAGE_LEN];
    let mut heard = 0;
    while heard < message.len() {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::Error::from(io::ErrorKind::TimedOut));
        }
        stream.set_read_timeout(Some(left))?;
        match stream.read(&mut message[heard..])? {
            0 => return Err(io::Error::from(io::ErrorKind::UnexpectedEof)),
            more => heard += more,
        }
    }
    let (theirs, request) = message.split_at(KEY_LEN);
    let requested = match request {
        _ if theirs != key.as_bytes() => return Ok(None),
        asked if asked == SHOW_REQUEST => &SHOW_REQUESTED,
        asked if asked == QUIT_REQUEST => &QUIT_ASKED,
        _ => return Ok(None),
    };
    // The answer tells the second app that this port is still ours.
    stream.write_all(&message)?;
    Ok(Some(requested))
}

fn ask(port_file: &Path, request: &[u8; REQUEST_LEN]) -> io::Result<()> {
    let mut last = Ok(());
    for attempt in 0..ASK_ATTEMPTS {
        if attempt > 0 {
            thread::sleep(ASK_PAUSE);
        }
        last = ask_once(port_file, request);
        if last.is_ok() {
            break;
        }
    }
    last
}

fn ask_once(port_file: &Path, request: &[u8; REQUEST_LEN]) -> io::Result<()> {
    let (port, key) = read_port_file(port_file)?;
    let message = [key.as_bytes(), request].concat();
    let address = (Ipv4Addr::LOCALHOST, port).into();
    let mut stream = TcpStream::connect_timeout(&address, REQUEST_TIMEOUT)?;
    stream.set_read_timeout(Some(REQUEST_TIMEOUT))?;
    stream.set_write_timeout(Some(REQUEST_TIMEOUT))?;
    stream.write_all(&message)?;
    let mut answer = [0; MESSAGE_LEN];
    stream.read_exact(&mut answer)?;
    if answer[..] == message[..] {
        Ok(())
    } else {
        Err(io::Error::from(io::ErrorKind::InvalidData))
    }
}

/// The port of the running app and its key.
fn read_port_file(port_file: &Path) -> io::Result<(u16, String)> {
    let text = fs::read_to_string(port_file)?;
    let mut words = text.split_whitespace();
    match (
        words.next().and_then(|port| port.parse().ok()),
        words.next(),
    ) {
        (Some(port), Some(key)) => Ok((port, key.to_owned())),
        _ => Err(io::Error::from(io::ErrorKind::InvalidData)),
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
        let (port, key) = read_port_file(&dir.join(PORT_FILE)).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dir.join(PORT_FILE)).unwrap().permissions();
            assert_eq!(mode.mode() & 0o777, 0o600);
        }
        let mut stranger = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        stranger
            .write_all(b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .unwrap();
        assert!(stranger.read_exact(&mut [0; 1]).is_err());
        assert!(!take_show_requested());

        // Nor does the right request with another key.
        let mut guesser = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        guesser
            .write_all(&[[b'0'; KEY_LEN].as_slice(), QUIT_REQUEST].concat())
            .unwrap();
        assert!(guesser.read_exact(&mut [0; 1]).is_err());
        assert!(!take_quit_asked());

        // Neither does one that sends the right words, but one byte at a time.
        let mut slow = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        let sending = thread::spawn(move || {
            let started = Instant::now();
            for byte in [key.as_bytes(), SHOW_REQUEST].concat() {
                if slow.write_all(&[byte]).is_err() {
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

        // The setup asks it to quit and goes on only when it has.
        assert!(is_running(&dir).unwrap());
        assert!(!is_running(&dir.join("never used")).unwrap());
        let quitting = thread::spawn(move || {
            while !take_quit_asked() {
                thread::sleep(Duration::from_millis(5));
            }
            drop(first);
        });
        ask_to_quit(&dir).unwrap();
        assert!(!is_running(&dir).unwrap());
        quitting.join().unwrap();

        // The files that are left do not keep the next app out.
        assert!(matches!(claim(&dir).unwrap(), Claim::Only(_)));
        fs::remove_dir_all(&dir).unwrap();
    }
}
