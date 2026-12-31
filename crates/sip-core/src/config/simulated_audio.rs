//! Sound devices that behave as a test wants.

use crate::error::SipResult;
use crate::media::audio::device::{Arrivals, Devices};
use crate::{AudioChoice, DeviceNames};

/// Opens the wanted devices.
pub type Open = fn(&AudioChoice, bool, &Arrivals) -> SipResult<Devices>;
/// The devices that would be opened now.
pub type Names = fn(&AudioChoice, bool, &Arrivals) -> Option<DeviceNames>;
/// Whether the system has left the sound on the loudspeaker.
pub type KeepsLoudspeaker = fn() -> bool;
