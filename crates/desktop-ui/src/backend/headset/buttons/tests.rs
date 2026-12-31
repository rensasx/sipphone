use super::super::descriptor::tests::plantronics_c320;
use super::*;

/// Reports of a Plantronics C320: the mute button is the first bit, the hook the second.
const DOWN: [u8; 2] = [0x08, 0b00];
const UP: [u8; 2] = [0x08, 0b10];
const MUTE_DOWN: [u8; 2] = [0x08, 0b01];
const MUTE_UP: [u8; 2] = [0x08, 0b11];

const INSTANT: Duration = Duration::from_millis(1);
const LATER: Duration = Duration::from_secs(5);

struct Phone {
    layout: Layout,
    buttons: Buttons,
    now: Instant,
}

impl Phone {
    /// It rings, and the headset was told that there is no call yet.
    fn ringing() -> Self {
        let mut phone = Self {
            layout: plantronics_c320(),
            buttons: Buttons::default(),
            now: Instant::now(),
        };
        phone.tell(false);
        phone
    }

    fn tell(&mut self, off_hook: bool) {
        self.now += LATER;
        self.buttons.told(off_hook, self.now);
    }

    fn report(&mut self, after: Duration, report: [u8; 2]) -> Option<HeadsetButton> {
        self.now += after;
        self.buttons.pressed(&self.layout, &report, self.now)
    }
}

#[test]
fn answered_with_the_mouse_then_mute_then_hung_up_on_the_headset() {
    let mut phone = Phone::ringing();
    phone.tell(true);
    // The C320 reports back what it was told.
    assert_eq!(phone.report(INSTANT, UP), None);
    assert_eq!(phone.report(LATER, MUTE_UP), Some(HeadsetButton::Mute));
    assert_eq!(phone.report(INSTANT, UP), None);
    assert_eq!(phone.report(LATER, DOWN), Some(HeadsetButton::HangUp));
}

#[test]
fn a_headset_that_takes_over_the_call_silently() {
    let mut phone = Phone::ringing();
    assert_eq!(phone.report(INSTANT, DOWN), None);
    phone.tell(true);
    // The first it says of the hook comes with the mute button.
    assert_eq!(phone.report(LATER, MUTE_UP), Some(HeadsetButton::Mute));
    assert_eq!(phone.report(LATER, UP), None);
    assert_eq!(phone.report(LATER, DOWN), Some(HeadsetButton::HangUp));

    let mut phone = Phone::ringing();
    phone.tell(true);
    assert_eq!(phone.report(LATER, DOWN), Some(HeadsetButton::HangUp));
}

#[test]
fn a_headset_that_never_takes_over_the_call() {
    let mut phone = Phone::ringing();
    assert_eq!(phone.report(INSTANT, DOWN), None);
    phone.tell(true);
    assert_eq!(phone.report(LATER, MUTE_DOWN), Some(HeadsetButton::Mute));
    assert_eq!(phone.report(INSTANT, DOWN), None);
    assert_eq!(phone.report(LATER, UP), Some(HeadsetButton::HangUp));
}

#[test]
fn answered_on_the_headset_hung_up_with_the_mouse_then_answered_again() {
    for reports_back in [true, false] {
        let mut phone = Phone::ringing();
        assert_eq!(phone.report(LATER, UP), Some(HeadsetButton::Answer));
        phone.tell(true);
        phone.tell(false);
        let press = if reports_back {
            assert_eq!(phone.report(INSTANT, DOWN), None);
            UP
        } else {
            DOWN
        };
        assert_eq!(phone.report(LATER, press), Some(HeadsetButton::Answer));
    }
}

#[test]
fn hung_up_right_after_an_answer() {
    let mut phone = Phone::ringing();
    phone.tell(true);
    assert_eq!(phone.report(INSTANT, UP), None);
    assert_eq!(phone.report(INSTANT, DOWN), Some(HeadsetButton::HangUp));
}

/// Report 0x14 is what a C320 was heard to send in a call; 0x01 is the usual way.
#[test]
fn the_volume_buttons_of_a_plantronics_c320() {
    for report in [0x14, 0x01] {
        let mut phone = Phone::ringing();
        phone.tell(true);
        let louder = phone.report(LATER, [report, 0b01]);
        assert_eq!(louder, Some(HeadsetButton::Louder));
        assert_eq!(phone.report(INSTANT, [report, 0]), None);
        let quieter = phone.report(LATER, [report, 0b10]);
        assert_eq!(quieter, Some(HeadsetButton::Quieter));
        assert_eq!(phone.report(INSTANT, [report, 0]), None);
        // The hook is still as it was told.
        assert_eq!(phone.report(LATER, UP), None);
    }
}

#[test]
fn other_reports_are_no_buttons() {
    let mut phone = Phone::ringing();
    phone.tell(true);
    assert_eq!(phone.report(LATER, [0x1F, 0x01]), None);
}
