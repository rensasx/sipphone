//! Validation of a SIP line into registration parameters, before anything touches the network.

use std::net::{IpAddr, Ipv6Addr};
use std::num::{NonZeroU16, NonZeroU32};

use rsipstack::sip::{Param, Uri};
use zeroize::Zeroizing;

use crate::error::{SipError, SipResult};
use crate::line::Codec;
use crate::media::nat::turn::Account;
use crate::media::security::sdes::SrtpRules;
use crate::{
    DEFAULT_REGISTER_EXPIRES_SECS, DndAnswer, DtlsCertificate, DtmfMode, LineId, SipLine, SrtpMode,
    TransferMethod, Transport, TurnTransport,
};

/// Returns `;transport=tcp` / `;transport=tls` for stream transports (empty for default UDP). A URI
/// says `ws` for both kinds of WebSocket (RFC 7118 section 5.2.2).
pub(crate) fn contact_transport_params(transport: Transport) -> Vec<Param> {
    match transport {
        Transport::Auto | Transport::Udp => vec![],
        Transport::Tcp => vec![Param::Transport(rsipstack::sip::Transport::Tcp)],
        Transport::Tls => vec![Param::Transport(rsipstack::sip::Transport::Tls)],
        Transport::Wss => vec![Param::Transport(rsipstack::sip::Transport::Ws)],
    }
}

/// A server as the user has typed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ServerName {
    /// A name or an address, an IPv6 one in brackets.
    pub host: String,
    /// `None`: the DNS may tell (RFC 3263, RFC 8489 section 8), else it is the usual one.
    pub port: Option<u16>,
}

impl ServerName {
    /// It is an address and not a name, so the DNS has nothing to say about it.
    pub fn is_address(&self) -> bool {
        self.host.starts_with('[') || self.host.parse::<IpAddr>().is_ok()
    }
}

/// A server that lends the audio an address, and who we are to it.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct TurnParams {
    pub server: ServerName,
    pub transport: TurnTransport,
    pub account: Account,
}

/// Everything needed to register one line, validated up front so bad input never reaches the network.
#[derive(Clone)]
pub(crate) struct LineParams {
    pub line_id: LineId,
    /// `Auto` only while the server is still looked for.
    pub transport: Transport,
    /// Whether an INVITE that is too long for UDP goes over TCP.
    pub long_invite_over_tcp: bool,
    /// The path in the address of the WebSocket.
    pub ws_path: String,
    pub server: Uri,
    /// The port of `server` when the user has typed one.
    pub port: Option<u16>,
    /// Where its requests go: the proxy, else the registrar, else the domain.
    pub hop: ServerName,
    /// Nothing but the domain says where the requests go.
    pub hop_is_domain: bool,
    pub backup: Option<ServerName>,
    pub expires_secs: u32,
    pub username: String,
    pub auth_username: Option<String>,
    pub password: Zeroizing<String>,
    pub dtmf: DtmfMode,
    /// What a call hears that Do Not Disturb keeps away.
    pub dnd_answer: DndAnswer,
    /// Do Not Disturb is kept in step with the PBX.
    pub dnd_sync: bool,
    /// The PBX is told what the line is doing.
    pub publish_state: bool,
    pub transfer: TransferMethod,
    pub transfer_dtmf: String,
    pub park_target: String,
    pub pickup_prefix: String,
    pub extension_list: String,
    pub parking_list: String,
    /// Whether call audio is encrypted, and where its keys come from.
    pub srtp: SrtpMode,
    /// Whether an SRTP answer has to repeat the tag of our key line.
    pub check_srtp_tag: bool,
    /// The certificate we show when the keys are made with DTLS.
    pub dtls_certificate: DtlsCertificate,
    /// Whether the audio looks for its path with ICE.
    pub ice: bool,
    /// The server that tells us our public address.
    pub stun_server: Option<ServerName>,
    /// Only ever with `ice`.
    pub turn: Option<TurnParams>,
    /// Codecs offered in calls, best first; the line's codec switches decide.
    pub codecs: Vec<Codec>,
}

impl LineParams {
    /// What the answer to a call of this line is held to.
    pub fn srtp_rules(&self) -> SrtpRules {
        SrtpRules {
            mode: self.srtp,
            check_tag: self.check_srtp_tag,
        }
    }

    /// Whether two parameter sets would produce identical requests, but for those of the calls.
    pub fn same_as(&self, other: &Self) -> bool {
        self.line_id == other.line_id
            && self.transport == other.transport
            && self.ws_path == other.ws_path
            && self.server == other.server
            && self.hop == other.hop
            && self.backup == other.backup
            && self.expires_secs == other.expires_secs
            && self.username == other.username
            && self.auth_username == other.auth_username
            && *self.password == *other.password
            && self.dnd_sync == other.dnd_sync
            && self.publish_state == other.publish_state
    }

    /// Whether a REGISTER with `other` overwrites the registration made with these.
    pub fn same_binding(&self, other: &Self) -> bool {
        self.transport == other.transport
            && self.server == other.server
            && self.hop == other.hop
            && self.username == other.username
    }
}

/// The codecs the line enables, the preferred one first.
fn offered_codecs(line: &SipLine) -> Vec<Codec> {
    let enabled = line.codecs.iter().filter(|entry| entry.enabled);
    enabled.map(|entry| entry.codec).collect()
}

/// The TURN server of the line, when its audio may use one.
fn turn_params(line: &SipLine) -> SipResult<Option<TurnParams>> {
    let turn = &line.turn;
    let server = turn.server.trim();
    if !line.ice_enabled || !turn.enabled || server.is_empty() {
        return Ok(None);
    }
    if turn.has_password && turn.password.is_empty() {
        // The line can do without a relay, so it is not worth a refusal.
        tracing::warn!("the TURN password could not be read from the OS keychain");
    }
    let account = Account::new(turn.username.trim(), &turn.password)?;
    Ok(Some(TurnParams {
        server: server_name(server)?,
        transport: turn.transport,
        account,
    }))
}

fn invalid(message: &str) -> SipError {
    SipError::Sip(message.to_owned())
}

/// A name goes into headers as it is: a line break would begin a header of its own. A file that
/// somebody else has made may hold one, the fields of the editor cannot.
fn clean_name(raw: &str) -> SipResult<&str> {
    let name = raw.trim();
    if name.contains(char::is_control) {
        return Err(invalid("the user name contains invalid characters"));
    }
    Ok(name)
}

/// What stands in no address of a server.
fn is_foreign_to_host(c: char) -> bool {
    c.is_whitespace()
        || c.is_control()
        || matches!(c, ';' | '@' | '/' | '?' | '#' | '"' | '<' | '>')
}

/// Accepts a bare host or bracketed IPv6 literal and rejects anything that could
/// change the meaning of the SIP URI it is placed in.
fn clean_host(raw: &str) -> SipResult<&str> {
    let host = raw.trim();
    if host.is_empty() {
        return Err(invalid("server address is empty"));
    }
    if host.contains(is_foreign_to_host) {
        return Err(invalid("server address contains invalid characters"));
    }
    if host.parse::<Ipv6Addr>().is_ok() {
        return Err(invalid("wrap an IPv6 address in [brackets]"));
    }
    let bracketed = host.starts_with('[') && host.ends_with(']');
    if host.contains(':') && !bracketed {
        return Err(invalid(
            "put the port in the Port field, not in the server address",
        ));
    }
    Ok(host)
}

fn parse_port(raw: &str) -> SipResult<Option<u16>> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Ok(None);
    }
    match raw.parse::<u16>() {
        Ok(port) if port != 0 => Ok(Some(port)),
        _ => Err(invalid("port must be a number from 1 to 65535")),
    }
}

/// The path of a WebSocket address, which starts with `/`.
fn ws_path(raw: &str) -> SipResult<String> {
    let path = raw.trim().trim_start_matches('/');
    if path.contains(|c: char| !c.is_ascii_graphic() || c == '#') {
        return Err(invalid("the WebSocket path contains invalid characters"));
    }
    Ok(format!("/{path}"))
}

/// The server that `raw` names, at `port` unless it names one too.
fn server_at(raw: &str, port: Option<u16>) -> SipResult<ServerName> {
    let server = server_name(raw)?;
    let port = server.port.or(port);
    Ok(ServerName { port, ..server })
}

/// Reads `host`, `host:port` or `[v6]:port`.
fn server_name(raw: &str) -> SipResult<ServerName> {
    let raw = raw.trim();
    if let Some(rest) = raw.strip_prefix('[') {
        let (host, tail) = rest
            .split_once(']')
            .ok_or_else(|| invalid("proxy address has an unclosed bracket"))?;
        let port = match tail.strip_prefix(':') {
            Some(port) => parse_port(port)?,
            None if tail.is_empty() => None,
            None => return Err(invalid("proxy address is malformed")),
        };
        if host.contains(is_foreign_to_host) {
            return Err(invalid("server address contains invalid characters"));
        }
        let host = format!("[{host}]");
        return Ok(ServerName { host, port });
    }
    match raw.matches(':').count() {
        0 | 1 => {
            let (host, port) = raw.split_once(':').unwrap_or((raw, ""));
            Ok(ServerName {
                host: clean_host(host)?.to_owned(),
                port: parse_port(port)?,
            })
        }
        _ => Err(invalid("wrap an IPv6 proxy address in [brackets]")),
    }
}

/// The address of the registrar, as it stands in the requests of a line.
pub(super) fn registrar_uri(
    host: &str,
    port: Option<u16>,
    transport: Transport,
) -> Result<Uri, rsipstack::sip::Error> {
    let port = port.unwrap_or(transport.default_port());
    let transport = match transport {
        Transport::Auto => "",
        Transport::Udp => ";transport=udp",
        Transport::Tcp => ";transport=tcp",
        Transport::Tls => ";transport=tls",
        // Tells `rsipstack` to look for the encrypted connection only.
        Transport::Wss => ";transport=wss",
    };
    Uri::try_from(format!("sip:{host}:{port}{transport}"))
}

impl LineParams {
    pub fn from_line(line: &SipLine) -> SipResult<Self> {
        let username = match clean_name(&line.username)? {
            "" => clean_name(&line.extension)?,
            name => name,
        };
        if username.is_empty() {
            return Err(invalid("user name is empty"));
        }
        if line.has_password && line.password.is_empty() {
            return Err(invalid(
                "the password could not be read from the OS keychain",
            ));
        }

        let domain = line.domain.trim();
        let registrar = line.sip_server.trim();
        let aor_host = clean_host(if domain.is_empty() { registrar } else { domain })?;
        let port = line.port.map(NonZeroU16::get);
        let server = registrar_uri(aor_host, port, line.transport)
            .map_err(|err| SipError::Sip(format!("invalid server address: {err}")))?;

        // The proxy, or a registrar that differs from the SIP domain, receives the packets.
        let proxy = match line.outbound_proxy.trim() {
            "" => registrar,
            proxy => proxy,
        };
        let hop_is_domain = proxy.is_empty() || proxy.eq_ignore_ascii_case(aor_host);
        let hop = server_at(if hop_is_domain { aor_host } else { proxy }, port)?;
        let backup = Some(line.backup_server.trim())
            .filter(|server| !server.is_empty())
            .map(|server| server_at(server, line.backup_port.map(NonZeroU16::get).or(port)))
            .transpose()?;

        let stun_server = Some(line.stun_server.trim())
            .filter(|server| line.stun_enabled && !server.is_empty())
            .map(server_name)
            .transpose()?;

        let expires_secs = line
            .register_expires
            .map_or(DEFAULT_REGISTER_EXPIRES_SECS, NonZeroU32::get);

        let auth_username = Some(clean_name(&line.auth_id)?)
            .filter(|id| !id.is_empty() && *id != username)
            .map(str::to_owned);

        Ok(Self {
            line_id: line.id,
            transport: line.transport,
            long_invite_over_tcp: line.long_invite_over_tcp,
            check_srtp_tag: line.check_srtp_tag,
            dtls_certificate: match line.srtp {
                SrtpMode::Dtls => line.dtls_certificate,
                _ => DtlsCertificate::default(),
            },
            // On another transport the path is not used, so a bad one does no harm.
            ws_path: match line.transport {
                Transport::Wss => ws_path(&line.ws_path)?,
                _ => String::new(),
            },
            server,
            port,
            hop,
            hop_is_domain,
            backup,
            expires_secs,
            username: username.to_owned(),
            auth_username,
            password: Zeroizing::new(line.password.clone()),
            dtmf: line.dtmf,
            dnd_answer: line.dnd.answer,
            dnd_sync: line.dnd.sync,
            publish_state: line.publish_state,
            transfer: line.transfer,
            transfer_dtmf: line.transfer_dtmf.clone(),
            park_target: line.park_target.trim().to_owned(),
            pickup_prefix: line.pickup_prefix.trim().to_owned(),
            extension_list: line.extension_list.trim().to_owned(),
            parking_list: line.parking_list.trim().to_owned(),
            srtp: line.srtp,
            ice: line.ice_enabled,
            stun_server,
            turn: turn_params(line)?,
            codecs: offered_codecs(line),
        })
    }
}

#[cfg(test)]
mod tests;
