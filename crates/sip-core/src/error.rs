//! Typed errors of the SIP engine.

use thiserror::Error;

/// Error returned by engine commands and the media layer.
#[derive(Debug, Error)]
pub enum SipError {
    #[error("SIP error: {0}")]
    Sip(String),

    #[error("Audio error: {0}")]
    Audio(String),
}

pub type SipResult<T> = Result<T, SipError>;
