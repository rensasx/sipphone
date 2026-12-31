//! The lists of real computers, and what is taken from them.

use super::super::connection::Connection;
use super::*;

type Device = (&'static str, Kind, Option<&'static str>);

fn parts(devices: &[Device]) -> Vec<Part<&'static str>> {
    let part = |(name, kind, behind): &Device| Part {
        device: *name,
        id: (*name).to_owned(),
        name: (*name).to_owned(),
        connection: Connection {
            kind: *kind,
            behind: behind.map(str::to_owned),
        },
    };
    devices.iter().map(part).collect()
}

fn lineup(
    (microphones, default_microphone): (&[Device], &str),
    (speakers, default_speaker): (&[Device], &str),
) -> Lineup<&'static str> {
    Lineup {
        microphones: parts(microphones),
        speakers: parts(speakers),
        default_microphone: Some(default_microphone.to_owned()),
        default_speaker: Some(default_speaker.to_owned()),
    }
}

/// The microphone and the loudspeaker.
fn taken(
    lineup: &Lineup<&'static str>,
    choice: &AudioChoice,
) -> (Option<&'static str>, Option<&'static str>) {
    let loudspeaker = lineup.loudspeaker(choice);
    let microphone = loudspeaker.and_then(|speaker| lineup.microphone(choice, speaker));
    (
        microphone.map(|part| part.device),
        loudspeaker.map(|part| part.device),
    )
}

const USB_HEADSET: Device = ("C320", Kind::External, Some("C320"));

/// A MacBook with a monitor, as Core Audio lists it, and a headset that is the default device.
fn mac(headset: Device) -> Lineup<&'static str> {
    let microphones = [
        ("iPhone Microphone", Kind::Other, None),
        ("MacBook Pro Microphone", Kind::BuiltIn, None),
        ("Microsoft Teams Audio", Kind::Other, None),
        headset,
    ];
    let speakers = [
        ("Monitor", Kind::Display, None),
        ("MacBook Pro Speakers", Kind::BuiltIn, None),
        ("Microsoft Teams Audio", Kind::Other, None),
        headset,
    ];
    lineup((&microphones, headset.0), (&speakers, headset.0))
}

const MAC_ITSELF: (Option<&str>, Option<&str>) =
    (Some("MacBook Pro Microphone"), Some("MacBook Pro Speakers"));

#[test]
fn a_mac_speaks_itself_and_not_its_monitor_or_a_phone() {
    let bluetooth = ("AirPods", Kind::Worn, Some("AirPods"));
    let on_the_jack = ("External Headphones", Kind::Worn, None);
    for headset in [USB_HEADSET, bluetooth, on_the_jack] {
        let mac = mac(headset);
        let choice = AudioChoice::default();
        assert_eq!(taken(&mac, &choice), MAC_ITSELF, "{headset:?}");
        assert!(mac.leads_elsewhere(&choice, headset.0), "{headset:?}");
    }
}

#[test]
fn what_the_user_has_chosen_goes_first_and_then_the_default_device() {
    let mut mac = mac(USB_HEADSET);
    let monitor = Some("Monitor");
    let calls = AudioChoice {
        speaker: String::from("Monitor"),
        ..AudioChoice::default()
    };
    assert_eq!(taken(&mac, &calls).1, monitor);
    let own = AudioChoice {
        loudspeaker: Some(String::from("Microsoft Teams Audio")),
        ..calls.clone()
    };
    assert_eq!(taken(&mac, &own).1, Some("Microsoft Teams Audio"));
    let unplugged = AudioChoice {
        loudspeaker: Some(String::from("Gone")),
        ..AudioChoice::default()
    };
    assert_eq!(taken(&mac, &unplugged), MAC_ITSELF);
    mac.default_speaker = monitor.map(str::to_owned);
    assert_eq!(taken(&mac, &AudioChoice::default()).1, monitor);
    // A headset chosen for calls is no loudspeaker, a virtual default device neither.
    let headset = AudioChoice {
        microphone: String::from("C320"),
        speaker: String::from("C320"),
        ..AudioChoice::default()
    };
    mac.default_speaker = Some(String::from("Microsoft Teams Audio"));
    assert_eq!(taken(&mac, &headset), MAC_ITSELF);
}

#[test]
fn a_loudspeaker_with_a_microphone_uses_its_own() {
    let own = AudioChoice {
        loudspeaker: Some(String::from("C320")),
        ..AudioChoice::default()
    };
    assert_eq!(taken(&mac(USB_HEADSET), &own), (Some("C320"), Some("C320")));
}

#[test]
fn a_call_that_nobody_wears_goes_elsewhere_only_if_the_user_has_chosen_where() {
    let mac = mac(USB_HEADSET);
    let mut choice = AudioChoice::default();
    assert!(!mac.leads_elsewhere(&choice, "MacBook Pro Speakers"));
    assert!(!mac.leads_elsewhere(&choice, "Monitor"));
    choice.loudspeaker = Some(String::from("Monitor"));
    assert!(mac.leads_elsewhere(&choice, "MacBook Pro Speakers"));
    assert!(!mac.leads_elsewhere(&choice, "Monitor"));
}

#[test]
fn a_computer_with_nothing_but_a_headset_has_no_loudspeaker() {
    let speakers = [USB_HEADSET, ("Cable Input", Kind::Other, None)];
    let desktop = lineup((&[USB_HEADSET], "C320"), (&speakers, "C320"));
    let choice = AudioChoice::default();
    assert_eq!(taken(&desktop, &choice), (None, None));
    assert!(!desktop.leads_elsewhere(&choice, "C320"));
}

#[test]
fn without_another_microphone_there_is_still_a_loudspeaker() {
    let speakers = [USB_HEADSET, ("Speakers", Kind::BuiltIn, None)];
    let desktop = lineup((&[USB_HEADSET], "C320"), (&speakers, "C320"));
    assert_eq!(
        taken(&desktop, &AudioChoice::default()),
        (None, Some("Speakers"))
    );
}

#[test]
fn a_device_nobody_knows_is_taken_only_when_there_is_no_doubt() {
    let laptop = ("Speakers (Smart Sound)", Kind::Unknown, None);
    let cable = ("CABLE Input", Kind::Unknown, None);
    let choice = AudioChoice::default();
    let one = lineup((&[USB_HEADSET], "C320"), (&[USB_HEADSET, laptop], "C320"));
    assert_eq!(taken(&one, &choice).1, Some(laptop.0));
    let two = lineup(
        (&[USB_HEADSET], "C320"),
        (&[cable, USB_HEADSET, laptop], "C320"),
    );
    assert_eq!(taken(&two, &choice).1, None);
}

#[test]
fn on_linux_the_card_of_the_computer_is_taken_and_not_a_way_of_the_sound_server() {
    let speakers = [
        ("pipewire", Kind::Other, None),
        ("default", Kind::Other, None),
        ("sysdefault:CARD=NVidia", Kind::Display, None),
        ("sysdefault:CARD=PCH", Kind::BuiltIn, None),
        ("hw:CARD=PCH,DEV=0", Kind::Other, None),
        USB_HEADSET,
    ];
    let linux = lineup((&speakers, "default"), (&speakers, "default"));
    let choice = AudioChoice::default();
    let card = Some("sysdefault:CARD=PCH");
    assert_eq!(taken(&linux, &choice), (card, card));
    assert!(linux.leads_elsewhere(&choice, "C320"));
    assert!(!linux.leads_elsewhere(&choice, "default"));
}
