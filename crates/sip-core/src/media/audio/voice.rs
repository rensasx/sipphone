//! Sounds for the tests of `src/media/audio/`. Samples are `f32` on the 16-bit scale.

pub const RATE: usize = 48_000;
/// The first resonance of the mouth in [`voice`]: hertz and width.
const FIRST_RESONANCE: (f32, f32) = (700.0, 130.0);

/// A vowel in syllables, as the detector of speech knows it: pulses of the vocal cords at a pitch
/// that moves, through three resonances of the mouth. The loudest sample is `peak`.
pub fn voice(seconds: usize, peak: f32) -> Vec<f32> {
    let mut phase = 0.0f32;
    let mut sound: Vec<f32> = (0..seconds * RATE)
        .map(|i| {
            let time = i as f32 / RATE as f32;
            phase += (120.0 + 25.0 * (time * 4.0).sin()) / RATE as f32;
            let pulse = if phase >= 1.0 { 1.0 } else { 0.0 };
            phase = phase.fract();
            let syllable = (time * 3.0 * std::f32::consts::TAU).sin().max(0.0);
            pulse * syllable
        })
        .collect();
    for (hertz, width) in [FIRST_RESONANCE, (1_220.0, 70.0), (2_600.0, 160.0)] {
        resonate(&mut sound, hertz, width);
    }
    let loudest = loudest(&sound);
    for sample in &mut sound {
        *sample *= peak / loudest;
    }
    sound
}

fn resonate(sound: &mut [f32], hertz: f32, width: f32) {
    let radius = (-std::f32::consts::PI * width / RATE as f32).exp();
    let turn = 2.0 * radius * (std::f32::consts::TAU * hertz / RATE as f32).cos();
    let (mut last, mut before) = (0.0, 0.0);
    for sample in sound {
        let out = *sample + turn * last - radius * radius * before;
        (before, last) = (last, out);
        *sample = out;
    }
}

pub fn loudest(sound: &[f32]) -> f32 {
    sound.iter().fold(0.0f32, |max, s| max.max(s.abs()))
}

/// The hum of the mains: 50 Hz in Europe, 60 Hz in America.
pub fn add_hum(sound: &mut [f32], hertz: f32, peak: f32) {
    for (i, sample) in sound.iter_mut().enumerate() {
        *sample += peak * (i as f32 / RATE as f32 * hertz * std::f32::consts::TAU).sin();
    }
}

/// The power of a sound where [`voice`] is strongest, so that hum hardly counts.
pub fn power_of_voice(sound: &[f32]) -> f32 {
    let mut steep: Vec<f32> = sound.windows(2).map(|pair| pair[1] - pair[0]).collect();
    resonate(&mut steep, FIRST_RESONANCE.0, FIRST_RESONANCE.1);
    steep.iter().map(|s| s * s).sum::<f32>() / steep.len() as f32
}
