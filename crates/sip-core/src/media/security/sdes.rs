//! SDES offer/answer rules (RFC 4568) for the audio of one call: which keys end up protecting it.
//!
//! `Optional` offers the keys on a plain `RTP/AVP` line (the "optimistic" form Asterisk uses with
//! `media_encryption_optimistic`), so a peer that knows nothing of SRTP simply answers without
//! them. This form is outside the standard: RFC 4568 defines its suites for `RTP/SAVP`. `Mandatory`
//! offers that one and refuses any call that cannot be encrypted.

use crate::error::{SipError, SipResult};
use crate::line::SrtpMode;
use crate::media::sdp::keys::{Crypto, Suite};
use crate::media::sdp::{AudioSdp, Profile};

/// The two keys of an encrypted call: ours protects what we send, theirs checks what we receive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SrtpKeys {
    pub local: Crypto,
    pub remote: Crypto,
}

/// What the line demands of the answer to its offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SrtpRules {
    pub mode: SrtpMode,
    /// Whether the answer has to repeat the tag of our key line, not only its suite.
    pub check_tag: bool,
}

fn refused(why: &str) -> SipError {
    SipError::Sip(format!("{why} (488)"))
}

/// Adds our keys to an offer, one line per suite in our order of preference.
pub fn offer(sdp: &mut AudioSdp, mode: SrtpMode) -> SipResult<()> {
    if mode == SrtpMode::Disabled {
        return Ok(());
    }
    sdp.cryptos = Suite::ALL
        .into_iter()
        .zip(1..)
        .map(|(suite, tag)| Crypto::generate(tag, suite))
        .collect::<SipResult<_>>()?;
    if mode == SrtpMode::Mandatory {
        sdp.profile = Profile::Savp;
    }
    Ok(())
}

/// Reads the answer to our `offered` SDP: the keys to use, or `None` for plain RTP. The answer has to
/// name a suite we offered.
///
/// RFC 4568 section 5.1.3 wants its tag checked too. Only a line with `SipLine::check_srtp_tag` does
/// that: Asterisk 11.0 writes tag 1 into every answer, whichever line it took. The suite alone
/// names our key, because `offer` has one line for each.
pub fn read_answer(
    offered: &AudioSdp,
    answer: &AudioSdp,
    rules: SrtpRules,
) -> SipResult<Option<SrtpKeys>> {
    let SrtpRules { mode, check_tag } = rules;
    if mode == SrtpMode::Disabled || offered.cryptos.is_empty() {
        return Ok(None);
    }
    let Some(remote) = answer.cryptos.first() else {
        return match mode {
            SrtpMode::Mandatory => Err(SipError::Sip(
                "the far end does not encrypt the call, but this line requires SRTP".into(),
            )),
            _ if answer.profile.is_secure() => Err(SipError::Sip(
                "the far end wants SRTP but sent no usable key".into(),
            )),
            _ => Ok(None),
        };
    };
    let local = offered
        .cryptos
        .iter()
        .find(|c| c.suite == remote.suite && (!check_tag || c.tag == remote.tag))
        .ok_or_else(|| SipError::Sip("the far end chose a key line we never offered".into()))?;
    Ok(Some(SrtpKeys {
        local: local.clone(),
        remote: remote.clone(),
    }))
}

/// Chooses the keys for an incoming `offer`: the first line of the offerer's we support, answered
/// with a new key of our own under the same tag (RFC 4568 section 5.1.2). The caller puts `keys.local`
/// into its answer.
pub fn answer(offer: &AudioSdp, mode: SrtpMode) -> SipResult<Option<SrtpKeys>> {
    let remote = match (offer.cryptos.first(), mode) {
        (Some(remote), SrtpMode::Optional | SrtpMode::Mandatory) => remote,
        (None, SrtpMode::Mandatory) => {
            return Err(refused(
                "this line requires SRTP and the offer has no usable key",
            ));
        }
        (_, SrtpMode::Disabled) if offer.profile.is_secure() => {
            return Err(refused(
                "the offer requires SRTP, which is switched off on this line",
            ));
        }
        (None, _) if offer.profile.is_secure() => {
            return Err(refused("the offer requires SRTP but has no key we support"));
        }
        _ => return Ok(None),
    };
    Ok(Some(SrtpKeys {
        local: Crypto::generate(remote.tag, remote.suite)?,
        remote: remote.clone(),
    }))
}

/// Keys for a re-INVITE of a call that is already encrypted (RFC 4568 section 7.1.4): the peer may keep its key or send a
/// new one, ours stays. An offer without key lines changes nothing (the media stays encrypted
/// either way); one that only has another suite is refused.
pub fn renegotiate(current: &SrtpKeys, offer: &AudioSdp) -> SipResult<SrtpKeys> {
    if offer.cryptos.is_empty() {
        return Ok(current.clone());
    }
    let remote = offer
        .cryptos
        .iter()
        .find(|c| c.suite == current.remote.suite)
        .ok_or_else(|| refused("the re-INVITE offers no key for the suite in use"))?;
    Ok(SrtpKeys {
        local: current.local.with_tag(remote.tag),
        remote: remote.clone(),
    })
}

#[cfg(test)]
mod tests;
