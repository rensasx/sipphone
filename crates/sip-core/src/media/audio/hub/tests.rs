use super::super::voice::{add_hum, loudest, power_of_voice, voice};
use super::*;
use crate::DeviceNames;

#[tokio::test]
async fn a_dead_hub_is_replaced_by_a_new_one() {
    let hub = AudioHub::new(AudioBackend::Silent, mpsc::unbounded_channel().0);
    let choice = AudioChoice::default();
    let dead = ActiveHub {
        calls: mpsc::unbounded_channel().0,
        devices: ActiveDevices::new(
            choice.clone(),
            false,
            DeviceNames::default(),
            mpsc::unbounded_channel().0,
            mpsc::unbounded_channel().0,
        ),
    };
    *hub.active.lock().await = Some(dead);
    let call = hub
        .attach(8_000, 160, &choice, Arc::default())
        .await
        .expect("attach");
    call.speaker.send(vec![0; 160]).await.expect("hub runs");
}

#[tokio::test]
async fn hub_attaches_multiple_clients_at_different_rates_and_closes_when_dropped() {
    let (events, mut levels) = mpsc::unbounded_channel();
    let hub = AudioHub::new(AudioBackend::Silent, events);
    let choice = AudioChoice {
        microphone: String::new(),
        speaker: String::new(),
        prefer_headset: false,
        switch_to_new_headset: false,
        loudspeaker: None,
    };
    let a = hub
        .attach(8_000, 160, &choice, Arc::default())
        .await
        .expect("attach 8k");
    let b = hub
        .attach(16_000, 320, &choice, Arc::default())
        .await
        .expect("attach 16k");

    assert!(hub.active.lock().await.is_some());
    a.speaker.send(vec![1000; 160]).await.expect("send a");
    b.speaker.send(vec![2000; 320]).await.expect("send b");

    let level = levels.recv().await.expect("a level");
    assert!(matches!(level, SipEvent::AudioLevels(l) if l.speaker > 0 && l.microphone == 0));

    drop(a);
    drop(b);
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert!(hub.active.lock().await.is_none());
    let mut last = None;
    while let Ok(level) = levels.try_recv() {
        last = Some(level);
    }
    assert_eq!(last, Some(SipEvent::AudioLevels(AudioLevels::default())));
}

/// What the far end of `call` is sent once everything has settled.
async fn sent(call: &mut AudioStreams) -> i16 {
    let mut last = 0;
    for _ in 0..8 {
        last = call.mic.recv().await.expect("a frame")[HUB_FRAME / 2];
    }
    last
}

#[tokio::test]
async fn in_a_conference_everybody_hears_everybody_but_themselves() {
    let hub = AudioHub::new(AudioBackend::Silent, mpsc::unbounded_channel().0);
    let choice = AudioChoice::default();
    let mut calls = Vec::new();
    // The last call is not in the conference; muting concerns our microphone only.
    for (muted, conference) in [(false, true), (true, true), (false, true), (false, false)] {
        let party = Arc::new(Party::default());
        party.set(muted, conference);
        let attached = hub.attach(HUB_RATE, HUB_FRAME, &choice, party).await;
        calls.push(attached.expect("attach"));
    }
    let voices = [100, 2_000, 30_000, 7];
    let speakers: Vec<_> = calls.iter().map(|call| call.speaker.clone()).collect();
    let talking = tokio::spawn(async move {
        loop {
            for (speaker, voice) in speakers.iter().zip(voices) {
                if speaker.send(vec![voice; HUB_FRAME]).await.is_err() {
                    return;
                }
            }
        }
    });
    let mut heard = Vec::new();
    for call in &mut calls {
        heard.push(sent(call).await);
    }
    assert_eq!(heard, [32_000, 30_100, 2_100, 0]);
    talking.abort();
}

#[test]
fn a_mix_that_is_too_loud_is_cut_off_and_never_wraps_around() {
    assert_eq!(to_pcm(&[60_000.0, -60_000.0]), [i16::MAX, i16::MIN]);
}

#[test]
fn a_frame_the_speaker_had_no_room_for_is_not_taken_for_an_echo() {
    /// From what the hub wanted to play to the same sound in the microphone.
    const DELAY: usize = 3 * HUB_FRAME;
    /// Frames until the canceller has adapted (2 s).
    const SETTLED: usize = 100;
    let mut seed = 1u32;
    let noise: Vec<i16> = (0..3 * HUB_RATE)
        .map(|_| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 16) as i16 / 8
        })
        .collect();
    let tuning = AudioTuning {
        echo_cancellation: true,
        noise_suppression: false,
        ..AudioTuning::default()
    };
    let (_tuning, tuning) = watch::channel(tuning);
    let mut sound = Sound::new(tuning, mpsc::unbounded_channel().0);
    // Nobody takes the frames, so nothing after the first one is ever played.
    let (speaker, _full) = mpsc::channel(1);
    let energy = |frame: &[i16]| frame.iter().map(|&s| f64::from(s).powi(2)).sum::<f64>();
    let (mut frames, mut before, mut after) = (0, 0.0, 0.0);
    let heard = noise.chunks(HUB_FRAME);
    for (heard, wanted) in heard.zip(noise[DELAY..].chunks(HUB_FRAME)) {
        let sent = sound.captured(heard);
        frames += 1;
        if frames > SETTLED {
            before += energy(heard);
            after += energy(&sent);
        }
        let mix = wanted.iter().map(|&s| f32::from(s)).collect();
        sound.play(Some(mix), &speaker);
    }
    // Taken for an echo, less than a thousandth would be left.
    assert!(after > before / 10.0, "{before} -> {after}");
}

/// A `Sound` with all or only some of what is done to the microphone.
fn sound_with(tuning: AudioTuning) -> (watch::Sender<AudioTuning>, Sound) {
    let (keep, tuning) = watch::channel(tuning);
    (keep, Sound::new(tuning, mpsc::unbounded_channel().0))
}

fn spoken(sound: &mut Sound, voice: &[f32]) -> Vec<f32> {
    let frames = voice.chunks(HUB_FRAME);
    let sent = frames.flat_map(|frame| sound.captured(&to_pcm(frame)));
    sent.map(f32::from).collect()
}

/// How loud a voice is sent after other devices took the place of those a quiet voice came from.
fn sent_after_a_change(microphone_changed: bool, peak: f32) -> f32 {
    let (_keep, mut sound) = sound_with(AudioTuning {
        automatic_gain: true,
        noise_suppression: false,
        ..AudioTuning::default()
    });
    let raised = spoken(&mut sound, &voice(12, 600.0));
    let raised = loudest(&raised[raised.len() / 2..]);
    assert!(raised > 5_000.0, "the gain is up: {raised}");
    let replace = DeviceChange::Replace {
        devices: Devices::silent(),
        microphone_changed,
        loudspeaker: false,
    };
    change_devices(replace, &mut Devices::silent(), &mut sound);
    loudest(&spoken(&mut sound, &voice(2, peak)))
}

#[test]
fn another_microphone_does_not_inherit_the_gain_of_the_last_one() {
    let sent = sent_after_a_change(true, 20_000.0);
    assert!(sent < 23_000.0, "as loud as it was spoken: {sent}");
}

#[test]
fn another_loudspeaker_does_not_make_the_user_quiet() {
    let sent = sent_after_a_change(false, 600.0);
    assert!(sent > 5_000.0, "still raised: {sent}");
}

/// First the user speaks quietly, then only the far end does, out of the loudspeaker: what the
/// microphone hears of both, with the noise of the room and hum, and what the speaker plays.
fn conversation(half: usize) -> (Vec<f32>, Vec<f32>) {
    let seconds = 2 * half / HUB_RATE as usize;
    let mut far = voice(seconds, 8_000.0);
    far[..half].fill(0.0);
    let mut microphone = voice(seconds, 1_500.0);
    microphone[half..].fill(0.0);
    let mut seed = 1u32;
    for (i, sample) in microphone.iter_mut().enumerate() {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        *sample += ((seed >> 16) as f32 / 65_536.0 - 0.5) * 60.0;
        *sample += i.checked_sub(3 * HUB_FRAME).map_or(0.0, |at| far[at] * 0.3);
    }
    add_hum(&mut microphone, 50.0, 100.0);
    (microphone, far)
}

#[test]
fn a_quiet_voice_is_raised_but_not_the_echo_with_everything_switched_on() {
    const HALF: usize = 12 * HUB_RATE as usize;
    const SETTLED: usize = 8 * HUB_RATE as usize;
    let (microphone, far) = conversation(HALF);
    let (_keep, mut sound) = sound_with(AudioTuning {
        echo_cancellation: true,
        noise_suppression: true,
        automatic_gain: true,
        ..AudioTuning::default()
    });
    let (speaker, mut played) = mpsc::channel(1);
    let mut sent = Vec::new();
    for (heard, wanted) in microphone.chunks(HUB_FRAME).zip(far.chunks(HUB_FRAME)) {
        sent.extend(spoken(&mut sound, heard));
        sound.play(Some(wanted.to_vec()), &speaker);
        played.try_recv().expect("the frame is played");
    }
    let louder = |from: usize, to: usize| {
        (power_of_voice(&sent[from..to]) / power_of_voice(&microphone[from..to])).sqrt()
    };
    let voice = louder(SETTLED, HALF);
    assert!(voice > 4.0, "the voice: {voice}");
    let echo = louder(HALF + SETTLED, 2 * HALF);
    assert!(echo < 0.01, "the echo: {echo}");
}

#[test]
fn the_loudspeaker_is_cleaned_of_its_echo_although_the_user_did_not_ask_for_it() {
    const SECONDS: usize = 4;
    let far = voice(SECONDS, 8_000.0);
    let echo: Vec<f32> = (0..far.len())
        .map(|i| i.checked_sub(3 * HUB_FRAME).map_or(0.0, |at| far[at] * 0.4))
        .collect();
    let settled = far.len() / 2;
    let left = |loudspeaker: bool| {
        let (_keep, mut sound) = sound_with(AudioTuning::default());
        for loudspeaker in [!loudspeaker, loudspeaker] {
            let replace = DeviceChange::Replace {
                devices: Devices::silent(),
                microphone_changed: true,
                loudspeaker,
            };
            change_devices(replace, &mut Devices::silent(), &mut sound);
        }
        let (speaker, mut played) = mpsc::channel(1);
        let mut sent = Vec::new();
        for (heard, wanted) in echo.chunks(HUB_FRAME).zip(far.chunks(HUB_FRAME)) {
            sent.extend(spoken(&mut sound, heard));
            sound.play(Some(wanted.to_vec()), &speaker);
            played.try_recv().expect("the frame is played");
        }
        power_of_voice(&sent[settled..]) / power_of_voice(&echo[settled..])
    };
    let (aloud, in_the_headset) = (left(true), left(false));
    assert!(aloud < 0.001, "30 dB less: {aloud}");
    assert!(in_the_headset > 0.9, "untouched: {in_the_headset}");
}

#[test]
fn the_echo_stays_gone_when_the_far_end_pauses() {
    /// Every fifth frame nothing comes from the far end: a pause shorter than the way of the echo.
    const TURN: usize = 5;
    const SPOKEN: usize = 4;
    const FRAMES: usize = 300;
    const SETTLED: usize = 200;
    let (_keep, mut sound) = sound_with(AudioTuning {
        echo_cancellation: true,
        noise_suppression: false,
        ..AudioTuning::default()
    });
    let mut seed = 1u32;
    let mut noise = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        ((seed >> 16) as f32 / 65_536.0 - 0.5) * 8_000.0
    };
    let far: Vec<Option<Vec<f32>>> = (0..FRAMES)
        .map(|at| (at % TURN < SPOKEN).then(|| (0..HUB_FRAME).map(|_| noise()).collect()))
        .collect();
    let (speaker, mut played) = mpsc::channel(1);
    let energy = |frame: &[f32]| frame.iter().map(|s| f64::from(*s).powi(2)).sum::<f64>();
    let (mut before, mut after) = (0.0, 0.0);
    for at in 0..FRAMES {
        // Three frames from the speaker to the microphone.
        let echo = at.checked_sub(3).and_then(|at| far[at].as_ref());
        let heard = echo.map_or_else(
            || vec![0.0; HUB_FRAME],
            |echo| echo.iter().map(|sample| sample * 0.4).collect(),
        );
        let sent = spoken(&mut sound, &heard);
        if at >= SETTLED {
            before += energy(&heard);
            after += energy(&sent);
        }
        sound.play(far[at].clone(), &speaker);
        played.try_recv().ok();
    }
    // Not told of the pauses, the canceller leaves a thirtieth.
    assert!(after < before / 1_000.0, "30 dB less: {before} -> {after}");
}
