//! What protects the audio of one call, as the offer and the answer agree on it. The rules of the
//! SDES keys are in `sdes`; those of the DTLS handshake are here.

use super::dtls::{Identity, Role};
use super::sdes::{self, SrtpKeys, SrtpRules};
use crate::contract::{DtlsParties, KeyExchange};
use crate::error::{SipError, SipResult};
use crate::line::SrtpMode;
use crate::media::sdp::certificate::{DtlsDescription, Fingerprint, Setup};
use crate::media::sdp::{AudioSdp, Profile};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Protection {
    Plain,
    /// The keys came in the SDP.
    Sdes(SrtpKeys),
    /// The keys are made on the audio socket, with whoever shows the certificate `theirs`.
    Dtls {
        role: Role,
        theirs: Fingerprint,
    },
}

fn refused(why: &str) -> SipError {
    SipError::Sip(format!("{why} (488)"))
}

/// Whether the keys are to be made with DTLS. An offer may leave the choice open.
fn is_dtls(offer: &AudioSdp, mode: SrtpMode) -> Option<DtlsDescription> {
    offer
        .dtls
        .filter(|_| mode == SrtpMode::Dtls || offer.cryptos.is_empty())
}

/// Puts what the line wants into our offer. `identity` is our certificate on a DTLS line.
pub fn offer(sdp: &mut AudioSdp, mode: SrtpMode, identity: Option<&Identity>) -> SipResult<()> {
    let Some(identity) = identity else {
        return sdes::offer(sdp, mode);
    };
    // What WebRTC offers (RFC 8827 section 6.5).
    sdp.profile = Profile::DtlsSavpf;
    sdp.dtls = Some(DtlsDescription {
        fingerprint: identity.fingerprint(),
        setup: Some(Setup::ActPass),
    });
    Ok(())
}

/// Reads the answer to our `offered` SDP.
pub fn read_answer(
    offered: &AudioSdp,
    answer: &AudioSdp,
    rules: SrtpRules,
) -> SipResult<Protection> {
    if offered.dtls.is_none() {
        let keys = sdes::read_answer(offered, answer, rules)?;
        return Ok(keys.map_or(Protection::Plain, Protection::Sdes));
    }
    let theirs = answer.dtls.ok_or_else(|| {
        SipError::Sip("the far end does not know DTLS-SRTP, but this line requires it".into())
    })?;
    Ok(Protection::Dtls {
        role: Role::answered(theirs.setup),
        theirs: theirs.fingerprint,
    })
}

/// Chooses the protection for an incoming `offer`.
pub fn answer(offer: &AudioSdp, mode: SrtpMode) -> SipResult<Protection> {
    match (is_dtls(offer, mode), mode) {
        (Some(theirs), SrtpMode::Optional | SrtpMode::Mandatory | SrtpMode::Dtls) => {
            Ok(Protection::Dtls {
                role: Role::answering(theirs.setup),
                theirs: theirs.fingerprint,
            })
        }
        (None, SrtpMode::Dtls) => Err(refused(
            "this line requires DTLS-SRTP and the offer has no usable fingerprint",
        )),
        _ => {
            let keys = sdes::answer(offer, mode)?;
            Ok(keys.map_or(Protection::Plain, Protection::Sdes))
        }
    }
}

/// What a re-INVITE of the far end leaves of the protection. The audio stays protected the way it
/// was: a call cannot switch to SRTP or to another certificate while it runs.
pub fn renegotiate(current: &Protection, offer: &AudioSdp) -> SipResult<Protection> {
    match current {
        Protection::Plain if offer.profile.is_secure() => Err(refused(
            "the re-INVITE requires SRTP on a call that started without it",
        )),
        Protection::Plain => Ok(Protection::Plain),
        Protection::Sdes(keys) => sdes::renegotiate(keys, offer).map(Protection::Sdes),
        Protection::Dtls { theirs, .. } => match offer.dtls {
            Some(new) if new.fingerprint != *theirs => {
                Err(refused("the re-INVITE has another certificate"))
            }
            _ => Ok(current.clone()),
        },
    }
}

impl Protection {
    /// Puts our side of it into an answer. `ours` is the fingerprint of our certificate.
    pub fn describe(&self, answer: &mut AudioSdp, ours: Option<Fingerprint>) {
        match self {
            Self::Plain => {}
            Self::Sdes(keys) => answer.cryptos = vec![keys.local.clone()],
            Self::Dtls { role, .. } => {
                answer.dtls = ours.map(|fingerprint| DtlsDescription {
                    fingerprint,
                    setup: Some(role.setup()),
                });
            }
        }
    }

    pub fn is_dtls(&self) -> bool {
        self.key_exchange() == Some(KeyExchange::Dtls)
    }

    /// Where the keys come from; `None` without encryption.
    pub fn key_exchange(&self) -> Option<KeyExchange> {
        match self {
            Self::Plain => None,
            Self::Sdes(_) => Some(KeyExchange::Sdes),
            Self::Dtls { .. } => Some(KeyExchange::Dtls),
        }
    }

    /// Who makes the keys with a handshake. `ours` is the fingerprint of our certificate.
    pub fn parties(&self, ours: Option<Fingerprint>) -> Option<DtlsParties> {
        match self {
            Self::Dtls { role, theirs } => Some(DtlsParties {
                we_open: *role == Role::Client,
                our_fingerprint: ours?.to_string(),
                their_fingerprint: theirs.to_string(),
            }),
            Self::Plain | Self::Sdes(_) => None,
        }
    }
}

#[cfg(test)]
mod tests;
