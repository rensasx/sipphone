use super::*;

/// As a Plantronics C320 (USB 047f:c024) describes itself.
const PLANTRONICS_C320: &str = "\
    050c0901a10185011500250109e909ea750195028106950681018502050c090095108102850409007508952491028505\
    09009520810285060900952491028507090095208102c0050b0905a101850815002501092f7501950181060920092175\
    019502812295058101050885090909950191229507910185170917950191229507910185180918950191229507910185\
    1e091e9501912295079101852009209501912295079101852a092a9501912295079101c006a0ff0901a1018503093075\
    089520910285030930750895208102851409b109b209b509b709b315002501750195058106950381018515098c150027\
    ffff00007510950181228519098d098f099e09dc1500250175019504912209d209d91500250175019502910695029101\
    851a09b51500250175019501912295079101851b09cf09b509de75019503b12209d89501b1239504b101090909170918\
    091e0920092a75019506b1229502b101851f099c75019501810695078101c0";

/// A headset that keeps all of its buttons in one report and all of its lights in another, with
/// the lights named as a range.
const ONE_REPORT: &[u8] = &[
    0x05, 0x0B, 0x09, 0x05, 0xA1, 0x01, 0x85, 0x02, 0x15, 0x00, 0x25, 0x01, // telephony
    0x75, 0x01, 0x95, 0x09, 0x81, 0x01, // nine bits of padding
    0x09, 0x20, 0x09, 0x2F, 0x95, 0x02, 0x81, 0x02, // hook, mute
    0x05, 0x08, 0x19, 0x08, 0x29, 0x18, 0x95, 0x11, 0x91, 0x02, // lights 0x08 to 0x18
    0xC0,
];

fn bytes(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).expect("hex"))
        .collect()
}

pub(in crate::backend::headset) fn plantronics_c320() -> Layout {
    Layout::parse(PLANTRONICS, &bytes(PLANTRONICS_C320))
}

/// One of [`PRESSES`]; the first is the mute button.
fn button(layout: &Layout, at: usize) -> Option<Button> {
    layout.presses[at]
}

const ALL: HeadsetLights = HeadsetLights {
    ring: true,
    off_hook: true,
    mute: true,
};

#[test]
fn the_buttons_of_a_plantronics_c320_are_found() {
    let layout = plantronics_c320();
    let hook = layout.hook.expect("a hook switch");
    let mute = button(&layout, 0).expect("a mute button");
    assert_eq!(hook.press, Press::Latched);
    assert_eq!(mute.press, Press::Pulse);
    assert_eq!(layout.state(layout.hook, &[0x08, 0x02]), Some(true));
    assert_eq!(layout.state(button(&layout, 0), &[0x08, 0x02]), Some(false));
    assert_eq!(layout.state(button(&layout, 0), &[0x08, 0x01]), Some(true));
    // Its volume buttons and its own reports.
    assert_eq!(layout.state(layout.hook, &[0x01, 0x02]), None);
    assert_eq!(layout.state(layout.hook, &[0x1F, 0x01]), None);
}

#[test]
fn each_light_of_a_plantronics_c320_has_its_report() {
    let layout = plantronics_c320();
    assert_eq!(layout.reports(ALL), [[0x18, 1], [0x17, 1], [0x09, 1]]);
    let none = HeadsetLights::default();
    assert_eq!(layout.reports(none), [[0x18, 0], [0x17, 0], [0x09, 0]]);
}

#[test]
fn controls_that_share_a_report_are_found_by_their_bits() {
    let layout = Layout::parse(0, ONE_REPORT);
    assert_eq!(layout.hook.map(|hook| hook.press), Some(Press::Held));
    assert_eq!(layout.state(layout.hook, &[2, 0, 0b010]), Some(true));
    assert_eq!(
        layout.state(button(&layout, 0), &[2, 0, 0b010]),
        Some(false)
    );
    assert_eq!(layout.state(button(&layout, 0), &[2, 0, 0b100]), Some(true));
    // Mute is the second light, off-hook the sixteenth and ring the seventeenth.
    assert_eq!(layout.reports(ALL), [[2, 0b10, 0x80, 0b1]]);
}

#[test]
fn a_report_that_is_too_short_says_nothing() {
    let layout = plantronics_c320();
    assert_eq!(layout.state(layout.hook, &[0x08]), None);
    assert_eq!(layout.state(layout.hook, &[]), None);
}

#[test]
fn a_broken_descriptor_does_no_harm() {
    let whole = bytes(PLANTRONICS_C320);
    for end in 0..whole.len() {
        Layout::parse(PLANTRONICS, &whole[..end]).reports(ALL);
    }
    for at in 0..whole.len() {
        for value in [0x00, 0x7F, 0xFE, 0xFF] {
            let mut broken = whole.clone();
            broken[at] = value;
            Layout::parse(PLANTRONICS, &broken).reports(ALL);
        }
    }
    let endless = [
        0x05, 0x08, 0x85, 0x01, 0x77, 0xFF, 0xFF, 0xFF, 0xFF, 0x97, 0xFF, 0xFF, 0xFF, 0xFF, 0x91,
        0x02, 0x09, 0x18, 0x91, 0x02,
    ];
    assert!(Layout::parse(PLANTRONICS, &endless).reports(ALL).is_empty());
}

#[test]
fn the_volume_buttons_of_plantronics_are_not_looked_for_in_other_headsets() {
    let other = Layout::parse(0, &bytes(PLANTRONICS_C320));
    assert!(button(&other, 1).is_some() && button(&other, 2).is_some());
    assert_eq!((button(&other, 3), button(&other, 4)), (None, None));
}

#[test]
fn only_what_is_no_known_button_is_unknown() {
    let layout = plantronics_c320();
    for known in [[0x08, 0b11], [0x01, 0b10], [0x14, 0b01], [0x1F, 0]] {
        assert!(!layout.has_unknown(&known), "{known:02x?}");
    }
    assert!(layout.has_unknown(&[0x1F, 0x01]));
    assert!(layout.has_unknown(&[0x08, 0b110]));
}
