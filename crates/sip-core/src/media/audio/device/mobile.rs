//! Android and iOS: the system picks the microphone and the speaker, and moves the sound to a
//! headset when one is connected.

use cpal::traits::HostTrait;

use super::Arrivals;
use super::native::audio_err;
use crate::AudioChoice;
use crate::error::SipResult;

pub(super) fn pair(
    _: &AudioChoice,
    _: bool,
    _: &Arrivals,
) -> SipResult<(cpal::Device, cpal::Device)> {
    let host = cpal::default_host();
    let devices = host
        .default_input_device()
        .zip(host.default_output_device());
    devices.ok_or_else(|| audio_err("no default audio device"))
}
