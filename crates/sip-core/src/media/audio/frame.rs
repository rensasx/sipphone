//! The sound inside the hub: its rate and the length of one frame.

use crate::media::rtp::PTIME_MS;

/// The rate of Opus, of everything that is done to the sound, and of most sound devices.
pub const HUB_RATE: u32 = 48_000;
/// Samples in one frame: as much sound as a packet holds.
pub const HUB_FRAME: usize = (HUB_RATE * PTIME_MS / 1000) as usize;
