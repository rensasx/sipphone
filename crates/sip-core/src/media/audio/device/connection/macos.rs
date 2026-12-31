//! macOS lists the microphone and the speaker of a headset as two devices of one name. Core Audio is
//! asked how they are connected, because `cpal` does not tell it.

use std::ffi::c_void;
use std::ptr::{NonNull, null};

use cpal::traits::DeviceTrait;
use objc2_core_audio::{
    AudioObjectGetPropertyData, AudioObjectID, AudioObjectPropertyAddress,
    AudioObjectPropertyScope, AudioObjectPropertySelector, kAudioDevicePropertyStreams,
    kAudioDevicePropertyTransportType, kAudioDeviceTransportTypeAVB,
    kAudioDeviceTransportTypeAirPlay, kAudioDeviceTransportTypeBluetooth,
    kAudioDeviceTransportTypeBluetoothLE, kAudioDeviceTransportTypeBuiltIn,
    kAudioDeviceTransportTypeDisplayPort, kAudioDeviceTransportTypeFireWire,
    kAudioDeviceTransportTypeHDMI, kAudioDeviceTransportTypePCI,
    kAudioDeviceTransportTypeThunderbolt, kAudioDeviceTransportTypeUSB,
    kAudioDeviceTransportTypeUnknown, kAudioHardwarePropertyTranslateUIDToDevice,
    kAudioObjectPropertyElementMain, kAudioObjectPropertyScopeGlobal,
    kAudioObjectPropertyScopeInput, kAudioObjectPropertyScopeOutput, kAudioObjectSystemObject,
    kAudioStreamPropertyTerminalType, kAudioStreamTerminalTypeHeadphones,
    kAudioStreamTerminalTypeHeadsetMicrophone,
};
use objc2_core_foundation::CFString;

use super::{Connection, Kind};

/// What Core Audio answers when there is no such device.
const NO_DEVICE: AudioObjectID = 0;

/// Terminals that are worn. The built-in sound of a Mac does not use the names of Core Audio but the
/// numbers of the USB standard ("Universal Serial Bus Device Class Definition for Terminal Types").
const WORN: [u32; 5] = [
    kAudioStreamTerminalTypeHeadphones,
    kAudioStreamTerminalTypeHeadsetMicrophone,
    USB_HEADPHONES,
    USB_HANDSET,
    USB_HEADSET,
];
const USB_HEADPHONES: u32 = 0x0302;
const USB_HANDSET: u32 = 0x0401;
const USB_HEADSET: u32 = 0x0402;

pub(in super::super) fn connection(device: &cpal::Device, input: bool) -> Connection {
    let object = device.id().ok().and_then(|id| object(id.id()));
    // SAFETY: this property takes no qualifier.
    let transport = object.and_then(|object| unsafe {
        let everywhere = kAudioObjectPropertyScopeGlobal;
        number(
            object,
            kAudioDevicePropertyTransportType,
            everywhere,
            0,
            null(),
        )
    });
    let Some((object, transport)) = object.zip(transport) else {
        return Connection {
            kind: Kind::Unknown,
            behind: None,
        };
    };
    let kind = if on_the_head(object, input) {
        Kind::Worn
    } else {
        kind(transport)
    };
    let can_be_headset = [
        kAudioDeviceTransportTypeUSB,
        kAudioDeviceTransportTypeBluetooth,
        kAudioDeviceTransportTypeBluetoothLE,
    ];
    let described = device.description().ok();
    Connection {
        kind,
        behind: described
            .filter(|_| can_be_headset.contains(&transport))
            .map(|described| described.name().to_owned()),
    }
}

fn kind(transport: u32) -> Kind {
    match transport {
        transport if transport == kAudioDeviceTransportTypeBuiltIn => Kind::BuiltIn,
        transport
            if [
                kAudioDeviceTransportTypeUSB,
                kAudioDeviceTransportTypePCI,
                kAudioDeviceTransportTypeThunderbolt,
                kAudioDeviceTransportTypeFireWire,
                kAudioDeviceTransportTypeAVB,
            ]
            .contains(&transport) =>
        {
            Kind::External
        }
        transport
            if [
                kAudioDeviceTransportTypeHDMI,
                kAudioDeviceTransportTypeDisplayPort,
                kAudioDeviceTransportTypeAirPlay,
            ]
            .contains(&transport) =>
        {
            Kind::Display
        }
        // A Bluetooth speaker does not differ from a headset here.
        transport
            if [
                kAudioDeviceTransportTypeBluetooth,
                kAudioDeviceTransportTypeBluetoothLE,
            ]
            .contains(&transport) =>
        {
            Kind::Worn
        }
        transport if transport == kAudioDeviceTransportTypeUnknown => Kind::Unknown,
        // Aggregate and virtual devices, and the microphone of an iPhone.
        _ => Kind::Other,
    }
}

/// Whether what is plugged into the jack is worn: the built-in sound has a device for it.
fn on_the_head(device: AudioObjectID, input: bool) -> bool {
    let scope = if input {
        kAudioObjectPropertyScopeInput
    } else {
        kAudioObjectPropertyScopeOutput
    };
    // SAFETY: neither property takes a qualifier. The first one is a list, of which the first stream
    // is read.
    let terminal = unsafe {
        number(device, kAudioDevicePropertyStreams, scope, 0, null()).and_then(|stream| {
            let everywhere = kAudioObjectPropertyScopeGlobal;
            number(
                stream,
                kAudioStreamPropertyTerminalType,
                everywhere,
                0,
                null(),
            )
        })
    };
    terminal.is_some_and(|terminal| WORN.contains(&terminal))
}

/// The device with this identifier.
fn object(uid: &str) -> Option<AudioObjectID> {
    let uid = CFString::from_str(uid);
    let uid: *const CFString = &raw const *uid;
    // SAFETY: this property takes a pointer to a `CFStringRef`; `uid` outlives the call.
    let device = unsafe {
        number(
            kAudioObjectSystemObject as AudioObjectID,
            kAudioHardwarePropertyTranslateUIDToDevice,
            kAudioObjectPropertyScopeGlobal,
            size_of_val(&uid) as u32,
            (&raw const uid).cast(),
        )
    };
    device.filter(|device| *device != NO_DEVICE)
}

/// Reads a property that is one `u32`, or the first one of several.
///
/// # Safety
/// `qualifier` points to `qualifier_size` bytes of what the property asks for.
unsafe fn number(
    object: AudioObjectID,
    property: AudioObjectPropertySelector,
    scope: AudioObjectPropertyScope,
    qualifier_size: u32,
    qualifier: *const c_void,
) -> Option<u32> {
    let address = AudioObjectPropertyAddress {
        mSelector: property,
        mScope: scope,
        mElement: kAudioObjectPropertyElementMain,
    };
    let mut value = 0u32;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: the address, the size and the value are valid for the call, and Core Audio writes at
    // most `size` bytes; the caller answers for the qualifier.
    let status = unsafe {
        AudioObjectGetPropertyData(
            object,
            NonNull::from(&address),
            qualifier_size,
            qualifier,
            NonNull::from(&mut size),
            NonNull::from(&mut value).cast(),
        )
    };
    // A device without streams answers with nothing.
    (status == 0 && size == size_of::<u32>() as u32).then_some(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_core_audio::{
        kAudioDeviceTransportTypeAggregate, kAudioDeviceTransportTypeContinuityCaptureWireless,
        kAudioDeviceTransportTypeVirtual,
    };

    #[test]
    fn what_other_programs_and_the_phone_bring_is_no_part_of_the_computer() {
        for transport in [
            kAudioDeviceTransportTypeVirtual,
            kAudioDeviceTransportTypeAggregate,
            kAudioDeviceTransportTypeContinuityCaptureWireless,
        ] {
            assert_eq!(kind(transport), Kind::Other);
        }
        assert_eq!(kind(kAudioDeviceTransportTypeBuiltIn), Kind::BuiltIn);
        assert_eq!(kind(kAudioDeviceTransportTypeUSB), Kind::External);
        assert_eq!(kind(kAudioDeviceTransportTypeHDMI), Kind::Display);
        assert_eq!(kind(kAudioDeviceTransportTypeBluetooth), Kind::Worn);
    }
}
