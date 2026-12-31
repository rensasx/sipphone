//! `cpal` audio, the same on macOS, Windows and Linux.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};

use super::{AudioInventory, Turn};
use crate::models::{SYSTEM_DEFAULT, is_system_default};
use crate::{AppError, AppResult, Ringtone};

/// How long a ringtone plays, and how often a playing sound looks whether its turn is over.
const RINGTONE_LENGTH: Duration = Duration::from_millis(950);
/// The sound itself is a little shorter, so it never ends with a click.
const RINGTONE_SOUND_SECS: f32 = 0.9;
const TURN_CHECK: Duration = Duration::from_millis(25);

/// Enumerates real audio devices on desktop (macOS/Windows/Linux) or native OS routes on mobile.
pub fn enumerate_audio_devices() -> AudioInventory {
    let host = cpal::default_host();
    let inputs = collect_devices(host.default_input_device(), host.input_devices().ok());
    let outputs = collect_devices(host.default_output_device(), host.output_devices().ok());

    AudioInventory {
        inputs,
        outputs,
        is_mobile_routing: false,
    }
}

fn collect_devices<I>(default_dev: Option<cpal::Device>, devices: Option<I>) -> Vec<String>
where
    I: Iterator<Item = cpal::Device>,
{
    let mut out = Vec::new();
    let default_name =
        default_dev.and_then(|d| d.description().ok().map(|desc| desc.name().to_owned()));
    match default_name {
        Some(name) => out.push(format!("{SYSTEM_DEFAULT} ({name})")),
        None => out.push(String::from(SYSTEM_DEFAULT)),
    }
    if let Some(devs) = devices {
        for dev in devs {
            if let Ok(desc) = dev.description() {
                let name = desc.name().to_owned();
                if !out.contains(&name) {
                    out.push(name);
                }
            }
        }
    }
    out
}

fn audio_error(err: impl ToString) -> AppError {
    AppError::Audio(err.to_string())
}

/// The device of this name, or the default one when it is gone or was never chosen.
fn output_device(name: &str) -> AppResult<cpal::Device> {
    let host = cpal::default_host();
    let chosen = || {
        host.output_devices().ok()?.find(|device| {
            device
                .description()
                .is_ok_and(|description| description.name() == name)
        })
    };
    let device = if is_system_default(name) {
        None
    } else {
        chosen()
    };
    device
        .or_else(|| host.default_output_device())
        .ok_or_else(|| audio_error("no output audio device"))
}

/// Plays the ringtone once.
pub(super) fn play_ringtone(ringtone: Ringtone, speaker: &str, turn: &Turn) -> AppResult<()> {
    let device = output_device(speaker)?;
    let supported = device.default_output_config().map_err(audio_error)?;
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let stream = match format {
        SampleFormat::F32 => tone_stream::<f32>(&device, &config, ringtone),
        SampleFormat::I16 => tone_stream::<i16>(&device, &config, ringtone),
        SampleFormat::U16 => tone_stream::<u16>(&device, &config, ringtone),
        other => Err(audio_error(format!("unsupported sample format {other}"))),
    }?;
    stream.play().map_err(audio_error)?;
    let started = std::time::Instant::now();
    while started.elapsed() < RINGTONE_LENGTH && !turn.is_over() {
        std::thread::sleep(TURN_CHECK);
    }
    Ok(())
}

fn tone_stream<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    ringtone: Ringtone,
) -> AppResult<cpal::Stream> {
    let rate = config.sample_rate as f32;
    let channels = usize::from(config.channels).max(1);
    let mut frame_no: usize = 0;
    device
        .build_output_stream(
            *config,
            move |data: &mut [T], _| {
                for frame in data.chunks_mut(channels) {
                    let sample = synth_ringtone(ringtone, frame_no as f32 / rate);
                    frame.fill(T::from_sample(sample));
                    frame_no = frame_no.saturating_add(1);
                }
            },
            stream_error,
            None,
        )
        .map_err(audio_error)
}

/// The ringtone at `t` seconds; silent once it is over.
fn synth_ringtone(ringtone: Ringtone, t: f32) -> f32 {
    use std::f32::consts::TAU;

    if t >= RINGTONE_SOUND_SECS {
        return 0.0;
    }

    match ringtone {
        Ringtone::ClassicBell => {
            // Dual-tone telephone ring in two short bursts.
            if (0.0..0.32).contains(&t) || (0.44..0.76).contains(&t) {
                let local = if t < 0.35 { t } else { t - 0.44 };
                let env = (local / 0.015).min(1.0) * (1.0 - (local / 0.32)).max(0.0);
                let ring = ((TAU * 440.0 * t).sin() + (TAU * 480.0 * t).sin()) * 0.5;
                ring * env * 0.22
            } else {
                0.0
            }
        }
        Ringtone::MinimalChime => {
            // Soft pure two-tone chime: A5 -> E5.
            const NOTES: [(f32, f32); 2] = [(0.00, 880.00), (0.24, 659.25)];
            let mut sum = 0.0;
            for (start, freq) in NOTES {
                if t >= start {
                    let dt = t - start;
                    let env = (dt / 0.015).min(1.0) * (-dt * 5.0).exp();
                    sum += (TAU * freq * dt).sin() * env;
                }
            }
            sum * 0.20
        }
        Ringtone::SoftMarimba => {
            // Gentle 4-note arpeggio: F4, A4, C5, F5.
            const NOTES: [(f32, f32); 4] = [
                (0.00, 349.23),
                (0.16, 440.00),
                (0.32, 523.25),
                (0.48, 698.46),
            ];
            let mut sum = 0.0;
            for (start, freq) in NOTES {
                if t >= start {
                    let dt = t - start;
                    let env = (dt / 0.008).min(1.0) * (-dt * 7.5).exp();
                    sum += (TAU * freq * dt).sin() * env;
                }
            }
            sum * 0.22
        }
        Ringtone::ApexPulse => {
            // Crisp 3-note chime (C5, E5, G5).
            const NOTES: [(f32, f32); 3] = [(0.00, 523.25), (0.14, 659.25), (0.28, 783.99)];
            let mut sum = 0.0;
            for (start, freq) in NOTES {
                if t >= start {
                    let dt = t - start;
                    let env = (dt / 0.008).min(1.0) * (-dt * 6.5).exp();
                    sum += ((TAU * freq * dt).sin() + 0.25 * (TAU * freq * 2.0 * dt).sin()) * env;
                }
            }
            sum * 0.20
        }
    }
}

/// Plays a recording to its end, or until its turn is over.
pub(super) fn play_recording(path: &str, speaker: &str, turn: &Turn) -> AppResult<()> {
    let (rate, samples) = crate::recording::read_wav_pcm(path)?;
    if samples.is_empty() {
        return Ok(());
    }
    let device = output_device(speaker)?;
    let supported = device.default_output_config().map_err(audio_error)?;
    let format = supported.sample_format();
    let config: cpal::StreamConfig = supported.into();
    let playback = Playback::new(samples, rate, config.sample_rate);
    let stream = match format {
        SampleFormat::F32 => playback.stream::<f32>(&device, &config),
        SampleFormat::I16 => playback.stream::<i16>(&device, &config),
        SampleFormat::U16 => playback.stream::<u16>(&device, &config),
        other => Err(audio_error(format!("unsupported sample format {other}"))),
    }?;
    stream.play().map_err(audio_error)?;
    while !playback.is_finished() && !turn.is_over() {
        std::thread::sleep(TURN_CHECK);
    }
    Ok(())
}

/// A recording on its way to the speaker, resampled to the rate of the device.
struct Playback {
    samples: Arc<[i16]>,
    /// Recorded samples per frame of the device.
    step: f64,
    frames: usize,
    played: Arc<AtomicUsize>,
}

impl Playback {
    fn new(samples: Vec<i16>, rate: u32, device_rate: u32) -> Self {
        let step = f64::from(rate) / f64::from(device_rate);
        Self {
            frames: (samples.len() as f64 / step) as usize,
            samples: samples.into(),
            step,
            played: Arc::default(),
        }
    }

    fn is_finished(&self) -> bool {
        self.played.load(Ordering::Relaxed) >= self.frames
    }

    fn stream<T: SizedSample + FromSample<i16>>(
        &self,
        device: &cpal::Device,
        config: &cpal::StreamConfig,
    ) -> AppResult<cpal::Stream> {
        let (samples, played, step) = (
            Arc::clone(&self.samples),
            Arc::clone(&self.played),
            self.step,
        );
        let channels = usize::from(config.channels).max(1);
        device
            .build_output_stream(
                *config,
                move |data: &mut [T], _| {
                    let mut frame_no = played.load(Ordering::Relaxed);
                    for frame in data.chunks_mut(channels) {
                        let sample = samples.get((frame_no as f64 * step) as usize);
                        frame.fill(T::from_sample(sample.copied().unwrap_or(0)));
                        frame_no = frame_no.saturating_add(1);
                    }
                    played.store(frame_no, Ordering::Relaxed);
                },
                stream_error,
                None,
            )
            .map_err(audio_error)
    }
}

fn stream_error(err: cpal::Error) {
    tracing::warn!(%err, "the audio stream reported an error");
}
