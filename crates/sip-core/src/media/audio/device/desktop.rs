//! macOS, Windows and Linux: the devices the user chose, a headset that is connected, or a loudspeaker.

use cpal::traits::{DeviceTrait, HostTrait};

use super::Arrivals;
use super::connection::{Part, connection};
use super::headset::headset;
use super::loudspeaker::Lineup;
use super::native::{audio_err, name_of};
use crate::AudioChoice;
use crate::error::SipResult;

/// The devices are ready to open at any time.
pub(super) fn prepare(_speakerphone: bool) -> SipResult<()> {
    Ok(())
}

/// Nobody but the engine moves the sound.
pub(super) fn keeps_loudspeaker() -> bool {
    true
}

/// The microphone and the speaker to use now. Without a loudspeaker the call stays where it is.
pub(super) fn pair(
    choice: &AudioChoice,
    speakerphone: bool,
    arrivals: &Arrivals,
) -> SipResult<(cpal::Device, cpal::Device)> {
    if speakerphone {
        let lineup = lineup();
        if let Some(loudspeaker) = lineup.loudspeaker(choice) {
            let microphone = match lineup.microphone(choice, loudspeaker) {
                Some(microphone) => microphone.device.clone(),
                None => normal_pair(choice, arrivals)?.0,
            };
            return Ok((microphone, loudspeaker.device.clone()));
        }
    }
    normal_pair(choice, arrivals)
}

/// Whether there is a loudspeaker to take the call to.
pub(super) fn can_speakerphone(choice: &AudioChoice, arrivals: &Arrivals) -> bool {
    normal_pair(choice, arrivals)
        .is_ok_and(|(_, speaker)| lineup().leads_elsewhere(choice, &id_of(&speaker)))
}

fn normal_pair(
    choice: &AudioChoice,
    arrivals: &Arrivals,
) -> SipResult<(cpal::Device, cpal::Device)> {
    if choice.prefer_headset {
        let host = cpal::default_host();
        let microphones = parts(host.input_devices().ok(), true);
        let speakers = parts(host.output_devices().ok(), false);
        if let Some(headset) = headset(microphones, speakers, choice, arrivals) {
            return Ok(headset);
        }
    }
    let microphone = find(&choice.microphone, true)?;
    Ok((microphone, find(&choice.speaker, false)?))
}

fn lineup() -> Lineup<cpal::Device> {
    let host = cpal::default_host();
    Lineup {
        microphones: parts(host.input_devices().ok(), true),
        speakers: parts(host.output_devices().ok(), false),
        default_microphone: host.default_input_device().as_ref().map(id_of),
        default_speaker: host.default_output_device().as_ref().map(id_of),
    }
}

fn parts(
    devices: Option<impl Iterator<Item = cpal::Device>>,
    input: bool,
) -> Vec<Part<cpal::Device>> {
    let part = |device: cpal::Device| Part {
        id: id_of(&device),
        name: name_of(&device),
        connection: connection(&device, input),
        device,
    };
    devices.into_iter().flatten().map(part).collect()
}

fn id_of(device: &cpal::Device) -> String {
    let id = device.id();
    id.map_or_else(|_| name_of(device), |id| id.id().to_owned())
}

fn find(name: &str, input: bool) -> SipResult<cpal::Device> {
    let host = cpal::default_host();
    let default = if input {
        host.default_input_device()
    } else {
        host.default_output_device()
    };
    if name.starts_with("System Default") || name.is_empty() {
        return default.ok_or_else(|| audio_err("no default audio device"));
    }
    let mut devices = if input {
        host.input_devices()
    } else {
        host.output_devices()
    }
    .map_err(audio_err)?;
    let named = devices.find(|d| d.description().ok().is_some_and(|desc| desc.name() == name));
    named
        .or(default)
        .ok_or_else(|| audio_err(format!("audio device '{name}' not found")))
}
