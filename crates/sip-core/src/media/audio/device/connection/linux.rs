//! ALSA lists every sound card under many names and does not tell how it is connected; the kernel
//! does, in `/proc/asound`. Bluetooth headsets are not sound cards there: they belong to the sound
//! server, whose default device they can be.

use std::path::Path;

use cpal::traits::DeviceTrait;

use super::{Connection, Kind};

const CARDS: &str = "/proc/asound";
/// The name under which a card converts whatever sound it is given, and can be shared.
const USABLE_NAME: &str = "sysdefault:CARD=";
/// Cards that the kernel makes up.
const MADE_UP: [&str; 2] = ["Loopback", "Dummy"];

pub(in super::super) fn connection(device: &cpal::Device, input: bool) -> Connection {
    let card = device.id().ok().and_then(|id| {
        let card = id.id().strip_prefix(USABLE_NAME)?;
        Some(card.to_owned())
    });
    match card {
        Some(card) => of_card(Path::new(CARDS), &card, input),
        None => Connection {
            kind: Kind::Other,
            behind: None,
        },
    }
}

/// ALSA says of every card that it might both play and record, so the kernel is asked.
fn of_card(cards: &Path, card: &str, input: bool) -> Connection {
    let folder = cards.join(card);
    let (plays, records) = (streams(&folder, 'p'), streams(&folder, 'c'));
    let wanted = if input { &records } else { &plays };
    let usb = folder.join("usbid").exists();
    let is_display = |name: &String| name.contains("HDMI") || name.contains("DisplayPort");
    let kind = if wanted.is_empty() || MADE_UP.iter().any(|made_up| card.starts_with(made_up)) {
        Kind::Other
    } else if usb {
        Kind::External
    } else if card.to_lowercase().contains("hdmi") || wanted.iter().all(is_display) {
        Kind::Display
    } else {
        Kind::BuiltIn
    };
    let is_headset = usb && !plays.is_empty() && !records.is_empty();
    Connection {
        kind,
        behind: is_headset.then(|| card.to_owned()),
    }
}

/// The names of what the card plays (`p`) or records (`c`).
fn streams(folder: &Path, direction: char) -> Vec<String> {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with("pcm") && name.ends_with(direction)
        })
        .map(|entry| {
            let info = std::fs::read_to_string(entry.path().join("info")).unwrap_or_default();
            let name = info.lines().find_map(|line| line.strip_prefix("id: "));
            name.unwrap_or_default().to_owned()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kernel_tells_a_card_of_the_computer_from_a_monitor_and_a_headset() {
        let cards = std::env::temp_dir().join(format!("sipphone-cards-{}", std::process::id()));
        let add = |card: &str, pcm: &str, id: &str| {
            let folder = cards.join(card).join(pcm);
            std::fs::create_dir_all(&folder).expect("a folder");
            std::fs::write(folder.join("info"), format!("card: 0\nid: {id}\n")).expect("a file");
        };
        add("PCH", "pcm0p", "ALC257 Analog");
        add("PCH", "pcm3p", "HDMI 0");
        add("PCH", "pcm0c", "ALC257 Analog");
        add("NVidia", "pcm3p", "HDMI 0");
        add("C320", "pcm0p", "USB Audio");
        add("C320", "pcm0c", "USB Audio");
        std::fs::write(cards.join("C320/usbid"), "047f:c02f").expect("a file");
        add("Loopback", "pcm0p", "Loopback PCM");
        let of = |card, input| {
            let found = of_card(&cards, card, input);
            (found.kind, found.behind)
        };
        let headset = (Kind::External, Some(String::from("C320")));
        let all = [
            of("PCH", false),
            of("PCH", true),
            of("NVidia", false),
            of("NVidia", true),
            of("C320", false),
            of("Loopback", false),
        ];
        std::fs::remove_dir_all(&cards).expect("removed");
        let expected = [
            (Kind::BuiltIn, None),
            (Kind::BuiltIn, None),
            (Kind::Display, None),
            (Kind::Other, None),
            headset,
            (Kind::Other, None),
        ];
        assert_eq!(all, expected);
    }
}
