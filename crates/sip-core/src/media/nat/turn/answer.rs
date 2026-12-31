//! What a TURN server says to a request, and what follows when it says no.

use std::fmt;
use std::net::SocketAddr;
use std::time::{Duration, Instant};

use crate::media::nat::message::Message;
use crate::media::nat::stun::ERROR_CODE;

pub(super) const LIFETIME: u16 = 0x000d;
/// The numbers of refusals (RFC 8656 section 19, RFC 8489 section 14.8).
pub(super) mod code {
    pub const TRY_ALTERNATE: u16 = 300;
    pub const BAD_REQUEST: u16 = 400;
    pub const UNAUTHENTICATED: u16 = 401;
    pub const ALLOCATION_MISMATCH: u16 = 437;
    pub const STALE_NONCE: u16 = 438;
    pub const QUOTA_REACHED: u16 = 486;
    pub const INSUFFICIENT_CAPACITY: u16 = 508;
}

/// The attributes of RFC 8489 section 18.3.
const ALTERNATE_SERVER: u16 = 0x8023;
const ALTERNATE_DOMAIN: u16 = 0x8003;
/// Every attribute of the two RFCs that has to be understood. An answer with any other one counts as
/// a failure (RFC 8489 section 6.3.3).
pub(super) const KNOWN: [u16; 21] = [
    0x0001, 0x0006, 0x0008, 0x0009, 0x000a, 0x000c, 0x000d, 0x0012, 0x0013, 0x0014, 0x0015, 0x0016,
    0x0017, 0x0018, 0x0019, 0x001a, 0x001c, 0x001d, 0x001e, 0x0020, 0x0022,
];
/// The address is asked for again this long before its time is up (RFC 8656 section 8), or at half
/// of a short time.
const REFRESH_AHEAD: Duration = Duration::from_secs(60);
/// How long an address lasts when the server does not say (RFC 8656 section 3.2), and the shortest
/// time we believe.
pub(super) const DEFAULT_LIFETIME: u32 = 600;
const MIN_LIFETIME: u32 = 10;
/// The longest name in a certificate (RFC 8489 section 14.16).
const MAX_DOMAIN: usize = 255;

/// Why there is no address, or no longer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    /// Another server is to be asked, whose certificate may bear this name.
    Redirected {
        server: SocketAddr,
        domain: Option<String>,
    },
    /// The server still has an address for somebody at our end of the connection.
    InUse,
    /// The server has no more addresses, for us or for anybody.
    Full,
    Silent,
    /// Asking again gives the same answer until somebody changes something.
    Refused(String),
    /// We had an address.
    Lost(String),
    /// It was asked a short time ago, in vain.
    Resting,
}

impl fmt::Display for End {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Redirected { server, .. } => write!(f, "it sends us on to {server}"),
            Self::InUse => f.write_str("it takes us for somebody else"),
            Self::Full => f.write_str("it has no more addresses to lend"),
            Self::Silent => f.write_str("it does not answer"),
            Self::Refused(why) | Self::Lost(why) => f.write_str(why),
            Self::Resting => f.write_str("it was asked in vain a short time ago"),
        }
    }
}

/// Where a 300 sends us (RFC 8489 section 10). The first address is of the kind of IP that we have
/// asked over.
pub(super) fn alternate_of(refusal: &Message) -> Option<End> {
    let server = refusal.plain_address(ALTERNATE_SERVER)?;
    let domain = refusal.attribute(ALTERNATE_DOMAIN);
    let domain = domain.filter(|name| name.len() <= MAX_DOMAIN);
    let domain = domain.and_then(|name| String::from_utf8(name.to_vec()).ok());
    Some(End::Redirected { server, domain })
}

/// When the address has to be asked for again.
pub(super) fn refresh_time(message: &Message, now: Instant) -> Instant {
    let told = message.attribute(LIFETIME);
    let told = told.and_then(|value| Some(u32::from_be_bytes(value.try_into().ok()?)));
    let seconds = told.unwrap_or(DEFAULT_LIFETIME).max(MIN_LIFETIME);
    let lifetime = Duration::from_secs(seconds.into());
    now + lifetime.saturating_sub(REFRESH_AHEAD).max(lifetime / 2)
}

pub(super) fn error_code(message: &Message) -> Option<u16> {
    read_code(message.attribute(ERROR_CODE)?)
}

/// The number of a refusal: hundreds and the rest apart (RFC 8489 section 14.8).
pub(super) fn read_code(value: &[u8]) -> Option<u16> {
    let [_, _, class, number, ..] = value else {
        return None;
    };
    Some(u16::from(class & 7) * 100 + u16::from(*number))
}
