//! Digits typed during a call: how they travel, and a transfer that is typed instead of asked for.

use serde::{Deserialize, Serialize};

/// DTMF signaling method for a SIP line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DtmfMode {
    /// What the far end of each call takes: RTP events, else SIP INFO, else tones in the sound.
    Auto,
    /// RTP events; RFC 2833 is the older text of the same. Tones for a far end without them.
    Rfc4733,
    SipInfo,
    Inband,
}

impl DtmfMode {
    pub const ALL: [Self; 4] = [Self::Auto, Self::Rfc4733, Self::SipInfo, Self::Inband];

    pub fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto",
            Self::Rfc4733 => "RFC 4733",
            Self::SipInfo => "SIP INFO",
            Self::Inband => "Inband",
        }
    }
}

/// How the PBX is asked to transfer a call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TransferMethod {
    /// SIP REFER (RFC 3515): the standard way; most PBXs support it.
    #[default]
    Refer,
    /// The PBX's own DTMF feature code (for example Asterisk `features.conf`), typed as DTMF.
    Dtmf,
}

impl TransferMethod {
    pub const ALL: [Self; 2] = [Self::Refer, Self::Dtmf];

    pub fn label(self) -> &'static str {
        match self {
            Self::Refer => "SIP REFER",
            Self::Dtmf => "DTMF code",
        }
    }
}

/// Placeholder in the transfer DTMF template that stands for the number to transfer to.
pub const TRANSFER_NUMBER_PLACEHOLDER: &str = "{number}";

pub(super) fn default_transfer_dtmf() -> String {
    // Asterisk's stock blind-transfer feature code, then the number, then `#`.
    String::from("#1{number}#")
}
