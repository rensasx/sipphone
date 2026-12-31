//! Finds a headset among the sound devices: a microphone and a speaker of one device that is connected
//! by USB or Bluetooth. A monitor has no microphone, the microphone of a phone or a camera no
//! speaker, and the devices other programs make up are not connected by anything.

use super::Arrivals;
use super::connection::Part;
use crate::AudioChoice;

/// The microphone and the speaker of a headset. [`Arrivals`] tells which of several.
pub(super) fn headset<D>(
    microphones: Vec<Part<D>>,
    mut speakers: Vec<Part<D>>,
    choice: &AudioChoice,
    arrivals: &Arrivals,
) -> Option<(D, D)> {
    let mut found = Vec::new();
    for microphone in microphones {
        let Some(behind) = microphone.connection.behind.clone() else {
            continue;
        };
        let same = |speaker: &Part<D>| speaker.connection.behind.as_ref() == Some(&behind);
        if let Some(at) = speakers.iter().position(same) {
            found.push((behind, microphone, speakers.swap_remove(at)));
        }
    }
    let chosen = found.iter().find(|(_, microphone, speaker)| {
        speaker.name == choice.speaker || microphone.name == choice.microphone
    });
    let chosen = chosen.map(|(behind, _, _)| behind.as_str());
    let connected: Vec<String> = found.iter().map(|(behind, _, _)| behind.clone()).collect();
    let first = arrivals.first(&connected, chosen, choice.switch_to_new_headset)?;
    let at = connected.iter().position(|behind| *behind == first)?;
    let (_, microphone, speaker) = found.swap_remove(at);
    Some((microphone.device, speaker.device))
}

#[cfg(test)]
mod tests {
    use super::super::connection::{Connection, Kind};
    use super::*;

    /// Microphones or speakers: each its name and the device it belongs to.
    fn parts(of: &[(&'static str, &str)]) -> Vec<Part<&'static str>> {
        let part = |(name, behind): &(&'static str, &str)| Part {
            device: *name,
            id: (*name).to_owned(),
            name: (*name).to_owned(),
            connection: Connection {
                kind: Kind::External,
                behind: Some((*behind).to_owned()),
            },
        };
        of.iter().map(part).collect()
    }

    fn chosen(speaker: &str) -> AudioChoice {
        AudioChoice {
            speaker: speaker.to_owned(),
            switch_to_new_headset: true,
            ..AudioChoice::default()
        }
    }

    #[test]
    fn a_headset_is_a_microphone_and_a_speaker_of_one_device() {
        let microphones = parts(&[("Camera", "camera"), ("Headset Mic", "C320")]);
        let speakers = parts(&[("USB Speaker", "speaker"), ("Headset Ear", "C320")]);
        let found = headset(
            microphones,
            speakers,
            &chosen("USB Speaker"),
            &Arrivals::default(),
        );
        assert_eq!(found, Some(("Headset Mic", "Headset Ear")));
    }

    #[test]
    fn a_microphone_and_a_speaker_of_different_devices_are_no_headset() {
        let found = headset(
            parts(&[("Camera", "camera")]),
            parts(&[("Speaker", "speaker")]),
            &chosen(""),
            &Arrivals::default(),
        );
        assert_eq!(found, None);
    }

    #[test]
    fn of_two_headsets_the_last_connected_or_chosen_one_is_used() {
        let arrivals = Arrivals::default();
        let used = |connected: &[(&'static str, &str)], choice: &str| {
            headset(
                parts(connected),
                parts(connected),
                &chosen(choice),
                &arrivals,
            )
        };
        let (one, two) = (("One", "1"), ("Two", "2"));
        assert_eq!(used(&[two], "Speakers"), Some(("Two", "Two")));
        assert_eq!(used(&[one, two], "Speakers"), Some(("One", "One")));
        assert_eq!(used(&[one, two], "Two"), Some(("Two", "Two")));
        assert_eq!(used(&[one], "Two"), Some(("One", "One")));
    }
}
