# Changelog

All notable changes to sipPhone are documented in this file.

## [v0.1.0] - 2026-12-31

Initial public release of sipPhone.

### Highlights
- **Signaling & transports:** Multi-line SIP registration over UDP, TCP, TLS, WSS, and `Auto` (DNS NAPTR/SRV discovery with TLS → UDP → TCP fallback), IPv4/IPv6 dual-stack and NAT64, backup registrar failover, keep-alive, sleep/wake recovery, and in-call `re-INVITE` network handoff.
- **Calls & conferencing:** Multi-call engine (up to 8 calls), local 3-way+ audio conference, blind and attended transfer (`REFER` / `Replaces`), call park & retrieval, late-offer `INVITE`, early media, caller identity headers, and `Auto` DTMF (RFC 4733 → SIP INFO → inband).
- **Presence & PBX integration:** Phone/line DND with timed auto-end, contact exceptions, and PBX sync (`as-feature-event` or feature codes), custom user status via `PUBLISH`, BLF (`dialog` and `presence`) with directed pickup, RFC 4662 resource lists, and MWI.
- **Audio & headsets:** Pure-Rust 48 kHz audio engine with Opus (+ FEC), G.722, and G.711 (PCMA/PCMU), adaptive jitter buffer with PLC, RNNoise noise suppression, WebRTC AEC3/AGC2, WAV call recording, USB/Bluetooth headset routing, and USB HID headset buttons & LEDs. The **Speaker** button moves a call from the headset to the loudspeaker and back: the loudspeaker is found automatically or chosen in **Settings → Audio**, and echo cancellation is always on there.
- **Security & privacy:** SDES and DTLS-SRTP (`AEAD_AES_256_GCM`, `AEAD_AES_128_GCM`, `AES_CM_128_HMAC_SHA1_80/_32`), ICE/STUN/TURN (`UDP`/`TCP`/`TLS`), TLS SPKI pinning & custom CA/mTLS, OS Keychain password storage with `zeroize`, and hostile-input protocol hardening.
- **Desktop UI & packaging:** `iced 0.14` multi-window/docking interface, keyboard navigation, live per-call Statistics window, SQLite CDR (`calls.db`) with missed-call callback tracking, English & Lithuanian localization, Light/Dark themes, and release packaging scripts for macOS, Windows, and Linux.
