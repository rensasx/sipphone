# sipPhone

**sipPhone** is a lightweight, native SIP softphone written in pure Rust. It gives you a clean desktop interface, modern call encryption, and full VoIP signaling and audio processing without relying on external C media or SIP libraries.

<div align="center">

<img src="screenshots/logo.png" width="128" alt="sipPhone logo">

[![CI](https://github.com/rensasx/sipphone/actions/workflows/ci.yml/badge.svg)](https://github.com/rensasx/sipphone/actions/workflows/ci.yml)
[![Rust](https://img.shields.io/badge/dynamic/toml?url=https://raw.githubusercontent.com/rensasx/sipphone/main/Cargo.toml&query=%24.workspace.package%5B%22rust-version%22%5D&label=rust&suffix=%2B&color=orange)](Cargo.toml)
[![License](https://img.shields.io/github/license/rensasx/sipphone)](LICENSE)

</div>

[Feature Catalog](FEATURES.md) · [Changelog](CHANGELOG.md)

| Phone | Active call | Contacts and their status |
|:---:|:---:|:---:|
| <img src="screenshots/phone.png" width="270" alt="Main window with the line, call waiting, Do Not Disturb, the last call and the dial pad"> | <img src="screenshots/active_call.png" width="270" alt="Active call with codec, call quality, volume sliders and call controls"> | <img src="screenshots/blf.png" width="270" alt="Contact list with status lamps: idle, on a call and offline"> |

---

## Project Status

**sipPhone is an early release (`v0.1.0`), and not all features have been tested in real-world use yet.** Depending on your PBX, network setup, or hardware, some features may not work as expected or may still need adjustments.

- **Desktop platforms:** So far, sipPhone has only been used interactively on **macOS**. On **Windows** and **Linux** it builds and passes its automated tests, but the app itself, with real audio hardware and headsets, has not been tried there yet.
- **Mobile platforms:** Audio support for **Android** and **iOS** exists at the engine level, though mobile app shells are not built yet.
- **Areas not yet tried in real-world setups:** DNS `NAPTR` discovery, live `TURN` relays, PBX-synced Do Not Disturb (`as-feature-event`), `PUBLISH` user statuses, mid-call network switching, moving a call between a headset and the loudspeaker, `AEC3` echo cancellation on physical loudspeakers, and a wider range of USB headset models.
- **Not implemented yet:** Mobile push notifications.

---

## What It Does

- **Calling & Conferencing:** Up to 8 concurrent calls (`max_calls`), Add Call, hold/resume, call waiting, local phone-mixed conference (`max_conference_calls`, default `3`) with per-participant mute/deafen/hangup, blind & attended transfer (`REFER` / `Replaces`), call park & retrieval, late-offer `INVITE`, early media, caller identity (`P-Asserted-Identity`, `Remote-Party-ID`, `Diversion`), answered-elsewhere detection, and **`Auto` DTMF** (RFC 4733 → SIP INFO → inband).
- **Multi-Line SIP & Network Resilience:** Register multiple accounts over `UDP`, `TCP`, `TLS`, `WSS`, or **`Auto`** (RFC 3263 NAPTR/SRV discovery with `TLS` → `UDP` → `TCP` fallback and automatic return to `TLS`); dual-stack IPv4/IPv6 + NAT64; backup registrar failover; periodic `OPTIONS` reachability checks, keep-alives, sleep/wake recovery, public IP tracking (`received`/`rport`), in-call `re-INVITE` network handoff, `100rel`/PRACK, `UPDATE`, and session timers.
- **Presence, DND & PBX Integration:** Global or per-line Do Not Disturb with timed auto-end, contact bell exceptions, and PBX sync (`as-feature-event` or feature codes); custom `PUBLISH` user status; `dialog` and `presence` BLF with directed pickup (`Replaces` or pickup code); RFC 4662 `RLMI` resource lists (`blf`, `blf-presence`, `parking`); voicemail indicator (MWI).
- **Pure-Rust Audio & Headsets:** 48 kHz audio engine with Opus (+ FEC), G.722, and G.711 (`PCMA`/`PCMU`) in per-line priority order; adaptive jitter buffer + PLC; RNNoise noise suppression; WebRTC AEC3 & AGC2 (off by default; echo cancellation turns on by itself while a call plays on the loudspeaker); 0–200% mic/speaker gain with soft limiter; dedicated ringtone device; automatic USB/Bluetooth headset routing; in-call headset ↔ loudspeaker toggle that finds the loudspeaker by itself or uses the one you choose; USB HID call buttons & LEDs; 16-bit mono WAV call recording.
- **Security & Privacy:** SDES and DTLS-SRTP (ECDSA default or RSA) with `AEAD_AES_256_GCM`, `AEAD_AES_128_GCM`, and `AES_CM_128_HMAC_SHA1_80/_32`; opt-in ICE, STUN, and TURN (`UDP`/`TCP`/`TLS`, IPv4/IPv6); TLS SPKI pinning + custom CA PEM + mTLS; OS Keychain password storage (`keyring`) + `zeroize`; hostile-input protocol hardening; zero built-in third-party server defaults.
- **Desktop UI & Call History:** Single-window or separate docked Contacts/History/Parking console, floating mini call HUD, full keyboard navigation, live per-call Expert Statistics window, bundled SQLite call history (`calls.db`) with missed-call callback tracking, English & Lithuanian UI, Light/Dark OS sync, and **Sky** theme.

For the full capability breakdown and RFC list, see [FEATURES.md](FEATURES.md).

---

## Architecture & Tech Stack

The workspace is split into three crates with strict one-way dependencies (enforced by `crates/arch-test/`):

```text
crates/desktop-ui/   ──▶   crates/app-core/   ──▶   crates/sip-core/
(Desktop UI, tray,         (AppState, AppAction,     (UI-free SIP/RTP/SRTP/ICE
 windows, i18n)             SQLite, Keychain, Jobs)   engine, audio, codecs)
```

**Core dependencies (Rust Edition 2024):**
- **GUI & desktop integration:** `iced 0.14`, `tray-icon` (`ksni` on Linux), `rfd`
- **SIP, NAT & encryption:** `rsipstack` (SIP), `dimpl` (DTLS-SRTP, patched with `vendor/dimpl-rsa.patch` for RSA certificates alongside ECDSA), `is` (ICE), `rustls`
- **Audio, codecs & headsets:** `cpal` (OS audio), `ropus` (Opus), `nanoaudio-g722`, `sonora` (WebRTC AEC3/AGC2), `nnnoiseless` (RNNoise), `hidapi` (USB HID headsets)
- **Storage & secrets:** `rusqlite` (bundled SQLite), `keyring-core` with the store of each OS (Keychain, Credential Manager, Secret Service, Android Keystore)

---

## Building from Source

### Prerequisites & Common Cargo Flags

- **Rust toolchain:** Edition 2024 / Rust 1.95+ via [`rustup`](https://rustup.rs/).
- **No external C media/SIP libraries:** SIP, RTP, SRTP, ICE, audio codecs, and sound processing are pure Rust.
- **A C compiler is still required:** Three dependencies compile C code of their own: `ring` (cryptography for `rustls`, C and assembly), SQLite (`rusqlite` with `bundled`), and, on macOS only, `hidapi` (USB headsets; pure Rust on Windows and Linux). On Linux, `cpal` also links the system ALSA library. The prerequisites below cover all of this.
- **Workspace profiles (`Cargo.toml`):** Release builds use `lto = "thin"` and `strip = "symbols"`. Dev builds compile DSP and crypto crates (`sonora*`, `ropus`, `nnnoiseless`, `crypto-bigint`, `rustfft`, etc.) at `opt-level = 3` so `cargo run` handles real-time 20 ms audio frames smoothly.

**Key Cargo flags:**

| Flag / Env | Purpose |
|---|---|
| `-p desktop-ui --bin sipPhone` | Build only the desktop application binary (`sipPhone`) |
| `--release` | Optimized build (`lto = "thin"`, stripped symbols; on Windows also hides the console window) |
| `--target <triple>` | Explicit target triple (`aarch64-apple-darwin`, `x86_64-apple-darwin`, `x86_64-pc-windows-msvc`, `x86_64-unknown-linux-gnu`) |
| `CARGO_TARGET_DIR=<dir>` | Separate build output directory (used by Linux Docker builds via `/workspace/target-linux` to avoid colliding with host artifacts) |

---

### macOS (Apple Silicon & Intel)

**Prerequisites:** macOS 12.0+ (`LSMinimumSystemVersion` 12.0) and Apple Command Line Tools:

```bash
xcode-select --install
```

**Manual compile:**

```bash
# Apple Silicon
rustup target add aarch64-apple-darwin
cargo build --release --target aarch64-apple-darwin -p desktop-ui --bin sipPhone

# Intel
rustup target add x86_64-apple-darwin
cargo build --release --target x86_64-apple-darwin -p desktop-ui --bin sipPhone
```

**Automated `.dmg` packaging (Mac host only):**

```bash
scripts/build-release.sh macos
```

Creates `dist/sipPhone-<version>-macos-<arch>.dmg` with `sipPhone.app` (generated `.icns`, `Info.plist`, ad-hoc `codesign --force --deep --sign -`), an `/Applications` symlink, and a Finder-arranged install window. On the first run, macOS asks for permission for the terminal to control Finder. Packages are ad-hoc signed (not notarized).

---

### Windows (`x86_64-pc-windows-msvc`)

`crates/desktop-ui/build.rs` embeds a multi-resolution `.ico` and PE version metadata via `winresource`. Release builds hide the console window (`windows_subsystem = "windows"`); logs can still be redirected with `sipPhone.exe > log.txt`.

#### Option A — Native build on Windows

**Prerequisites:** Rust (`x86_64-pc-windows-msvc` toolchain) and Visual Studio Build Tools (*Desktop development with C++*).

```powershell
rustup target add x86_64-pc-windows-msvc
cargo build --release --target x86_64-pc-windows-msvc -p desktop-ui --bin sipPhone
```

To package `dist/sipPhone-<version>-windows-x64.zip` from Git Bash / MSYS2:

```bash
scripts/build-release.sh windows
```

#### Option B — Cross-compile from macOS or Linux

**Prerequisites:** `llvm` + `lld` and `cargo-xwin`:

```bash
# macOS (via Homebrew)
brew install llvm lld
export PATH="$(brew --prefix llvm)/bin:$(brew --prefix lld)/bin:$PATH"

# Debian / Ubuntu
sudo apt-get update && sudo apt-get install -y clang lld llvm

# Install cargo-xwin
cargo install --locked cargo-xwin
rustup target add x86_64-pc-windows-msvc
```

**Manual cross-compile:**

```bash
cargo xwin build --release --target x86_64-pc-windows-msvc -p desktop-ui --bin sipPhone
```

Or run `scripts/build-release.sh windows`—it installs missing `llvm`/`lld`/`cargo-xwin` automatically and outputs `dist/sipPhone-<version>-windows-x64.zip`.

---

### Linux (`x86_64-unknown-linux-gnu`)

#### Option A — Native build on Linux

**Prerequisites (ALSA dev headers + C toolchain + `pkg-config`):**

```bash
# Debian / Ubuntu
sudo apt-get update && sudo apt-get install -y build-essential pkg-config libasound2-dev

# Fedora / RHEL
sudo dnf install -y gcc pkgconf-pkg-config alsa-lib-devel

# Arch Linux
sudo pacman -S --needed base-devel pkgconf alsa-lib

# openSUSE
sudo zypper install gcc pkg-config alsa-devel
```

*(Note: `hidapi` uses `linux-native-basic-udev`, so `libudev-dev` and `libusb-dev` are not required.)*

**Manual compile & `.tar.gz` packaging:**

```bash
rustup target add x86_64-unknown-linux-gnu
cargo build --release --target x86_64-unknown-linux-gnu -p desktop-ui --bin sipPhone

# Or build + package into dist/sipPhone-<version>-linux-x64.tar.gz:
scripts/build-release.sh linux
```

#### Option B — Automated Docker build from macOS or Windows

```bash
scripts/build-release.sh linux
```

On macOS or Windows, `scripts/build-release.sh`:
1. Starts Docker if needed (on macOS, opens Docker Desktop or installs and starts `colima start --vm-type vz --vz-rosetta` via Homebrew).
2. Runs `docker run --rm --platform linux/amd64` with `rust:1-bookworm`.
3. Installs `pkg-config` and `libasound2-dev` inside the container, caches Cargo registry and build artifacts in persistent Docker volumes (`sipphone-linux-cargo`, `sipphone-linux-target` with `CARGO_TARGET_DIR=/workspace/target-linux`), and builds the release binary.
4. Outputs `dist/sipPhone-<version>-linux-x64.tar.gz`.

#### Linux Runtime Notes & Dependency Check

The Linux `.tar.gz` package ships with `sipPhone` (the `scripts/linux/launch.sh` wrapper), `sipPhone.bin`, and `sipPhone.desktop`:

- **Startup library & desktop service check:**
  ```bash
  ./sipPhone --check
  ```
  Checks required shared libraries (`alsa`, `libxkbcommon`, Wayland or X11, `glibc`) and optional desktop D-Bus services (`xdg-desktop-portal` for file dialogs, `org.freedesktop.secrets` / `gnome-keyring` / KWallet for password storage), printing the exact install command for Debian/Ubuntu, Fedora, Arch, openSUSE, or Void.
- **USB HID headsets on Linux:** Require a `udev` rule granting your user read/write access to `/dev/hidraw*`.
- **Bluetooth headsets on Linux:** They are not recognized as headsets, because ALSA does not list them. Calls reach them as the system's default device; for the **Speaker** button to work, choose a loudspeaker in **Settings → Audio**.

---

## Automated Batch Build (All Desktop Platforms)

Build every supported platform package into `dist/` in one command:

```bash
scripts/build-release.sh all
```

**Script modes:** `scripts/build-release.sh [macos|windows|linux|all]` (defaults to `all`).

| Host OS | `macos` (`.dmg`) | `windows` (`.zip`) | `linux` (`.tar.gz`) |
|---|---|---|---|
| **macOS** | Native (`cargo build`) | Cross-compiled (`cargo-xwin`, auto-installs `llvm`/`lld`/`cargo-xwin` via Homebrew) | Docker (`rust:1-bookworm`, auto-starts Docker Desktop or `colima`) |
| **Linux** | Not supported (requires macOS) | Cross-compiled (`cargo-xwin`, auto-installs `clang`/`lld`/`llvm` via `apt`) | Native (`cargo build`, installs `libasound2-dev` if missing) |
| **Windows (Git Bash / MSYS2)** | Not supported (requires macOS) | Native (`cargo build`) | Docker (requires Docker running) |

- **Output artifacts:** `dist/sipPhone-<version>-macos-<arch>.dmg`, `dist/sipPhone-<version>-windows-x64.zip` (on Windows also `.msi`), `dist/sipPhone-<version>-linux-x64.tar.gz`.
- **Failure isolation:** In `all` mode, each target runs in its own isolated subshell so a failure on one platform never stops the others or packages a stale binary; any failed targets are reported at the end.
- **macOS prerequisite:** [Homebrew](https://brew.sh/) must be installed beforehand if automated tool installation (`llvm`, `lld`, `colima`, `docker`) is needed.

---

## Running, Logging & Checks

### Running & Logging

```bash
# Run in development mode
cargo run

# Run with verbose application/engine logging
RUST_LOG=sipPhone=debug,app_core=debug,sip_core=debug cargo run

# Also log raw SIP wire messages (includes Authorization digests — never share publicly!)
RUST_LOG=sipPhone=debug,app_core=debug,sip_core=debug,rsipstack=info cargo run
```

By default (`RUST_LOG` unset), the filter is `sipPhone=info,app_core=info,sip_core=info,warn`. `rsipstack` is capped at `warn` unless explicitly named in `RUST_LOG`, preventing accidental logging of `Authorization` digests.

### Quality Checks

```bash
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace && cargo build --workspace
```

---

## Data & Configuration Files

sipPhone stores user data in the standard OS configuration directory (`directories::ProjectDirs::from("", "", APP_NAME)`):

- **macOS:** `~/Library/Application Support/sipPhone/`
- **Linux:** `~/.config/sipphone/`
- **Windows:** `%APPDATA%\sipPhone\config\`

| File | Purpose |
|---|---|
| `config.toml` | UI, audio, theme, window behavior, and retention settings, plus hidden keys without UI: `max_calls`, `max_conference_calls`, `server_check_secs` (default `25`, min `10`), `session_timer_secs` (default `300`, min `90`, `0` disables), `statistics_interval_secs` (e.g. `0.5`), `log_headset_signals` (default `true`), `backup_days` (default `30`, `0` disables `.old-*` retention), `lock_retention_settings` (default `false`; `true` keeps the user from changing how long calls are kept) |
| `lines.toml` | SIP line definitions (passwords are stored in the OS Keychain; plaintext `password` with `0600` permissions is written only if the Keychain refuses). Hidden per-line keys (both off by default): `check_srtp_tag` (off for compatibility with PBXs that always reply with tag 1) and `long_invite_over_tcp` (off because some PBXs fail to deliver hangup notifications when a UDP line upgrades a large INVITE to TCP) |
| `config.toml.old-…`, `lines.toml.old-…` | Automatic version-upgrade backups retained for `backup_days` days (may contain `0600` plaintext passwords if the Keychain refused) |
| `contacts.json` | Contacts, favorites, delete-protection locks, and BLF subscriptions (auto-reloads on external edit) |
| `instance.lock`, `instance.port` | Single-instance lock; launching a second copy focuses the running window |
| `calls.db` | SQLite call detail records (CDR) database (`WAL` mode + schema migrations) |
| `headset.log` | Unrecognized USB HID headset signals captured during calls for adding new device support (capped around 256 KB) |
| `certs/` | Optional PEM files for TLS/WSS: `ca.pem` (custom CA store) and client certificate/key |

---

## License

sipPhone is free software under the [GNU General Public License v3.0](LICENSE): you may use, change and share it, and whoever distributes a changed version must publish its source under the same license. The code in `vendor/` and all dependencies keep their own licenses.

The code was written with AI tools.
