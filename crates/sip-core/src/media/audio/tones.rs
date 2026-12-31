//! Tones we generate ourselves: DTMF for lines that send digits inband (ITU-T Q.23 frequency
//! pairs) and the ringback a caller hears while the far end rings.

use std::f32::consts::TAU;

const ROWS: [f32; 4] = [697.0, 770.0, 852.0, 941.0];
const COLUMNS: [f32; 4] = [1209.0, 1336.0, 1477.0, 1633.0];
const KEYS: [[char; 4]; 4] = [
    ['1', '2', '3', 'A'],
    ['4', '5', '6', 'B'],
    ['7', '8', '9', 'C'],
    ['*', '0', '#', 'D'],
];
/// Peak level of each of the two sines (the sum stays far from clipping).
const AMPLITUDE: f32 = 8000.0;

/// The row and column frequency of a keypad character.
pub fn frequencies(digit: char) -> Option<(f32, f32)> {
    let digit = digit.to_ascii_uppercase();
    KEYS.iter().enumerate().find_map(|(row, keys)| {
        keys.iter()
            .position(|k| *k == digit)
            .map(|col| (ROWS[row], COLUMNS[col]))
    })
}

/// Ringback tone (ETSI EN 300 659 / ITU-T E.180 for most of Europe): 425 Hz, 1 s on, 4 s off.
const RINGBACK_HZ: f32 = 425.0;
const RINGBACK_ON_SECS: usize = 1;
const RINGBACK_CYCLE_SECS: usize = 5;
const RINGBACK_AMPLITUDE: f32 = 6000.0;

/// Overwrites `samples` with the ringback signal; `start` is the index of the first sample since
/// the signal began, so consecutive frames join without a click.
pub fn fill_ringback(samples: &mut [i16], start: usize, rate: u32) {
    let rate_hz = rate as usize;
    for (i, out) in samples.iter_mut().enumerate() {
        // The position within the cycle keeps `t` small, so the phase stays exact however long it rings.
        let n = (start + i) % (RINGBACK_CYCLE_SECS * rate_hz);
        *out = if n < RINGBACK_ON_SECS * rate_hz {
            let t = n as f32 / rate as f32;
            ((TAU * RINGBACK_HZ * t).sin() * RINGBACK_AMPLITUDE) as i16
        } else {
            0
        };
    }
}

/// Overwrites `samples` with the tone; `start` is the index of the first sample within the tone,
/// so consecutive frames join without a click.
pub fn fill(samples: &mut [i16], start: usize, rate: u32, (low, high): (f32, f32)) {
    for (i, out) in samples.iter_mut().enumerate() {
        let t = (start + i) as f32 / rate as f32;
        let v = (TAU * low * t).sin() + (TAU * high * t).sin();
        *out = (v * AMPLITUDE).clamp(-32768.0, 32767.0) as i16;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_map_to_the_standard_pairs() {
        assert_eq!(frequencies('1'), Some((697.0, 1209.0)));
        assert_eq!(frequencies('0'), Some((941.0, 1336.0)));
        assert_eq!(frequencies('#'), Some((941.0, 1477.0)));
        assert_eq!(frequencies('d'), Some((941.0, 1633.0)));
        assert_eq!(frequencies('x'), None);
    }

    #[test]
    fn a_tone_has_energy_and_continues_across_frames() {
        let mut whole = vec![0i16; 320];
        fill(&mut whole, 0, 8000, (697.0, 1209.0));
        let (mut a, mut b) = (vec![0i16; 160], vec![0i16; 160]);
        fill(&mut a, 0, 8000, (697.0, 1209.0));
        fill(&mut b, 160, 8000, (697.0, 1209.0));
        assert_eq!([a, b].concat(), whole);
        assert!(whole.iter().any(|s| s.abs() > 5000));
    }

    #[test]
    fn ringback_sounds_for_one_second_then_is_silent_for_four() {
        let rate = 8000u32;
        let mut cycle = vec![0i16; 5 * rate as usize];
        fill_ringback(&mut cycle, 0, rate);
        let (on, off) = cycle.split_at(rate as usize);
        assert!(on.iter().any(|s| s.abs() > 5000));
        assert!(off.iter().all(|s| *s == 0));
        let mut next = vec![0i16; 160];
        fill_ringback(&mut next, 5 * rate as usize, rate);
        assert_eq!(
            next[..],
            cycle[..160],
            "the cadence repeats every five seconds"
        );
    }

    #[test]
    fn ringback_frames_join_without_a_click() {
        let mut whole = vec![0i16; 320];
        fill_ringback(&mut whole, 0, 8000);
        let (mut a, mut b) = (vec![0i16; 160], vec![0i16; 160]);
        fill_ringback(&mut a, 0, 8000);
        fill_ringback(&mut b, 160, 8000);
        assert_eq!([a, b].concat(), whole);
    }
}
