//! Wire-level tests: fake far ends speak SIP and RTP over real sockets to the real engine.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use md5::{Digest, Md5};
use rcgen::{
    BasicConstraints, CertificateParams, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair,
    KeyUsagePurpose,
};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};

mod auto_transport;
mod blf;
mod call;
mod digest;
mod fakes;
mod feature_sync;
mod gaps;
mod ipv6;
mod line_change;
mod mailbox;
mod moved_line;
mod names;
mod nat64;
mod network_change;
#[cfg(not(windows))]
mod other_ip_version;
mod public_address;
mod publication;
mod registration;
pub(super) mod robustness;
mod security;
mod server_check;
mod speakerphone;
mod tls_names;
mod websocket;

use super::SipHandle as SipClient;
use crate::AudioBackend;
use crate::{
    AudioChoice, LineId, RegistrationState, SipCommand, SipEvent, SipLine, SipResult, Transport,
};
use crate::{EngineConfig, NetworkBackend, TlsTrust};

pub(super) const REALM: &str = "pbx.test";
pub(super) const NONCE: &str = "9f3a1c";
pub(super) const AUTH_ID: &str = "alice-auth";
pub(super) const PASSWORD: &str = "s3cret-pw";
pub(super) const LINE_ID: LineId = LineId::from_u128(7);
pub(super) const REGISTER_EXPIRES: &str = "120";
pub(super) const WAIT: Duration = Duration::from_secs(15);
/// Short enough that an unreachable registrar fails quickly.
pub(super) const TEST_REQUEST_TIMEOUT: Duration = Duration::from_secs(2);
pub(super) const UNREGISTER_WAIT: Duration = Duration::from_secs(2);
/// Long enough that no test call is cut off for silence unless it asks for a short one.
pub(super) const TEST_MEDIA_TIMEOUT: Duration = Duration::from_secs(60);
/// Session timers stay off in the general tests so their INVITEs stay plain.
pub(super) const TEST_SESSION_TIMER_SECS: u32 = 0;

type Seen = Arc<Mutex<Vec<String>>>;

pub(super) fn md5_hex(text: &str) -> String {
    Md5::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub(super) fn header<'a>(message: &'a str, name: &str) -> Option<&'a str> {
    message.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.trim().eq_ignore_ascii_case(name).then(|| value.trim())
    })
}

pub(super) fn quoted_param(header_value: &str, key: &str) -> Option<String> {
    let start = header_value.find(&format!("{key}=\""))? + key.len() + 2;
    let len = header_value[start..].find('"')?;
    Some(header_value[start..start + len].to_owned())
}

/// A line that asks its PBX for nothing but what the test is about: the other subscriptions and the
/// PUBLISH have tests of their own.
pub(super) fn plain_line() -> SipLine {
    let mut line = SipLine::new_template(LINE_ID, 1);
    line.dnd.sync = false;
    line.publish_state = false;
    line
}

/// Answers a REGISTER like a PBX: challenge first, then accept only a correct Digest response.
pub(super) fn reply(request: &str, expected_password: &str) -> Option<String> {
    if !request.starts_with("REGISTER ") {
        return None;
    }
    let (code, reason, challenge) = match header(request, "Authorization") {
        None => (401, "Unauthorized", true),
        Some(auth) => {
            let uri = quoted_param(auth, "uri").unwrap_or_default();
            let ha1 = md5_hex(&format!("{AUTH_ID}:{REALM}:{expected_password}"));
            let ha2 = md5_hex(&format!("REGISTER:{uri}"));
            let expected = md5_hex(&format!("{ha1}:{NONCE}:{ha2}"));
            let valid = quoted_param(auth, "username").as_deref() == Some(AUTH_ID)
                && quoted_param(auth, "response").as_deref() == Some(expected.as_str());
            if valid {
                (200, "OK", false)
            } else {
                (403, "Forbidden", false)
            }
        }
    };

    let mut out = format!("SIP/2.0 {code} {reason}\r\n");
    for line in request.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        if key.eq_ignore_ascii_case("via")
            || key.eq_ignore_ascii_case("from")
            || key.eq_ignore_ascii_case("call-id")
            || key.eq_ignore_ascii_case("cseq")
        {
            out.push_str(&format!("{key}:{value}\r\n"));
        } else if key.eq_ignore_ascii_case("to") {
            let tagged = if value.contains("tag=") {
                value.to_owned()
            } else {
                format!("{value};tag=srv")
            };
            out.push_str(&format!("To:{tagged}\r\n"));
        }
    }
    if challenge {
        out.push_str(&format!(
            "WWW-Authenticate: Digest realm=\"{REALM}\", nonce=\"{NONCE}\", algorithm=MD5\r\n"
        ));
    }
    if code == 200
        && let Some(contact) = header(request, "Contact")
    {
        let expires = header(request, "Expires").unwrap_or(REGISTER_EXPIRES);
        out.push_str(&format!("Contact: {contact};expires={expires}\r\n"));
    }
    out.push_str("Content-Length: 0\r\n\r\n");
    Some(out)
}

pub(super) struct TestCa {
    pem: String,
    issuer: Issuer<'static, KeyPair>,
}

pub(super) fn test_ca() -> TestCa {
    let mut params = CertificateParams::new(Vec::<String>::new()).expect("ca params");
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
    let key = KeyPair::generate().expect("ca key");
    let cert = params.self_signed(&key).expect("ca cert");
    TestCa {
        pem: cert.pem(),
        issuer: Issuer::new(params, key),
    }
}

/// A TLS acceptor whose certificate for 127.0.0.1 is signed by `ca`.
// `builder()` only warns that it ignores post-quantum suites; this test server does not need them.
pub(super) fn tls_acceptor(ca: &TestCa) -> TlsAcceptor {
    tls_acceptor_with_pin(ca).0
}

fn tls_acceptor_with_pin(ca: &TestCa) -> (TlsAcceptor, String) {
    tls_acceptor_for(ca, "127.0.0.1")
}

/// The same with a certificate for `name` alone.
#[allow(deprecated)]
fn tls_acceptor_for(ca: &TestCa, name: &str) -> (TlsAcceptor, String) {
    use base64::Engine as _;
    use rcgen::PublicKeyData;
    use sha2::{Digest, Sha256};

    let mut params = CertificateParams::new(vec![name.to_owned()]).expect("leaf params");
    params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
    params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
    let key = KeyPair::generate().expect("leaf key");
    let cert = params.signed_by(&key, &ca.issuer).expect("leaf cert");
    let digest: [u8; 32] = Sha256::digest(key.subject_public_key_info()).into();
    let pin = format!(
        "sha256/{}",
        base64::engine::general_purpose::STANDARD.encode(digest)
    );
    let config = ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(
            vec![CertificateDer::from(cert.der().to_vec())],
            PrivateKeyDer::from(PrivatePkcs8KeyDer::from(key.serialize_der())),
        )
        .expect("server config");
    (TlsAcceptor::from(Arc::new(config)), pin)
}

pub(super) fn client(trust_pem: &str) -> (SipClient, UnboundedReceiver<SipEvent>) {
    client_with_media_timeout(trust_pem, TEST_MEDIA_TIMEOUT)
}

pub(super) fn client_with_media_timeout(
    trust_pem: &str,
    media_timeout: Duration,
) -> (SipClient, UnboundedReceiver<SipEvent>) {
    client_with_options(trust_pem, media_timeout, TEST_SESSION_TIMER_SECS)
}

pub(super) fn client_with_options(
    trust_pem: &str,
    media_timeout: Duration,
    session_timer_secs: u32,
) -> (SipClient, UnboundedReceiver<SipEvent>) {
    SipClient::start(test_config(trust_pem, media_timeout, session_timer_secs))
        .expect("engine starts")
}

pub(super) fn test_config(
    trust_pem: &str,
    media_timeout: Duration,
    session_timer_secs: u32,
) -> EngineConfig {
    EngineConfig {
        unregister_timeout: UNREGISTER_WAIT,
        server_check_interval: Duration::ZERO,
        watch_network: true,
        notify_wait: WAIT,
        media_timeout,
        session_timer_secs,
        request_timeout: TEST_REQUEST_TIMEOUT,
        max_calls: 8,
        max_conference_calls: 3,
        tls_trust: TlsTrust::Pem(trust_pem.as_bytes().to_vec()),
        tls_spki_pins: Vec::new(),
        tls_client_identity: None,
        audio: AudioBackend::Silent,
        manage_audio: true,
        network: NetworkBackend::System,
    }
}

/// The call-by-call helpers the wire tests read best with, each one a single `SipCommand`.
pub(super) trait Commands {
    fn register(&mut self, line: &SipLine) -> SipResult<()>;
    fn dial(&mut self, line: &SipLine, target: &str, audio: AudioChoice) -> SipResult<u64>;
    fn answer(&mut self, call_id: u64, audio: AudioChoice) -> SipResult<()>;
    fn reject(&mut self, call_id: u64) -> SipResult<()>;
    fn hangup(&mut self, call_id: u64) -> SipResult<()>;
    fn set_call_waiting(&mut self, enabled: bool) -> SipResult<()>;
    fn transfer(&mut self, call_id: u64, target: &str) -> SipResult<()>;
    fn park(&mut self, call_id: u64) -> SipResult<()>;
    fn send_dtmf(&mut self, call_id: u64, digit: char) -> SipResult<()>;
    fn watch_blf(&mut self, line: &SipLine, targets: &[String]) -> SipResult<()>;
}

impl Commands for SipClient {
    fn register(&mut self, line: &SipLine) -> SipResult<()> {
        self.send(SipCommand::Register { line: line.clone() })
    }
    fn dial(&mut self, line: &SipLine, target: &str, audio: AudioChoice) -> SipResult<u64> {
        let call_id = self.next_call_id();
        self.send(SipCommand::Call {
            call_id,
            line: line.clone(),
            target: target.to_owned(),
            audio,
        })?;
        Ok(call_id)
    }
    fn answer(&mut self, call_id: u64, audio: AudioChoice) -> SipResult<()> {
        self.send(SipCommand::Answer { call_id, audio })
    }
    fn reject(&mut self, call_id: u64) -> SipResult<()> {
        self.send(SipCommand::Reject { call_id })
    }
    fn hangup(&mut self, call_id: u64) -> SipResult<()> {
        self.send(SipCommand::Hangup { call_id })
    }
    fn set_call_waiting(&mut self, enabled: bool) -> SipResult<()> {
        self.send(SipCommand::SetCallWaiting { enabled })
    }
    fn transfer(&mut self, call_id: u64, target: &str) -> SipResult<()> {
        self.send(SipCommand::Transfer {
            call_id,
            target: target.to_owned(),
        })
    }
    fn park(&mut self, call_id: u64) -> SipResult<()> {
        self.send(SipCommand::Park { call_id })
    }
    fn send_dtmf(&mut self, call_id: u64, digit: char) -> SipResult<()> {
        self.send(SipCommand::SendDtmf { call_id, digit })
    }
    fn watch_blf(&mut self, line: &SipLine, targets: &[String]) -> SipResult<()> {
        self.send(SipCommand::WatchBlf {
            line: line.clone(),
            targets: targets.to_vec(),
        })
    }
}

async fn wait_for(
    events: &mut UnboundedReceiver<SipEvent>,
    wanted: impl Fn(&RegistrationState) -> bool,
) -> RegistrationState {
    let found = tokio::time::timeout(WAIT, async {
        while let Some(event) = events.recv().await {
            let SipEvent::Registration { line_id, state } = event else {
                continue;
            };
            assert_eq!(line_id, LINE_ID);
            if wanted(&state) {
                return Some(state);
            }
        }
        None
    })
    .await
    .expect("timed out waiting for a registration event");
    found.expect("event stream ended")
}

fn is_failed(state: &RegistrationState) -> bool {
    matches!(state, RegistrationState::Failed { .. })
}
