//! Windows tells how an audio endpoint is connected and what it is; both endpoints of a headset carry
//! the name of its interface.

use cpal::traits::DeviceTrait;
use cpal::{DeviceType, InterfaceType};

use super::{Connection, Kind};

pub(in super::super) fn connection(device: &cpal::Device, input: bool) -> Connection {
    let Ok(described) = device.description() else {
        return Connection {
            kind: Kind::Unknown,
            behind: None,
        };
    };
    let (interface, what) = (described.interface_type(), described.device_type());
    let connected = matches!(interface, InterfaceType::Usb | InterfaceType::Bluetooth);
    // The hands-free part of a Bluetooth headset does not say how it is connected.
    let is_headset = matches!(what, DeviceType::Headset | DeviceType::Handset);
    Connection {
        kind: kind(interface, what, input),
        behind: described
            .driver()
            .filter(|_| connected || is_headset)
            .map(str::to_owned),
    }
}

fn kind(interface: InterfaceType, what: DeviceType, input: bool) -> Kind {
    let worn = matches!(
        what,
        DeviceType::Headphones | DeviceType::Headset | DeviceType::Handset
    );
    if worn || interface == InterfaceType::Bluetooth {
        return Kind::Worn;
    }
    // Line inputs, and the one that records what the speakers play.
    if input && what != DeviceType::Microphone {
        return Kind::Other;
    }
    match interface {
        InterfaceType::Virtual | InterfaceType::Aggregate => Kind::Other,
        InterfaceType::Usb | InterfaceType::FireWire | InterfaceType::Thunderbolt => Kind::External,
        // A graphics card is on the bus of the built-in sound too, but calls its outputs no speakers.
        InterfaceType::BuiltIn | InterfaceType::Pci
            if matches!(what, DeviceType::Speaker | DeviceType::Microphone) =>
        {
            Kind::BuiltIn
        }
        InterfaceType::BuiltIn
        | InterfaceType::Pci
        | InterfaceType::Hdmi
        | InterfaceType::DisplayPort
        | InterfaceType::Spdif
        | InterfaceType::Network => Kind::Display,
        // The buses of some laptops, but also of some devices that programs make up.
        _ => Kind::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_windows_says_of_an_endpoint_tells_whether_it_is_a_loudspeaker() {
        let speaker = |interface, what| kind(interface, what, false);
        use {DeviceType as T, InterfaceType as I};
        assert_eq!(speaker(I::BuiltIn, T::Speaker), Kind::BuiltIn);
        assert_eq!(speaker(I::BuiltIn, T::Headphones), Kind::Worn);
        assert_eq!(speaker(I::BuiltIn, T::Unknown), Kind::Display);
        assert_eq!(speaker(I::Hdmi, T::Unknown), Kind::Display);
        assert_eq!(speaker(I::Usb, T::Speaker), Kind::External);
        assert_eq!(speaker(I::Bluetooth, T::Speaker), Kind::Worn);
        assert_eq!(speaker(I::Virtual, T::Speaker), Kind::Other);
        assert_eq!(speaker(I::Unknown, T::Speaker), Kind::Unknown);
    }

    #[test]
    fn what_records_the_speakers_is_no_microphone() {
        let input = |what| kind(InterfaceType::BuiltIn, what, true);
        assert_eq!(input(DeviceType::Microphone), Kind::BuiltIn);
        assert_eq!(input(DeviceType::Unknown), Kind::Other);
    }
}
