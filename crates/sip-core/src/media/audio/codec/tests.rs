use super::*;

fn tone(rate: u32, len: usize) -> Vec<i16> {
    (0..len)
        .map(|i| {
            let t = i as f32 / rate as f32;
            (f32::sin(2.0 * std::f32::consts::PI * 440.0 * t) * 8000.0) as i16
        })
        .collect()
}

fn rms_error(a: &[i16], b: &[i16]) -> f32 {
    let sum: f32 = a
        .iter()
        .zip(b)
        .map(|(x, y)| (*x as f32 - *y as f32).powi(2))
        .sum();
    (sum / a.len() as f32).sqrt()
}

#[test]
fn a_20ms_packet_has_the_rfc_3551_size() {
    for (codec, bytes, step) in [
        (Codec::Pcmu, 160, 160),
        (Codec::Pcma, 160, 160),
        (Codec::G722, 160, 160),
    ] {
        let pcm = tone(codec.sample_rate(), codec.samples_per_packet());
        let payload = encoder(codec).encode(&pcm);
        assert_eq!(payload.len(), bytes, "{codec:?}");
        assert_eq!(codec.timestamp_step(), step, "{codec:?}");
    }
}

/// More samples than any codec delays the sound by.
const MAX_DELAY: usize = 400;

#[test]
fn every_codec_round_trips_a_tone_closely() {
    for codec in Codec::ALL {
        let mut enc = encoder(codec);
        let mut dec = decoder(codec);
        let pcm = tone(codec.sample_rate(), codec.samples_per_packet() * 10);
        let mut out = Vec::new();
        for frame in pcm.chunks(codec.samples_per_packet()) {
            out.extend(dec.decode(&enc.encode(frame)));
        }
        assert_eq!(out.len(), pcm.len(), "{codec:?}");
        // G.722 and Opus delay the sound; compare after it settles, allowing a shift.
        let skip = codec.samples_per_packet() * 2;
        let best = (0..MAX_DELAY)
            .map(|d| {
                rms_error(
                    &pcm[skip..pcm.len() - MAX_DELAY],
                    &out[skip + d..out.len() - MAX_DELAY + d],
                )
            })
            .fold(f32::MAX, f32::min);
        assert!(best < 600.0, "{codec:?} error {best}");
    }
}

#[test]
fn only_opus_restores_a_lost_packet_itself() {
    for codec in Codec::ALL {
        let restored = decoder(codec).conceal(None).map(|sound| sound.len());
        let expected = (codec == Codec::Opus).then(|| codec.samples_per_packet());
        assert_eq!(restored, expected, "{codec:?}");
    }
}

#[test]
fn pcmu_and_pcma_are_not_mixed_up() {
    // Silence, and the loudest sample, in ITU-T G.711.
    for (codec, payload) in [(Codec::Pcmu, [0xff, 0x80]), (Codec::Pcma, [0xd5, 0xaa])] {
        assert_eq!(encoder(codec).encode(&[0, i16::MAX]), payload, "{codec:?}");
        let [silence, loudest] = decoder(codec).decode(&payload)[..] else {
            panic!("{codec:?}: a sample for a byte");
        };
        assert!(silence.abs() < 10 && loudest > 32_000, "{codec:?}");
    }
}
