//! What a call says about the encryption of its audio. The audio itself is SRTP in every encrypted
//! call; what differs is where its keys come from.

/// Where the SRTP keys of a call come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyExchange {
    /// They were written into the SDP (`a=crypto`, RFC 4568).
    Sdes,
    /// Both sides made them with a DTLS handshake on the audio socket (RFC 5764).
    Dtls,
}

impl KeyExchange {
    /// The name of such an encryption; the same in every language.
    pub fn label(self) -> &'static str {
        match self {
            Self::Sdes => "SRTP",
            Self::Dtls => "DTLS-SRTP",
        }
    }
}

/// How the audio is protected at this moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioEncryption {
    Off,
    /// The DTLS handshake is still making the keys; until then no audio goes either way.
    AwaitingKeys,
    /// `suite` is the one in use, the same in both directions.
    On {
        keys: KeyExchange,
        suite: &'static str,
    },
}

/// Who took part in the DTLS handshake of a call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DtlsParties {
    /// We open the handshake; otherwise the far end does.
    pub we_open: bool,
    /// SHA-256 of the certificates, as in the SDP. The far end has to show the one named here.
    pub our_fingerprint: String,
    pub their_fingerprint: String,
}
