//! The wrapper of the Linux package (`scripts/linux/launch.sh`), run with stand-ins for the tools of
//! the system, so that what it decides does not depend on the machine of the test.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{fs, io};

/// Far more than a pipe holds: a wrapper that stops reading early must not change the answer.
const OTHER_LIBRARIES: usize = 5_000;

fn program(path: &Path, text: &str) -> io::Result<()> {
    fs::write(path, text)?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o755))
}

/// Runs `--check` on a system whose library cache starts with `libraries`.
fn check(name: &str, libraries: &str) -> io::Result<(bool, String)> {
    let dir: PathBuf = std::env::temp_dir().join(format!("launcher-{}-{name}", std::process::id()));
    fs::create_dir_all(&dir)?;
    let launcher = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/linux/launch.sh");
    fs::copy(launcher, dir.join("launcher"))?;
    program(&dir.join("sipPhone.bin"), "#!/bin/sh\n")?;
    program(&dir.join("ldd"), "#!/bin/sh\n")?;
    let others: String = (0..OTHER_LIBRARIES)
        .map(|n| format!("\tlibother{n}.so.1 (libc6) => /usr/lib/libother{n}.so.1\n"))
        .collect();
    fs::write(dir.join("cache"), format!("{libraries}{others}"))?;
    program(
        &dir.join("ldconfig"),
        &format!("#!/bin/sh\ncat '{}'\n", dir.join("cache").display()),
    )?;
    let path = format!(
        "{}:{}",
        dir.display(),
        std::env::var("PATH").map_err(io::Error::other)?
    );
    let output = Command::new("bash")
        .arg(dir.join("launcher"))
        .arg("--check")
        .env("PATH", path)
        .env("SIPPHONE_OS_RELEASE", dir.join("no-such-file"))
        .env("WAYLAND_DISPLAY", "wayland-0")
        .env_remove("DBUS_SESSION_BUS_ADDRESS")
        .output()?;
    fs::remove_dir_all(&dir)?;
    let report = String::from_utf8_lossy(&output.stdout).into_owned();
    Ok((output.status.success(), report))
}

#[test]
fn a_library_that_is_there_is_never_reported_missing() -> io::Result<()> {
    let (passed, report) = check(
        "all",
        "\tlibxkbcommon.so.0 => /usr/lib/a\n\tlibwayland-client.so.0 => /usr/lib/b\n",
    )?;
    assert!(passed && report.contains("Required: OK"), "{report}");
    Ok(())
}

#[test]
fn a_library_that_is_not_there_is_named() -> io::Result<()> {
    let (passed, report) = check("missing", "\tlibwayland-client.so.0 => /usr/lib/b\n")?;
    assert!(!passed && report.contains("- xkbcommon"), "{report}");
    Ok(())
}
