//! What the settings switch, and the order.

use super::super::frame::{HUB_FRAME, HUB_RATE};
use super::super::voice::{add_hum, loudest, voice};
use super::*;

/// Nothing is done to the sound.
fn everything_off() -> AudioTuning {
    AudioTuning {
        echo_cancellation: false,
        noise_suppression: false,
        automatic_gain: false,
        microphone_percent: 100,
        speaker_percent: 100,
    }
}

/// How loud a voice is sent once the gain has settled. It is loud enough for the gain to reach its aim:
/// a quieter one gets the most it can give, whatever the volume.
fn sent_at(microphone_percent: u16) -> f32 {
    let (_keep, tuning) = watch::channel(AudioTuning {
        automatic_gain: true,
        microphone_percent,
        ..everything_off()
    });
    let mut processing = Processing::new(tuning);
    let mut sound = voice(12, 3_000.0);
    for frame in sound.chunks_mut(HUB_FRAME) {
        processing.microphone(frame);
    }
    loudest(&sound[10 * HUB_RATE as usize..])
}

#[test]
fn the_volume_of_the_user_has_the_last_word_after_the_gain() {
    let (full, half) = (sent_at(100), sent_at(50));
    assert!(full > 4_500.0, "the gain raises the voice: {full}");
    let share = half / full;
    assert!((0.45..0.55).contains(&share), "{half} of {full}");
}

#[test]
fn a_changed_setting_holds_from_the_next_frame_on_and_only_on_its_side() {
    let (settings, tuning) = watch::channel(everything_off());
    let mut processing = Processing::new(tuning);
    let passed = |processing: &mut Processing| {
        let (mut microphone, mut speaker) = ([1_000.0; HUB_FRAME], [1_000.0; HUB_FRAME]);
        processing.microphone(&mut microphone);
        processing.speaker(&mut speaker);
        (microphone[HUB_FRAME - 1], speaker[HUB_FRAME - 1])
    };
    assert_eq!(passed(&mut processing), (1_000.0, 1_000.0));
    settings.send_modify(|tuning| tuning.microphone_percent = 0);
    assert_eq!(passed(&mut processing), (0.0, 1_000.0));
    settings.send_modify(|tuning| tuning.speaker_percent = 50);
    assert_eq!(passed(&mut processing), (0.0, 500.0));
}

#[test]
fn the_order_is_echo_noise_gain_volume() {
    let tuning = AudioTuning {
        echo_cancellation: true,
        noise_suppression: true,
        automatic_gain: true,
        microphone_percent: 70,
        speaker_percent: 100,
    };
    let (_keep, settings) = watch::channel(tuning);
    let mut processing = Processing::new(settings);
    let (mut echo, mut noise) = (EchoCanceller::new(), NoiseSuppressor::new());
    let (mut gain, mut volume) = (AutomaticGain::new(), Volume::new());
    let mut sound = voice(3, 3_000.0);
    add_hum(&mut sound, 50.0, 300.0);
    let far = voice(3, 8_000.0);
    for (heard, played) in sound.chunks(HUB_FRAME).zip(far.chunks(HUB_FRAME)) {
        let (mut sent, mut by_hand) = (heard.to_vec(), heard.to_vec());
        processing.microphone(&mut sent);
        echo.apply(&mut by_hand, true);
        noise.apply(&mut by_hand, true);
        gain.apply(&mut by_hand, true);
        volume.apply(&mut by_hand, 70);
        assert_eq!(sent, by_hand);
        processing.played(played);
        echo.hear_speaker(played);
    }
}
