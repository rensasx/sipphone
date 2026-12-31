//! Media security: SRTP, SRTCP, where their keys come from (SDES or DTLS) and which of the two a
//! call gets.

pub mod dtls;
mod gcm;
pub mod protection;
pub mod sdes;
pub mod srtcp;
pub mod srtp;
mod stream;
