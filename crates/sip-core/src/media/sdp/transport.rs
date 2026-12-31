//! The SDP lines about the DTLS handshake (RFC 5763) and ICE (RFC 8839). They may stand in the media
//! section or, for all of them, before the first one.

use std::net::SocketAddr;

use is::Candidate;

use super::candidates::IceDescription;
use super::certificate::{DtlsDescription, Fingerprint, Setup};

/// The address for the audio in `a=remote-candidates` (RFC 8839 section 5.2).
fn chosen(value: &str) -> Option<SocketAddr> {
    let parts: Vec<&str> = value.split_whitespace().collect();
    let (streams, _) = parts.as_chunks::<3>();
    let [_, address, port] = streams.iter().find(|[component, ..]| *component == "1")?;
    Some(SocketAddr::new(address.parse().ok()?, port.parse().ok()?))
}

/// Gathers these lines of one section.
#[derive(Default)]
pub(super) struct TransportLines {
    fingerprint: Option<Fingerprint>,
    setup: Option<Setup>,
    ufrag: Option<String>,
    password: Option<String>,
    candidates: Vec<Candidate>,
    lite: bool,
    chosen: Option<SocketAddr>,
    /// The far end knows ICE but does without it in this call (RFC 8839 section 4.2.5).
    mismatch: bool,
}

impl TransportLines {
    /// Takes the value of an `a=` line; false when it is about something else.
    pub(super) fn read(&mut self, value: &str) -> bool {
        if value == "ice-lite" {
            self.lite = true;
            return true;
        }
        if value == "ice-mismatch" {
            self.mismatch = true;
            return true;
        }
        let Some((name, rest)) = value.split_once(':') else {
            return false;
        };
        match name {
            // One with a hash we do not know is skipped; the next one may do.
            "fingerprint" => self.fingerprint = self.fingerprint.or(Fingerprint::parse(rest)),
            "setup" => self.setup = Setup::parse(rest),
            "ice-ufrag" => self.ufrag = Some(rest.trim().to_owned()),
            "ice-pwd" => self.password = Some(rest.trim().to_owned()),
            // Such as a name of mDNS or a TCP address that cannot be used: the others may do.
            "candidate" => match Candidate::from_sdp_string(value) {
                Ok(candidate) if candidate.proto() == is::Protocol::Udp => {
                    self.candidates.push(candidate);
                }
                Ok(_) => {}
                Err(err) => tracing::debug!(%err, "an ICE candidate is left out"),
            },
            "remote-candidates" => self.chosen = chosen(rest),
            _ => return false,
        }
        true
    }

    /// What this section says, and `session` where it says nothing.
    pub(super) fn or(self, session: Self) -> (Option<DtlsDescription>, Option<IceDescription>) {
        let setup = self.setup.or(session.setup);
        let fingerprint = self.fingerprint.or(session.fingerprint);
        let credentials = self
            .ufrag
            .zip(self.password)
            .or(session.ufrag.zip(session.password));
        let lite = self.lite || session.lite;
        (
            fingerprint.map(|fingerprint| DtlsDescription { fingerprint, setup }),
            credentials
                .filter(|_| !self.mismatch)
                .map(|(ufrag, password)| IceDescription {
                    ufrag,
                    password,
                    candidates: self.candidates,
                    lite,
                    chosen: self.chosen,
                }),
        )
    }
}
