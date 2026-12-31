//! How a microphone or a speaker is connected. Every list of sound devices holds more than one expects:
//! monitors, the microphone of a phone, devices that other programs make up. Whoever has to choose
//! among them needs to know what they are, and never takes the first one.
//!
//! Each OS file has one `connection`, which says it of a device.

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(target_os = "linux")]
pub(super) use linux::connection;
#[cfg(target_os = "macos")]
pub(super) use macos::connection;
#[cfg(target_os = "windows")]
pub(super) use windows::connection;

/// What a device is, as far as the system tells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// A part of the computer.
    BuiltIn,
    /// A speaker, a microphone or a sound card on a cable.
    External,
    /// A monitor, a TV or a speaker in the network: it may be switched off or in another room.
    Display,
    /// Headphones or a headset: only the one who wears them hears it.
    Worn,
    /// The system does not say how it is connected.
    Unknown,
    /// Made up by a program, the phone of the user, or a way of the sound server that may lead
    /// anywhere, also into a headset.
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Connection {
    pub kind: Kind,
    /// The device it belongs to; `None` when it cannot be a part of a headset.
    pub behind: Option<String>,
}

/// A microphone or a speaker that is there.
#[derive(Debug, Clone)]
pub(super) struct Part<D> {
    pub device: D,
    /// Two devices may have one name, but never one identifier.
    pub id: String,
    pub name: String,
    pub connection: Connection,
}
