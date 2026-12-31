//! The TURN server of a line (RFC 8656): it lends the audio an address when nothing else gets through.

use std::fmt;

use serde::{Deserialize, Serialize};

/// What carries the messages between us and the server (RFC 8656 section 3.1). The far end is sent
/// UDP either way.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TurnTransport {
    /// UDP; where nothing comes back, TCP, and then TLS.
    #[default]
    Auto,
    Udp,
    Tcp,
    Tls,
}

impl TurnTransport {
    pub const ALL: [Self; 4] = [Self::Auto, Self::Udp, Self::Tcp, Self::Tls];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Udp => "UDP",
            Self::Tcp => "TCP",
            Self::Tls => "TLS",
        }
    }
}

/// Counts only on a line with ICE: no other way tells the far end of the address. `Debug` is written
/// by hand so the password never reaches a log.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TurnSettings {
    pub enabled: bool,
    /// `host` or `host:port`.
    pub server: String,
    pub transport: TurnTransport,
    pub username: String,
    #[serde(skip)]
    pub password: String,
    pub has_password: bool,
}

impl fmt::Debug for TurnSettings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TurnSettings")
            .field("enabled", &self.enabled)
            .field("server", &self.server)
            .field("transport", &self.transport)
            .field("username", &self.username)
            .field("password", &"<redacted>")
            .finish_non_exhaustive()
    }
}
