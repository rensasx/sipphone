//! SIP account model: the line, its transport, encryption, DTMF and transfer settings.

use std::fmt::Display;
use std::num::{NonZeroU16, NonZeroU32};
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize};

use crate::LineId;

mod digits;
mod dnd;
mod turn;

use digits::default_transfer_dtmf;
pub use digits::{DtmfMode, TRANSFER_NUMBER_PLACEHOLDER, TransferMethod};
pub use dnd::{DndAnswer, DndSettings};
pub use turn::{TurnSettings, TurnTransport};

/// Whether the PBX gets through to a line. A registration proves only the way out.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Inbound {
    /// Nothing has arrived yet and the time for it is not over.
    #[default]
    Checking,
    /// A request of the PBX has arrived.
    Confirmed,
    /// The PBX had to send something and it did not arrive: incoming calls are in doubt too.
    Silent,
    /// The PBX offers nothing to check with.
    Unverified,
}

/// Registration status of a SIP line. Runtime only: it is never saved, so a line
/// can only show `Registered` while the engine confirms it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LineStatus {
    Registered,
    Connecting,
    #[default]
    Offline,
}

/// Transport protocol for a SIP account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Transport {
    /// The engine finds out how the server is reached (RFC 3263): from its DNS records, else by trying,
    /// encrypted first.
    Auto,
    Tls,
    Udp,
    Tcp,
    /// SIP in a WebSocket over TLS (RFC 7118), the way of WebRTC phones.
    Wss,
}

impl Transport {
    pub const ALL: [Self; 5] = [Self::Auto, Self::Tls, Self::Udp, Self::Tcp, Self::Wss];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Tls => "TLS",
            Self::Udp => "UDP",
            Self::Tcp => "TCP",
            Self::Wss => "WSS",
        }
    }

    /// Whether nobody on the way to the server can read the signalling, nor the keys in it.
    pub fn is_encrypted(self) -> bool {
        matches!(self, Self::Tls | Self::Wss)
    }

    /// Default SIP port (RFC 3261 §19.1.2, for WebSocket RFC 7118 §5.3).
    pub fn default_port(self) -> u16 {
        match self {
            Self::Tls => 5061,
            Self::Auto | Self::Udp | Self::Tcp => 5060,
            Self::Wss => 443,
        }
    }
}

/// SRTP media encryption policy for a SIP line. The first three exchange the keys in the SDP (SDES).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SrtpMode {
    Disabled,
    Optional,
    Mandatory,
    /// Every call is encrypted, with keys made in a DTLS handshake, as WebRTC does it.
    Dtls,
}

impl SrtpMode {
    pub const ALL: [Self; 4] = [Self::Disabled, Self::Optional, Self::Mandatory, Self::Dtls];

    pub fn label(self) -> &'static str {
        match self {
            Self::Disabled => "Disabled",
            Self::Optional => "Optional",
            Self::Mandatory => "Mandatory",
            Self::Dtls => "DTLS",
        }
    }
}

/// The kind of our own certificate in a DTLS handshake. The far end may have either.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DtlsCertificate {
    /// What every WebRTC implementation knows (RFC 8827 section 6.5).
    #[default]
    Ecdsa,
    /// For a server that takes only RSA certificates.
    Rsa,
}

impl DtlsCertificate {
    pub const ALL: [Self; 2] = [Self::Ecdsa, Self::Rsa];

    pub fn label(self) -> &'static str {
        match self {
            Self::Ecdsa => "ECDSA",
            Self::Rsa => "RSA",
        }
    }
}

/// An audio codec this client can offer and decode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Codec {
    Pcma,
    Pcmu,
    G722,
    Opus,
}

impl Codec {
    /// In the order a new line prefers them.
    pub const ALL: [Self; 4] = [Self::Pcma, Self::Pcmu, Self::G722, Self::Opus];

    /// The name people know it by; the one in SDP may be written differently.
    pub fn label(self) -> &'static str {
        match self {
            Self::Pcma => "PCMA",
            Self::Pcmu => "PCMU",
            Self::G722 => "G.722",
            Self::Opus => "Opus",
        }
    }
}

/// A codec in a line's list; the place in the list is its preference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineCodec {
    pub codec: Codec,
    pub enabled: bool,
}

fn default_codecs() -> Vec<LineCodec> {
    Codec::ALL
        .into_iter()
        .map(|codec| LineCodec {
            codec,
            enabled: true,
        })
        .collect()
}

/// Reads a saved list so that every codec is in it exactly once. One the file does not know, for
/// example because it is new, goes last and is off.
fn read_codecs<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Vec<LineCodec>, D::Error> {
    let mut codecs: Vec<LineCodec> = Vec::new();
    let missing = Codec::ALL.into_iter().map(|codec| LineCodec {
        codec,
        enabled: false,
    });
    for entry in Vec::<LineCodec>::deserialize(from)?
        .into_iter()
        .chain(missing)
    {
        if codecs.iter().all(|known| known.codec != entry.codec) {
            codecs.push(entry);
        }
    }
    Ok(codecs)
}

/// Reads an optional number, also one that version 0.6 and older saved as text. A value that cannot
/// be used is reported in the log and the default applies: it must not cost the user the whole file.
fn read_number<'de, D, T>(source: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: FromStr<Err: Display>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Stored {
        Number(i64),
        Text(String),
    }
    let text = match Stored::deserialize(source)? {
        Stored::Number(number) => number.to_string(),
        Stored::Text(text) => text.trim().to_owned(),
    };
    if text.is_empty() {
        return Ok(None);
    }
    match text.parse() {
        Ok(number) => Ok(Some(number)),
        Err(err) => {
            tracing::warn!(value = %text, %err, "a saved number of a line is unusable");
            Ok(None)
        }
    }
}

fn default_ws_path() -> String {
    // The path of Asterisk without a `prefix` in its `http.conf`.
    String::from("/ws")
}

fn default_publish_state() -> bool {
    true
}

fn default_park_target() -> String {
    String::from("700")
}

fn default_pickup_prefix() -> String {
    // The usual directed pickup code of Asterisk and FreePBX dial plans.
    String::from("**")
}

fn default_extension_list() -> String {
    String::from("blf")
}

fn default_parking_list() -> String {
    String::from("parking")
}

/// Configured SIP line/account. `Debug` is written by hand so the password never reaches a log.
#[derive(Clone, Serialize, Deserialize)]
pub struct SipLine {
    pub id: LineId,
    pub enabled: bool,
    pub label: String,
    pub extension: String,
    pub sip_server: String,
    #[serde(default)]
    pub backup_server: String,
    /// `None`: the same as `port`.
    #[serde(
        default,
        deserialize_with = "read_number",
        skip_serializing_if = "Option::is_none"
    )]
    pub backup_port: Option<NonZeroU16>,
    pub domain: String,
    pub outbound_proxy: String,
    pub inbound_proxy: String,
    pub display_name: String,
    pub username: String,
    pub auth_id: String,
    #[serde(skip)]
    pub password: String,
    #[serde(default)]
    pub has_password: bool,
    /// `None`: the usual port of the transport.
    #[serde(
        default,
        deserialize_with = "read_number",
        skip_serializing_if = "Option::is_none"
    )]
    pub port: Option<NonZeroU16>,
    /// Seconds; `None`: `DEFAULT_REGISTER_EXPIRES_SECS`.
    #[serde(
        default,
        deserialize_with = "read_number",
        skip_serializing_if = "Option::is_none"
    )]
    pub register_expires: Option<NonZeroU32>,
    pub transport: Transport,
    /// Hidden setting (`lines.toml` only): whether an INVITE of a UDP line that is too long for one
    /// packet goes over TCP (RFC 3261 section 18.1.1). Off: a server that ties the line to UDP, as
    /// Asterisk does, never tells such a call that the far end hung up.
    #[serde(default)]
    pub long_invite_over_tcp: bool,
    /// Hidden setting (`lines.toml` only): whether the SRTP answer to our call has to repeat the tag
    /// of our key line (RFC 4568 section 5.1.3). Off: Asterisk 11.0 always writes tag 1.
    #[serde(default)]
    pub check_srtp_tag: bool,
    /// The path in the address of the WebSocket, for `Transport::Wss`.
    #[serde(default = "default_ws_path")]
    pub ws_path: String,
    pub srtp: SrtpMode,
    /// Counts only with `SrtpMode::Dtls`. Any other line that takes a DTLS call shows the default.
    #[serde(default)]
    pub dtls_certificate: DtlsCertificate,
    pub dtmf: DtmfMode,
    #[serde(default)]
    pub transfer: TransferMethod,
    /// DTMF typed for a transfer when `transfer` is `Dtmf`; `{number}` is replaced by the target.
    #[serde(default = "default_transfer_dtmf")]
    pub transfer_dtmf: String,
    /// Extension a parked call is transferred to (a PBX parking extension).
    #[serde(default = "default_park_target")]
    pub park_target: String,
    /// Dialed before an extension to pick up the call ringing there, when the PBX does not say which
    /// call that is; empty when the PBX has no such code.
    #[serde(default = "default_pickup_prefix")]
    pub pickup_prefix: String,
    /// The list of the PBX (RFC 4662) that names its extensions; empty when it is not wanted.
    #[serde(default = "default_extension_list")]
    pub extension_list: String,
    /// The list of the PBX that names its places for parked calls; empty when it is not wanted.
    #[serde(default = "default_parking_list")]
    pub parking_list: String,
    #[serde(default)]
    pub dnd: DndSettings,
    /// The PBX is told whether the line is in a call or in Do Not Disturb, for the lamps of others
    /// (RFC 3903).
    #[serde(default = "default_publish_state")]
    pub publish_state: bool,
    #[serde(default)]
    pub push_enabled: bool,
    #[serde(default)]
    pub push_proxy_url: String,
    #[serde(default)]
    pub push_param: String,
    pub ice_enabled: bool,
    pub stun_enabled: bool,
    pub stun_server: String,
    #[serde(default)]
    pub turn: TurnSettings,
    /// Every codec once, the preferred one first.
    #[serde(default = "default_codecs", deserialize_with = "read_codecs")]
    pub codecs: Vec<LineCodec>,
    #[serde(skip)]
    pub status: LineStatus,
    /// Why the last registration attempt failed; runtime only, never saved.
    #[serde(skip)]
    pub registration_error: Option<String>,
    /// The transport that `Auto` has found; runtime only, never saved.
    #[serde(skip)]
    pub found_transport: Option<Transport>,
    /// Whether the PBX gets through to us; runtime only, never saved.
    #[serde(skip)]
    pub inbound: Inbound,
}

impl std::fmt::Debug for SipLine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SipLine")
            .field("id", &self.id)
            .field("enabled", &self.enabled)
            .field("label", &self.label)
            .field("extension", &self.extension)
            .field("sip_server", &self.sip_server)
            .field("domain", &self.domain)
            .field("username", &self.username)
            .field("password", &"<redacted>")
            .field("transport", &self.transport)
            .field("turn", &self.turn)
            .field("srtp", &self.srtp)
            .field("status", &self.status)
            .finish_non_exhaustive()
    }
}

impl SipLine {
    /// The transport that the line uses; `Auto` while it still looks for one.
    pub fn transport_in_use(&self) -> Transport {
        self.found_transport.unwrap_or(self.transport)
    }

    /// The transport as it was chosen, and what `Auto` has found.
    pub fn transport_label(&self) -> String {
        match self.found_transport {
            Some(found) => format!("{}: {}", self.transport.label(), found.label()),
            None => self.transport.label().to_owned(),
        }
    }

    /// Resets runtime registration state: enabled lines wait for the engine, disabled ones are offline.
    pub fn reset_registration(&mut self) {
        self.status = if self.enabled {
            LineStatus::Connecting
        } else {
            LineStatus::Offline
        };
        self.registration_error = None;
        self.found_transport = None;
        self.inbound = Inbound::default();
    }

    /// Creates a new SIP line draft with sensible TLS + SRTP defaults.
    pub fn new_template(id: LineId, next_number: usize) -> Self {
        Self {
            id,
            enabled: true,
            label: format!("Line {next_number}"),
            extension: String::new(),
            sip_server: String::new(),
            backup_server: String::new(),
            backup_port: None,
            domain: String::new(),
            outbound_proxy: String::new(),
            inbound_proxy: String::new(),
            display_name: String::new(),
            username: String::new(),
            auth_id: String::new(),
            password: String::new(),
            has_password: false,
            port: None,
            register_expires: None,
            transport: Transport::Auto,
            long_invite_over_tcp: false,
            check_srtp_tag: false,
            ws_path: default_ws_path(),
            srtp: SrtpMode::Optional,
            dtls_certificate: DtlsCertificate::default(),
            dtmf: DtmfMode::Auto,
            transfer: TransferMethod::Refer,
            transfer_dtmf: default_transfer_dtmf(),
            park_target: default_park_target(),
            pickup_prefix: default_pickup_prefix(),
            extension_list: default_extension_list(),
            parking_list: default_parking_list(),
            dnd: DndSettings::default(),
            publish_state: default_publish_state(),
            push_enabled: false,
            push_proxy_url: String::new(),
            push_param: String::new(),
            ice_enabled: false,
            stun_enabled: false,
            // No third-party default: the owner's or the PBX's STUN server is entered per line.
            stun_server: String::new(),
            turn: TurnSettings::default(),
            codecs: default_codecs(),
            status: LineStatus::Connecting,
            registration_error: None,
            found_transport: None,
            inbound: Inbound::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use serde::de::IntoDeserializer;
    use serde::de::value::Error as ValueError;

    use super::*;

    #[test]
    fn debug_output_never_shows_the_password() {
        let mut line = SipLine::new_template(LineId::from_u128(1), 1);
        line.password = String::from("s3cr3t-pass");
        line.turn.password = String::from("s3cr3t-turn");
        let printed = format!("{line:?}");
        assert!(!printed.contains("s3cr3t"), "{printed}");
        assert!(printed.contains("<redacted>"));
    }

    /// What a line gets for a number that was saved as `saved`.
    fn read<'de, T: FromStr<Err: Display>>(
        saved: impl IntoDeserializer<'de, ValueError>,
    ) -> Option<T> {
        read_number(saved.into_deserializer()).expect("never costs the file")
    }

    #[test]
    fn a_number_saved_as_text_by_an_older_version_is_still_read() {
        assert_eq!(read("5070"), NonZeroU16::new(5070));
        assert_eq!(read(5070_i64), NonZeroU16::new(5070));
        assert_eq!(read(" 300 "), NonZeroU32::new(300));
        for unusable in ["", "0", "soon"] {
            assert_eq!(read::<NonZeroU16>(unusable), None);
        }
        for unusable in [0_i64, -1, 70_000] {
            assert_eq!(read::<NonZeroU16>(unusable), None);
        }
    }
}
