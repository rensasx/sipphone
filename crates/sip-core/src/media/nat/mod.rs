//! Getting the audio through NAT: our public address (STUN), a relay for when nothing else gets
//! through (TURN) and the path both sides can use (ICE).

pub mod carrier;
#[cfg(test)]
pub mod fake_turn;
pub mod ice;
pub mod lease;
mod message;
pub mod rests;
pub mod route;
pub mod socket;
pub mod stun;
pub mod turn;
