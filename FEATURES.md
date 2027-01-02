# sipPhone — Feature Catalog

> **Version:** `v0.1.0` · **Updated:** 2026-12-31 · [README](README.md) · [Changelog](CHANGELOG.md)

A consolidated catalog of active sipPhone capabilities for `v0.1.0`. See [CHANGELOG.md](CHANGELOG.md) for release notes.

## At a Glance

| Area | Highlights | Key RFCs / Tech |
|---|---|---|
| **Signaling & Network** | Multi-line `UDP`/`TCP`/`TLS`/`WSS`/`Auto`, IPv4+IPv6, NAT64, live network handoff, backup failover | RFC 3261, 3262, 3263, 3311, 4028, 5626, 6052, 7050 |
| **Calls & Conferencing** | Up to 8 calls, local 3-way+ conference, blind/attended transfer, park, late-offer, early media, `Auto` DTMF | RFC 3515, 3891, 3960, 4733 |
| **Presence & PBX** | Phone/line DND with PBX sync, custom `PUBLISH` status, BLF (`dialog`/`presence`), directed pickup, RFC 4662 lists, MWI | RFC 3842, 3863, 3903, 4235, 4480, 4662, 6665 |
| **Audio & Headsets** | Opus 48 kHz + FEC, G.722, G.711, RNNoise, WebRTC AEC3/AGC2, 0–200% limiter, WAV recording, USB HID & Bluetooth, headset ↔ loudspeaker | Pure Rust codecs & DSP (`ropus`, `sonora`, `nnnoiseless`), `hidapi` |
| **Security & Privacy** | SDES & DTLS-SRTP (ECDSA/RSA, CM & GCM), ICE/STUN/TURN, TLS SPKI pinning, Keychain + `zeroize`, hostile-input hardening | RFC 3711, 4568, 7616, 7714, 8489, 8656 |
| **Desktop UI & Data** | Iced 0.14 multi-window/docking, full keyboard nav, live Stats window, `calls.db` with callback tracking, EN/LT | `iced 0.14`, `rusqlite` (bundled WAL), `tray-icon` (`ksni`) |
| **Platforms & Packaging** | macOS `.dmg`, Windows `.zip` and `.msi`, Linux `.tar.gz` (D-Bus tray + startup library check) | `scripts/build-release.sh` |

---

## 1. SIP Signaling, Transports & Network Resilience

- **Multi-line SIP registration & Transport `Auto`:** Register multiple accounts over `UDP`, `TCP`, `TLS`, `WSS` (SIP over WebSocket), or **`Auto`** (default for new lines). `Auto` resolves RFC 3263 NAPTR/SRV records, falling back through `TLS` → `UDP` → `TCP` with immediate next-transport retry and automatic return to `TLS` when reachable.
- **Dual-stack IPv4, IPv6 & NAT64:** Dedicated IPv6 UDP socket and full IPv4/IPv6 support across `UDP`, `TCP`, `TLS`, and `WSS`. Reaches IPv4 servers and media from IPv6-only networks via NAT64 (RFC 6052, RFC 7050) and keeps active calls alive across IPv4 ↔ IPv6 transitions.
- **Failover & DNS recovery:** Re-resolves server hostnames after every registration loss, tries all resolved addresses immediately on timeout or `503` (RFC 3263 §4.3), and fails over to the configured backup registrar (including on `TLS`/`WSS` dial failures).
- **Keep-alive, sleep/wake & public IP tracking:** Periodic `OPTIONS` reachability checks (`server_check_secs`, default `25 s`), UDP CRLF (RFC 5626) and TCP/TLS double-CRLF keep-alives, fast re-registration within seconds after OS sleep, and router public-IP change detection via `received`/`rport`.
- **Active-call network handoff:** On network change, lines re-register, active calls send in-dialog `re-INVITE` (including `BYE` and all subsequent requests using the updated `Contact`), and BLF/list subscriptions refresh in-dialog without tearing down dialogs.
- **Protocol depth:** Reliable provisional responses (`100rel`/PRACK, UAC & UAS), `UPDATE` SDP renegotiation and session refresh, RFC 4028 session timers (`session_timer_secs`, default `300 s`), `3xx` redirects with loop guard, RFC-compliant `re-INVITE` collision retry, and per-line `long_invite_over_tcp` in `lines.toml`.

## 2. Calling, Multi-Call & Conferencing

- **Multi-call engine:** Unified `call_id` table (`max_calls`, default `8`) with engine-owned `CallsState` snapshot, Add Call, active/held switching via Display Unit pill strip, hold/resume, and call waiting with second-call banner & quick toggle.
- **Local audio conference:** Phone-mixed conference (`max_conference_calls`, default `3`) with per-participant mute, deafen, and individual hangup.
- **Blind & attended transfer:** Blind transfer (RFC 3515 `REFER` waiting on `sipfrag` `NOTIFY`, keeping the call on failure, or DTMF template) and attended transfer (RFC 3891 `REFER` with `Replaces` + live progress), with an address-book/history picker showing live BLF lamps.
- **Call park & retrieval:** Park active calls and retrieve parked calls directly from the PBX **Parking** tab.
- **Signaling & media ergonomics:** Late-offer `INVITE`/`re-INVITE` (offer in `200 OK`, answer in `ACK`), early media (RFC 3960) & local ringback, caller identity (`P-Asserted-Identity`, `Remote-Party-ID`, `Diversion`), answered-elsewhere detection (`CANCEL` `Reason: SIP;cause=200` not logged as missed), and media silence watchdog.
- **DTMF `Auto` & dialing helpers:** **`Auto`** DTMF (default for new lines: RFC 4733 → SIP INFO → inband tones) or manual per-line mode, configurable auto-answer, and double-click display redial.

## 3. Presence, Do Not Disturb, BLF & PBX Lists

- **Do Not Disturb (DND):** One click on the display for all lines or per line in the line list; refuses incoming calls (`480` default, `486`, or `603`) and logs them as missed while keeping active calls uninterrupted. Supports timed auto-end (`Retry-After`), configurable startup behavior (off by default), per-contact bell exceptions, and PBX sync: two-way via `as-feature-event`, or one-way by dialing the on/off feature codes set for the line.
- **Custom user status & state publishing:** Set statuses (*Busy*, *In a meeting*, *Away*, or custom text with optional timer and DND) editable in **Settings → Calls**, and publish call/DND state to the PBX via `PUBLISH` (RFC 3903, RFC 3863, RFC 4480). Others see the status only if the PBX accepts `PUBLISH`; without it, a status with DND can still show the line as busy through the DND feature codes. Remote statuses and DND appear inline on contacts.
- **BLF & directed pickup:** `dialog` and `presence` subscriptions (RFC 4235, RFC 6665) distinguishing idle, ringing, calling, on-call, on-hold, and DND with status timers; directed call pickup via RFC 3891 `INVITE` with `Replaces` or line pickup code (`**` default).
- **PBX resource lists & MWI:** RFC 4662 `blf`, `blf-presence`, and `parking` subscriptions (with TCP fallback for oversized UDP responses) auto-populating extensions and the **Parking** tab, plus voicemail indicators via MWI (RFC 3842).

## 4. Audio Engine, Codecs, Recording & Headsets

- **Pure-Rust codecs:** Opus (`48 kHz` with adaptive in-band FEC and `48 kHz` telephone-event), G.722, and G.711 (`PCMA`/`PCMU`) in per-line priority order (`PCMA` first by default, also applied to incoming calls) with zero C audio libraries.
- **48 kHz shared audio hub & DSP:** Adaptive jitter buffer with pitch-aware PLC, RNNoise noise suppression, WebRTC AEC3 echo cancellation (`sonora`, off by default, always on while a call plays on the loudspeaker), WebRTC AGC2 automatic microphone level (off by default), and `0–200%` mic/speaker volume sliders with soft limiter and live level meters.
- **Device & headset automation:** Live audio device switching, in-call headset ↔ loudspeaker toggle (on macOS, Windows, and Linux the loudspeaker is found by how devices are connected: built-in speakers first, never a headset or a virtual device; or choose one in **Settings → Audio**), dedicated ringtone device (or ring on both), automatic call routing to/from USB and Bluetooth headsets with multi-headset priority, and USB HID headset buttons & status LEDs (`hidapi`, optional `headset.log`).
- **Call recording:** 16-bit mono PCM WAV recording with dual-side beep, single WAV file per call with cue points on resume, `0600` Unix permissions, configurable output folder, and in-history playback.

## 5. Security, Encryption & Privacy

- **Media encryption (SRTP / SRTCP):** SDES (RFC 4568) and DTLS-SRTP (per-call ECDSA default or RSA certificate; both accepted from far end) supporting `AEAD_AES_256_GCM`, `AEAD_AES_128_GCM`, and `AES_CM_128_HMAC_SHA1_80/_32` (byte-for-byte verified against `libsrtp`), with per-line Disabled/Optional/Mandatory enforcement and `check_srtp_tag`.
- **NAT traversal:** Opt-in per-line ICE, STUN, and TURN relay (RFC 8656 over `UDP`, `TCP`, or `TLS`, `Auto` default; IPv4 & IPv6, alternate servers, SRV lookup, RFC 8489 SHA-256 auth) with strict peer validation.
- **TLS trust & SPKI pinning:** System CA store + custom CA PEM (`certs/ca.pem`), mTLS client certificates, optional TLS SPKI pinning, strict hostname verification (never trusting DNS-only names), and resilient CA loading.
- **Hostile-input & protocol hardening:** Digest auth locked to configured PBX & learned realm with strongest-algorithm selection; UDP/RTP/SRTP trusted peer & dialog enforcement + SRTP replay protection; randomized `Contact` user; RFC 4662 expansion bomb protection; CRLF header-injection blocking; control/Bidi character & 128-char sanitization on remote strings; ordinary-file & size bounds (`4 MB` certs / `32 MB` backups); slow-byte single-instance socket protection; automated attack/fuzz tests.
- **Secrets & backups:** SIP and TURN passwords stored in OS Keychain (`keyring-core`), zeroized in RAM (`zeroize`), redacted in `Debug` and logs (raw SIP messages opt-in via `RUST_LOG`), `0600` private files, and selective `.toml` export/import (passwords are exported only when asked, and imported whenever the file holds them; confirmation prompt before enabling auto-answer or changing trusted certs).

## 6. Desktop UI, Diagnostics, Data & Accessibility

- **Window & desktop integration:** Single-window or separate Contacts/History/Parking console with optional docking, always-on-top, floating mini call HUD & incoming call popup, uniform window height, system tray (macOS, Windows, Linux D-Bus `ksni`), macOS Dock reopen, single-instance lock per data folder, and zero-polling idle battery saving.
- **Settings & keyboard navigation:** Dedicated Settings window (overlay on mobile) with 7 sections (*Lines*, *Audio*, *Calls*, *Display*, *Appearance*, *Data*, *About*), instant apply & save, inactive controls visibly disabled, and full keyboard navigation (`Tab`/`Shift+Tab`, `Space`, arrows, `Enter`, `Esc`, `Ctrl+Tab`, `Ctrl+W`/`⌘W`, `Ctrl+,`/`⌘,`). On desktop, quitting (`⌘Q`, menu, Dock or tray) asks first, so a stray key press does not close the phone.
- **Contacts & call history (`calls.db`):** Live-reloading `contacts.json` (favorites, delete locks, BLF/status); bundled SQLite CDR (`WAL` + migrations) with retention cleanup, recording playback, and derived **missed-call callback tracking** (*Called back* / *No answer* / *Called again* + *To call back* filter).
- **Live call statistics & support diagnostics:** Expert-mode per-call Statistics window (encryption cipher, key exchange, DTLS certs, ICE state, external NAT address & IP version, codec, loss/jitter/RTT/RTCP-XR, remote UA, session timer, copyable Call-ID, one-click English report) plus **About** sanitized support diagnostics.
- **Localization, themes & self-upgrading config:** Full English & Lithuanian UI, OS Light/Dark sync, accent palettes including **Sky** with contrast-aware ink, glass opacity presets, and self-upgrading `config.toml`/`lines.toml` with serialized atomic saves and timed `.old-*` backups.

## 7. Platforms, Packaging & Standards

- **Release packaging:** `scripts/build-release.sh` builds macOS `.dmg` (arranged Finder window, ad-hoc signed), Windows `.zip` (embedded icon, hidden console) and, on Windows, `.msi`, and Linux `.tar.gz` (D-Bus tray, `.desktop` entry, and startup library check `sipPhone --check`).
- **Platform status:** Used mainly on macOS so far; not all features have been tested in real-world setups yet. Windows and Linux build and pass the automated tests, and await real-world desktop runs; Android and iOS audio cores exist without a mobile shell yet; mobile push notifications are not yet implemented.

| RFC | Scope |
|---|---|
| RFC 3261 / 3262 / 3263 | SIP core, reliable provisional responses (`100rel`/PRACK), NAPTR/SRV/transport discovery & failover |
| RFC 3311 / 3960 / 4028 | `UPDATE` renegotiation, early media, session timers |
| RFC 3515 / 3891 | Blind transfer (`REFER`/`sipfrag`) and attended transfer / directed pickup (`Replaces`) |
| RFC 3550 / 3711 / 4568 / 7714 | RTP/RTCP, SDES SRTP, AES-CM & AES-GCM SRTP/SRTCP |
| RFC 3842 / 3863 / 3903 / 4480 | MWI, PIDF/RPID presence documents, `PUBLISH` user state |
| RFC 4235 / 4662 / 6665 | Dialog-event BLF, resource-list subscriptions (`RLMI`), SIP events |
| RFC 4733 / 5626 / 7616 | DTMF telephone-event, UDP CRLF keep-alive, SHA-256 Digest auth |
| RFC 6052 / 7050 / 8489 / 8656 | NAT64 IPv6→IPv4 synthesis & discovery, STUN, TURN (`UDP`/`TCP`/`TLS`) |
