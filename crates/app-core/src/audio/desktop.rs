//! The audio devices of macOS, Windows and Linux.

use cpal::traits::{DeviceTrait, HostTrait};

use super::AudioInventory;
use crate::models::SYSTEM_DEFAULT;

/// The devices that are connected now.
pub fn enumerate_audio_devices() -> AudioInventory {
    let host = cpal::default_host();
    let inputs = collect_devices(host.default_input_device(), host.input_devices().ok());
    let outputs = collect_devices(host.default_output_device(), host.output_devices().ok());

    AudioInventory {
        inputs,
        outputs,
        is_mobile_routing: false,
    }
}

fn collect_devices<I>(default_dev: Option<cpal::Device>, devices: Option<I>) -> Vec<String>
where
    I: Iterator<Item = cpal::Device>,
{
    let mut out = Vec::new();
    let default_name =
        default_dev.and_then(|d| d.description().ok().map(|desc| desc.name().to_owned()));
    match default_name {
        Some(name) => out.push(format!("{SYSTEM_DEFAULT} ({name})")),
        None => out.push(String::from(SYSTEM_DEFAULT)),
    }
    if let Some(devs) = devices {
        for dev in devs {
            if let Ok(desc) = dev.description() {
                let name = desc.name().to_owned();
                if !out.contains(&name) {
                    out.push(name);
                }
            }
        }
    }
    out
}
