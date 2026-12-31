//! Reads the HID report descriptor of a headset: in which report, and at which bit, its buttons
//! and lights are. The descriptor comes from the device, so nothing in it is trusted.

use std::collections::HashMap;

use super::{HeadsetButton, HeadsetLights};

pub const TELEPHONY_PAGE: u16 = 0x0B;

const HOOK_SWITCH: u32 = 0x000B_0020;

/// The buttons that mean the same whenever they are pressed.
pub const PRESSES: [Meaning; 5] = [
    Meaning::of(0x000B_002F, HeadsetButton::Mute),
    Meaning::of(0x000C_00E9, HeadsetButton::Louder),
    Meaning::of(0x000C_00EA, HeadsetButton::Quieter),
    // A Plantronics C320 in a call sends these instead of the usual two.
    Meaning::of_plantronics(0xFFA0_00B1, HeadsetButton::Louder),
    Meaning::of_plantronics(0xFFA0_00B2, HeadsetButton::Quieter),
];
const PLANTRONICS: u16 = 0x047F;

const MUTE_LIGHT: u32 = 0x0008_0009;
const OFF_HOOK_LIGHT: u32 = 0x0008_0017;
const RING_LIGHT: u32 = 0x0008_0018;

/// The longest report that is believed; real ones have a few bytes.
const MAX_REPORT_BITS: u32 = 8 * 1024;
/// The first byte of an item that is longer than the usual ones; nobody defined any.
const LONG_ITEM: u8 = 0xFE;

/// The bits a main item describes: one value each, not an index into a list, and not padding.
const IS_CONSTANT: u32 = 1 << 0;
const IS_VARIABLE: u32 = 1 << 1;
const IS_RELATIVE: u32 = 1 << 2;
const NO_PREFERRED_STATE: u32 = 1 << 5;

pub struct Meaning {
    usage: u32,
    pub button: HeadsetButton,
    /// The only vendor whose headsets mean this by it.
    vendor: Option<u16>,
}

impl Meaning {
    const fn of(usage: u32, button: HeadsetButton) -> Self {
        Self {
            usage,
            button,
            vendor: None,
        }
    }

    const fn of_plantronics(usage: u32, button: HeadsetButton) -> Self {
        Self {
            usage,
            button,
            vendor: Some(PLANTRONICS),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Bit {
    report: u8,
    at: u32,
}

/// How a button says that it was pressed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Press {
    /// Every 1 is a press.
    Pulse,
    /// 1 while it is held down.
    Held,
    /// It stays as it is until the next press.
    Latched,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Button {
    bit: Bit,
    pub press: Press,
}

/// Where the buttons and lights of a headset are.
#[derive(Debug, Default)]
pub struct Layout {
    pub hook: Option<Button>,
    /// Where each of [`PRESSES`] is.
    pub presses: [Option<Button>; PRESSES.len()],
    ring_light: Option<Bit>,
    off_hook_light: Option<Bit>,
    mute_light: Option<Bit>,
    /// Reports start with their number.
    numbered: bool,
    /// The length of the reports the headset takes, in bits.
    output_bits: HashMap<u8, u32>,
}

impl Layout {
    pub fn parse(vendor: u16, descriptor: &[u8]) -> Self {
        let mut parser = Parser {
            vendor,
            ..Parser::default()
        };
        let mut rest = descriptor;
        while let Some((item, after)) = Item::first(rest) {
            parser.take(&item);
            rest = after;
        }
        parser.layout
    }

    pub fn has_buttons(&self) -> bool {
        self.hook.is_some() || self.presses.iter().any(Option::is_some)
    }

    /// The state of a button; `None` when this report is about something else.
    pub fn state(&self, button: Option<Button>, report: &[u8]) -> Option<bool> {
        let bit = button?.bit;
        let data = if self.numbered {
            let (number, data) = report.split_first()?;
            (*number == bit.report).then_some(data)?
        } else {
            report
        };
        let byte = data.get(usize::try_from(bit.at / 8).ok()?)?;
        Some(byte >> (bit.at % 8) & 1 == 1)
    }

    /// Whether something is on in this report that is none of the buttons.
    pub fn has_unknown(&self, report: &[u8]) -> bool {
        let (number, data) = match report.split_first() {
            Some((number, data)) if self.numbered => (*number, data),
            _ => (0, report),
        };
        let buttons = self.presses.iter().chain([&self.hook]).flatten();
        let mut data = data.to_vec();
        for bit in buttons.map(|button| button.bit) {
            if bit.report == number
                && let Some(byte) = data.get_mut(bit.at as usize / 8)
            {
                *byte &= !(1 << (bit.at % 8));
            }
        }
        data.iter().any(|byte| *byte != 0)
    }

    /// The reports that make the headset show this, each with its number in front.
    pub fn reports(&self, lights: HeadsetLights) -> Vec<Vec<u8>> {
        let mut reports: Vec<Vec<u8>> = Vec::new();
        for (light, on) in [
            (self.ring_light, lights.ring),
            (self.off_hook_light, lights.off_hook),
            (self.mute_light, lights.mute),
        ] {
            let Some(bit) = light else { continue };
            let known = reports.iter().position(|report| report[0] == bit.report);
            let at = known.unwrap_or_else(|| {
                let bits = self.output_bits.get(&bit.report).copied().unwrap_or(0);
                let mut report = vec![0; 1 + bits.div_ceil(8) as usize];
                report[0] = bit.report;
                reports.push(report);
                reports.len() - 1
            });
            if on && let Some(byte) = reports[at].get_mut(1 + bit.at as usize / 8) {
                *byte |= 1 << (bit.at % 8);
            }
        }
        reports
    }
}

/// One piece of the descriptor.
struct Item {
    /// Its tag and type, without the size.
    kind: u8,
    value: u32,
    /// The value takes four bytes; such a usage names its page itself.
    is_long: bool,
}

impl Item {
    /// The first item and what follows it; `None` at the end, also one that was cut off.
    fn first(bytes: &[u8]) -> Option<(Self, &[u8])> {
        let (&prefix, rest) = bytes.split_first()?;
        if prefix == LONG_ITEM {
            let (&size, rest) = rest.split_first()?;
            let (_, after) = rest.split_at_checked(1 + usize::from(size))?;
            let nothing = Self {
                kind: prefix,
                value: 0,
                is_long: false,
            };
            return Some((nothing, after));
        }
        let size = [0, 1, 2, 4][usize::from(prefix & 0b11)];
        let (data, after) = rest.split_at_checked(size)?;
        let value = data
            .iter()
            .rev()
            .fold(0, |value, byte| value << 8 | u32::from(*byte));
        let item = Self {
            kind: prefix & !0b11,
            value,
            is_long: size == 4,
        };
        Some((item, after))
    }
}

/// What holds until it is changed.
#[derive(Debug, Clone, Copy, Default)]
struct Globals {
    page: u32,
    report: u8,
    size: u32,
    count: u32,
}

#[derive(Default)]
struct Parser {
    vendor: u16,
    globals: Globals,
    saved: Vec<Globals>,
    /// The usages named for the next main item: the first and the last of each range.
    usages: Vec<(Item, Item)>,
    range_start: Option<Item>,
    input_bits: HashMap<u8, u32>,
    layout: Layout,
}

impl Parser {
    fn take(&mut self, item: &Item) {
        let Item { value, is_long, .. } = *item;
        let usage = || Item {
            kind: 0,
            value,
            is_long,
        };
        match item.kind {
            0x04 => self.globals.page = value,
            0x74 => self.globals.size = value,
            0x84 => {
                self.globals.report = value.to_le_bytes()[0];
                self.layout.numbered = true;
            }
            0x94 => self.globals.count = value,
            0xA4 => self.saved.push(self.globals),
            0xB4 => self.globals = self.saved.pop().unwrap_or(self.globals),
            0x08 => self.usages.push((usage(), usage())),
            0x18 => self.range_start = Some(usage()),
            0x28 => {
                if let Some(start) = self.range_start.take() {
                    self.usages.push((start, usage()));
                }
            }
            0x80 => self.input(value),
            0x90 => self.output(value),
            // Collections and features end what was named for them.
            0xA0 | 0xB0 | 0xC0 => self.forget_usages(),
            _ => {}
        }
    }

    fn input(&mut self, flags: u32) {
        let start = grow(&mut self.input_bits, self.globals);
        let press = if flags & IS_RELATIVE != 0 {
            Press::Pulse
        } else if flags & NO_PREFERRED_STATE != 0 {
            Press::Latched
        } else {
            Press::Held
        };
        let button = |bit| Button { bit, press };
        let hook = self.bit(HOOK_SWITCH, start, flags).map(button);
        self.layout.hook = self.layout.hook.or(hook);
        for (at, meaning) in PRESSES.iter().enumerate() {
            if meaning.vendor.is_none_or(|vendor| vendor == self.vendor) {
                let found = self.bit(meaning.usage, start, flags).map(button);
                self.layout.presses[at] = self.layout.presses[at].or(found);
            }
        }
        self.forget_usages();
    }

    fn output(&mut self, flags: u32) {
        let start = grow(&mut self.layout.output_bits, self.globals);
        let ring = self.bit(RING_LIGHT, start, flags);
        let off_hook = self.bit(OFF_HOOK_LIGHT, start, flags);
        let mute = self.bit(MUTE_LIGHT, start, flags);
        self.layout.ring_light = self.layout.ring_light.or(ring);
        self.layout.off_hook_light = self.layout.off_hook_light.or(off_hook);
        self.layout.mute_light = self.layout.mute_light.or(mute);
        self.forget_usages();
    }

    /// Where the main item that starts at `start` has this usage.
    fn bit(&self, wanted: u32, start: u32, flags: u32) -> Option<Bit> {
        if flags & IS_VARIABLE == 0 || flags & IS_CONSTANT != 0 {
            return None;
        }
        let mut before: u32 = 0;
        for (first, last) in &self.usages {
            let (first, last) = (self.full_usage(first), self.full_usage(last));
            if (first..=last).contains(&wanted) {
                let place = before.checked_add(wanted - first)?;
                let at = start.checked_add(place.checked_mul(self.globals.size)?)?;
                let report = self.globals.report;
                return (place < self.globals.count && at < MAX_REPORT_BITS)
                    .then_some(Bit { report, at });
            }
            before = before.checked_add(last.checked_sub(first)?.checked_add(1)?)?;
        }
        None
    }

    fn full_usage(&self, usage: &Item) -> u32 {
        if usage.is_long {
            usage.value
        } else {
            self.globals.page << 16 | usage.value
        }
    }

    fn forget_usages(&mut self) {
        self.usages.clear();
        self.range_start = None;
    }
}

/// Adds the bits of a main item to its report, and returns where they start.
fn grow(reports: &mut HashMap<u8, u32>, globals: Globals) -> u32 {
    let end = reports.entry(globals.report).or_default();
    let start = *end;
    *end = start
        .saturating_add(globals.size.saturating_mul(globals.count))
        .min(MAX_REPORT_BITS);
    start
}

#[cfg(test)]
pub(super) mod tests;
