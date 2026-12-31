//! `cpal` streams on the devices the OS file picks, the same on every OS.
//!
//! `cpal` streams are not `Send` on every OS, so a dedicated thread owns them until the returned
//! [`AudioStreams`] is dropped.

use std::collections::VecDeque;

use cpal::traits::{DeviceTrait, StreamTrait};
use cpal::{ErrorKind, FromSample, SampleFormat, SizedSample};
use tokio::sync::mpsc;

use super::{Arrivals, AudioStreams, CHANNEL_FRAMES, DeviceNames, Devices, Lost, pair, prepare};
use crate::AudioChoice;
use crate::error::{SipError, SipResult};
use crate::media::audio::resample::Resampler;

/// Playback is trimmed to this much queued audio so latency cannot grow without bound.
const MAX_PLAYBACK_QUEUE_MS: usize = 200;

/// Opens the wanted devices (a `System Default…` name selects the OS default).
/// Blocks briefly while the devices start: call it from `spawn_blocking`.
pub(super) fn open(
    codec_rate: u32,
    frame_samples: usize,
    choice: &AudioChoice,
    speakerphone: bool,
    arrivals: &Arrivals,
) -> SipResult<Devices> {
    let (mic_tx, mic_rx) = mpsc::channel(CHANNEL_FRAMES);
    let (spk_tx, spk_rx) = mpsc::channel(CHANNEL_FRAMES);
    let (stop_tx, stop_rx) = std::sync::mpsc::channel::<()>();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel::<SipResult<DeviceNames>>();
    let lost = Lost::default();
    let watched = lost.clone();
    let (choice, arrivals) = (choice.clone(), arrivals.clone());

    std::thread::Builder::new()
        .name("call-audio".into())
        .spawn(move || {
            let streams = prepare(speakerphone)
                .and_then(|()| pair(&choice, speakerphone, &arrivals))
                .and_then(|pair| build(codec_rate, frame_samples, pair, mic_tx, spk_rx, &watched));
            match streams {
                Ok((names, streams)) => {
                    if ready_tx.send(Ok(names)).is_ok() {
                        // Returns when `AudioStreams` is dropped (the sender disconnects).
                        stop_rx.recv().ok();
                    }
                    drop(streams);
                }
                Err(err) => {
                    ready_tx.send(Err(err)).ok();
                }
            }
        })
        .map_err(|e| SipError::Audio(e.to_string()))?;

    let names = ready_rx
        .recv()
        .map_err(|_| SipError::Audio("audio thread ended before it started".into()))??;
    Ok(Devices {
        streams: AudioStreams {
            mic: mic_rx,
            speaker: spk_tx,
            stop: stop_tx,
        },
        names,
        lost,
    })
}

/// What [`open`] would open now.
pub(super) fn names(
    choice: &AudioChoice,
    speakerphone: bool,
    arrivals: &Arrivals,
) -> Option<DeviceNames> {
    let (microphone, speaker) = pair(choice, speakerphone, arrivals).ok()?;
    Some(DeviceNames {
        microphone: name_of(&microphone),
        speaker: name_of(&speaker),
    })
}

pub(super) fn name_of(device: &cpal::Device) -> String {
    let described = device.description();
    described.map_or_else(|_| String::new(), |described| described.name().to_owned())
}

/// Tells a stream that has to be opened again from one that only had a bad moment.
fn on_error(lost: Lost, stream: &'static str) -> impl FnMut(cpal::Error) + Send + 'static {
    move |err| {
        tracing::warn!(%err, stream, "audio stream error");
        let fatal = [
            ErrorKind::DeviceNotAvailable,
            ErrorKind::StreamInvalidated,
            ErrorKind::HostUnavailable,
        ];
        if fatal.contains(&err.kind()) {
            lost.report();
        }
    }
}

pub(super) fn audio_err(e: impl std::fmt::Display) -> SipError {
    SipError::Audio(e.to_string())
}

fn build(
    codec_rate: u32,
    frame: usize,
    (input, output): (cpal::Device, cpal::Device),
    mic_tx: mpsc::Sender<Vec<i16>>,
    spk_rx: mpsc::Receiver<Vec<i16>>,
    lost: &Lost,
) -> SipResult<(DeviceNames, (cpal::Stream, cpal::Stream))> {
    let names = DeviceNames {
        microphone: name_of(&input),
        speaker: name_of(&output),
    };
    let in_cfg = input.default_input_config().map_err(audio_err)?;
    let out_cfg = output.default_output_config().map_err(audio_err)?;

    let (for_input, for_output) = (lost.clone(), lost.clone());
    let capture = match in_cfg.sample_format() {
        SampleFormat::F32 => {
            capture::<f32>(&input, &in_cfg.into(), codec_rate, frame, mic_tx, for_input)?
        }
        SampleFormat::I16 => {
            capture::<i16>(&input, &in_cfg.into(), codec_rate, frame, mic_tx, for_input)?
        }
        SampleFormat::U16 => {
            capture::<u16>(&input, &in_cfg.into(), codec_rate, frame, mic_tx, for_input)?
        }
        other => {
            return Err(audio_err(format!(
                "unsupported input sample format {other:?}"
            )));
        }
    };
    let playback = match out_cfg.sample_format() {
        SampleFormat::F32 => {
            playback::<f32>(&output, &out_cfg.into(), codec_rate, spk_rx, for_output)?
        }
        SampleFormat::I16 => {
            playback::<i16>(&output, &out_cfg.into(), codec_rate, spk_rx, for_output)?
        }
        SampleFormat::U16 => {
            playback::<u16>(&output, &out_cfg.into(), codec_rate, spk_rx, for_output)?
        }
        other => {
            return Err(audio_err(format!(
                "unsupported output sample format {other:?}"
            )));
        }
    };
    capture.play().map_err(audio_err)?;
    playback.play().map_err(audio_err)?;
    Ok((names, (capture, playback)))
}

fn capture<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    codec_rate: u32,
    frame: usize,
    tx: mpsc::Sender<Vec<i16>>,
    lost: Lost,
) -> SipResult<cpal::Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels).max(1);
    let mut resampler = Resampler::new(config.sample_rate, codec_rate);
    let mut pending: Vec<i16> = Vec::with_capacity(frame * 2);
    device
        .build_input_stream(
            *config,
            move |data: &[T], _| {
                let mono: Vec<i16> = data
                    .chunks(channels)
                    .map(|f| {
                        let sum: f32 = f.iter().map(|s| f32::from_sample_(*s)).sum();
                        (sum / f.len() as f32 * 32767.0).clamp(-32768.0, 32767.0) as i16
                    })
                    .collect();
                pending.extend(resampler.process(&mono));
                while pending.len() >= frame {
                    let out: Vec<i16> = pending.drain(..frame).collect();
                    // A full channel means the session is behind: drop the frame, never block the device.
                    tx.try_send(out).ok();
                }
            },
            on_error(lost, "microphone"),
            None,
        )
        .map_err(audio_err)
}

fn playback<T>(
    device: &cpal::Device,
    config: &cpal::StreamConfig,
    codec_rate: u32,
    mut rx: mpsc::Receiver<Vec<i16>>,
    lost: Lost,
) -> SipResult<cpal::Stream>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = usize::from(config.channels).max(1);
    let device_rate = config.sample_rate;
    let max_queue = device_rate as usize * MAX_PLAYBACK_QUEUE_MS / 1000;
    let mut resampler = Resampler::new(codec_rate, device_rate);
    let mut queue: VecDeque<i16> = VecDeque::new();
    device
        .build_output_stream(
            *config,
            move |data: &mut [T], _| {
                let needed = data.len() / channels;
                while queue.len() < needed {
                    match rx.try_recv() {
                        Ok(frame) => queue.extend(resampler.process(&frame)),
                        Err(_) => break,
                    }
                }
                if queue.len() > max_queue {
                    queue.drain(..queue.len() - max_queue);
                }
                for out in data.chunks_mut(channels) {
                    let s = queue.pop_front().map_or(0.0, |s| f32::from(s) / 32768.0);
                    out.fill(T::from_sample(s));
                }
            },
            on_error(lost, "speaker"),
            None,
        )
        .map_err(audio_err)
}
