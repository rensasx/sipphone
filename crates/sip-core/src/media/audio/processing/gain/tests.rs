use super::super::super::voice::{RATE, add_hum, loudest, power_of_voice, voice};
use super::*;

const FRAME: usize = 960;
/// What the gain needs to find the level of a voice.
const SETTLED: usize = 10 * RATE;

fn levelled(sound: &[f32], on: bool) -> Vec<f32> {
    let mut gain = AutomaticGain::new();
    let mut out = sound.to_vec();
    for frame in out.chunks_mut(FRAME) {
        gain.apply(frame, on);
    }
    out
}

/// How many times louder the voice is in `out` than in `sound` once the gain has settled.
fn times_louder(sound: &[f32], out: &[f32]) -> f32 {
    (power_of_voice(&out[SETTLED..]) / power_of_voice(&sound[SETTLED..])).sqrt()
}

#[test]
fn quiet_voices_are_raised_to_one_level_and_a_loud_one_stays() {
    let level = |peak: f32| {
        let sound = voice(14, peak);
        let out = levelled(&sound, true);
        (times_louder(&sound, &out), loudest(&out[SETTLED..]))
    };
    let (quietest, quiet, loud) = (level(600.0), level(3_000.0), level(26_000.0));
    assert!(quietest.0 > 5.0 && quiet.0 > 1.5, "{quietest:?} {quiet:?}");
    let apart = quietest.1 / quiet.1;
    assert!((0.7..1.4).contains(&apart), "{quietest:?} {quiet:?}");
    assert!((0.9..1.1).contains(&loud.0), "{loud:?}");
}

#[test]
fn a_call_does_not_start_louder_than_the_voice_is() {
    let sound = voice(1, 26_000.0);
    let out = levelled(&sound, true);
    let louder = (power_of_voice(&out) / power_of_voice(&sound)).sqrt();
    assert!((0.9..1.1).contains(&louder), "{louder}");
}

#[test]
fn the_noise_of_a_room_is_not_raised_to_the_level_of_a_voice() {
    let mut seed = 1u32;
    let noise: Vec<f32> = (0..14 * RATE)
        .map(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((seed >> 16) as f32 / 65_536.0 - 0.5) * 200.0
        })
        .collect();
    let out = levelled(&noise, true);
    // -50 dBFS is the most it lets noise become.
    let power = out[SETTLED..].iter().map(|s| s * s).sum::<f32>() / (out.len() - SETTLED) as f32;
    assert!(power.sqrt() < 32_768.0 * 0.004, "{}", power.sqrt());
}

#[test]
fn switched_off_it_leaves_the_sound_alone() {
    let sound = voice(1, 600.0);
    assert_eq!(levelled(&sound, false), sound);
}

/// The voice alone becomes about eleven times louder, and nothing below may change that much.
const LEAST: f32 = 9.5;

#[test]
fn hum_does_not_keep_a_quiet_voice_quiet() {
    let clean = voice(14, 1_000.0);
    for hertz in [50.0, 60.0] {
        // Up to a hum as loud as the voice.
        for peak in [100.0, 300.0, 1_000.0] {
            let mut sound = clean.clone();
            add_hum(&mut sound, hertz, peak);
            let louder = times_louder(&clean, &levelled(&sound, true));
            assert!(louder > LEAST, "{peak} at {hertz} Hz: {louder}");
        }
    }
}

#[test]
fn an_offset_of_the_sound_card_does_not_keep_a_quiet_voice_quiet() {
    let clean = voice(14, 1_000.0);
    let sound: Vec<f32> = clean.iter().map(|sample| sample + 1_000.0).collect();
    let louder = times_louder(&clean, &levelled(&sound, true));
    assert!(louder > LEAST, "{louder}");
}

#[test]
fn the_highest_tones_of_a_voice_stay() {
    let mut sound = vec![0.0; RATE];
    add_hum(&mut sound, 18_000.0, 5_000.0);
    let out = levelled(&sound, true);
    let power = |s: &[f32]| s[RATE / 2..].iter().map(|s| s * s).sum::<f32>();
    assert!(power(&out) > power(&sound) / 2.0, "at most 3 dB less");
}
