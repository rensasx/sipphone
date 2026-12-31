//! Shared audio device hub: opens OS sound devices once and mixes/routes across calls.

use std::collections::VecDeque;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::{Mutex, mpsc, watch};
use tokio::time::{MissedTickBehavior, interval};

use super::device::{AudioStreams, Devices};
use super::devices::{ActiveDevices, DeviceChange, DeviceFinder, DeviceWatch};
use super::frame::{HUB_FRAME, HUB_RATE};
use super::microphone::Microphone;
use super::party::Party;
use super::processing::{Meter, Processing};
use super::resample::Resampler;
use crate::error::{SipError, SipResult};
use crate::media::rtp::PTIME_MS;
use crate::{AudioBackend, AudioChoice, AudioLevels, AudioTuning, SipEvent, SpeakerphoneState};

/// Frames between two level reports (100 ms).
const LEVEL_FRAMES: u32 = 5;
const CLIENT_CHANNEL_FRAMES: usize = 16;

struct Client {
    party: Arc<Party>,
    frame_samples: usize,
    mic_tx: mpsc::Sender<Vec<i16>>,
    spk_rx: mpsc::Receiver<Vec<i16>>,
    stop_rx: std::sync::mpsc::Receiver<()>,
    mic_resampler: Resampler,
    spk_resampler: Resampler,
    mic_buf: VecDeque<i16>,
    spk_buf: VecDeque<i16>,
}

impl Client {
    /// The next frame of what the far end says.
    fn heard(&mut self) -> Option<Vec<i16>> {
        if let Ok(frame) = self.spk_rx.try_recv() {
            self.spk_buf.extend(self.spk_resampler.process(&frame));
        }
        (self.spk_buf.len() >= HUB_FRAME).then(|| self.spk_buf.drain(..HUB_FRAME).collect())
    }

    /// Hands the call a frame to send to the far end.
    fn say(&mut self, samples: &[i16]) {
        self.mic_buf.extend(self.mic_resampler.process(samples));
        while self.mic_buf.len() >= self.frame_samples {
            let frame: Vec<i16> = self.mic_buf.drain(..self.frame_samples).collect();
            if self.mic_tx.try_send(frame).is_err() {
                break;
            }
        }
    }
}

fn add(mix: &mut [f32], samples: &[i16]) {
    for (slot, &sample) in mix.iter_mut().zip(samples) {
        *slot += f32::from(sample);
    }
}

/// One frame between the calls: each gets the microphone, and in a conference also everybody
/// else in it, but never itself. Returns what the speaker plays: all calls together, or `None`
/// when no call says anything.
fn exchange(clients: &mut [Client], mic: &[i16]) -> Option<Vec<f32>> {
    let heard: Vec<Option<Vec<i16>>> = clients.iter_mut().map(Client::heard).collect();
    let mut conference = vec![0.0f32; HUB_FRAME];
    let mut speaker = vec![0.0f32; HUB_FRAME];
    for (client, frame) in clients.iter().zip(&heard) {
        let Some(frame) = frame else { continue };
        add(&mut speaker, frame);
        if client.party.is_in_conference() {
            add(&mut conference, frame);
        }
    }
    for (client, own) in clients.iter_mut().zip(&heard) {
        let muted = client.party.is_muted();
        if !client.party.is_in_conference() {
            if muted {
                client.say(&[0; HUB_FRAME]);
            } else {
                client.say(mic);
            }
            continue;
        }
        let mut others = conference.clone();
        if let Some(own) = own {
            for (slot, &sample) in others.iter_mut().zip(own) {
                *slot -= f32::from(sample);
            }
        }
        if !muted {
            add(&mut others, mic);
        }
        client.say(&to_pcm(&others));
    }
    heard.iter().any(Option::is_some).then_some(speaker)
}

/// The running hub: the way for a call to join it, and its devices.
struct ActiveHub {
    calls: mpsc::UnboundedSender<Box<Client>>,
    devices: ActiveDevices,
}

/// Owns at most one open [`AudioStreams`] device pair and routes/mixes for all active calls.
pub struct AudioHub {
    finder: DeviceFinder,
    active: Arc<Mutex<Option<ActiveHub>>>,
    tuning: watch::Sender<AudioTuning>,
    events: mpsc::UnboundedSender<SipEvent>,
}

impl AudioHub {
    pub fn new(backend: AudioBackend, events: mpsc::UnboundedSender<SipEvent>) -> Self {
        Self {
            finder: DeviceFinder::new(backend),
            tuning: watch::Sender::new(AudioTuning::default()),
            events,
            active: Arc::new(Mutex::new(None)),
        }
    }

    /// Changes the volumes and what is done to the sound of the microphone, also of running calls.
    pub fn set_tuning(&self, tuning: AudioTuning) {
        self.tuning.send_replace(tuning);
    }

    /// Tells the shell which devices a call with this choice uses now.
    pub fn report_devices(&self, choice: AudioChoice) {
        let (finder, events, active) = (
            self.finder.clone(),
            self.events.clone(),
            Arc::clone(&self.active),
        );
        tokio::spawn(async move {
            let speakerphone = active
                .lock()
                .await
                .as_ref()
                .is_some_and(|hub| hub.devices.speakerphone());
            let found = finder.connected(&choice, speakerphone).await;
            if events.send(SipEvent::AudioDevices(found)).is_err() {
                tracing::debug!("SIP event receiver is closed");
            }
        });
    }

    /// Routes call audio to the loudspeaker (`true`) or back to the normal device/headset (`false`).
    pub fn set_speakerphone(&self, on: bool) {
        let (finder, active, events) = (
            self.finder.clone(),
            Arc::clone(&self.active),
            self.events.clone(),
        );
        tokio::spawn(async move {
            let mut guard = active.lock().await;
            if let Some(hub) = guard.as_mut() {
                hub.devices.set_speakerphone(&finder, on).await;
            } else if events
                .send(SipEvent::Speakerphone(SpeakerphoneState::default()))
                .is_err()
            {
                tracing::debug!("SIP event receiver is closed");
            }
        });
    }

    /// Attaches a call stream at `codec_rate` / `frame_samples` to the shared OS devices.
    pub async fn attach(
        &self,
        codec_rate: u32,
        frame_samples: usize,
        choice: &AudioChoice,
        party: Arc<Party>,
    ) -> SipResult<AudioStreams> {
        let (mic_tx, mic_rx) = mpsc::channel(CLIENT_CHANNEL_FRAMES);
        let (spk_tx, spk_rx) = mpsc::channel(CLIENT_CHANNEL_FRAMES);
        let (stop_tx, stop_rx) = std::sync::mpsc::channel();
        let client = Box::new(Client {
            party,
            frame_samples,
            mic_tx,
            spk_rx,
            stop_rx,
            mic_resampler: Resampler::new(HUB_RATE, codec_rate),
            spk_resampler: Resampler::new(codec_rate, HUB_RATE),
            mic_buf: VecDeque::with_capacity(frame_samples * 2),
            spk_buf: VecDeque::with_capacity(HUB_FRAME * 2),
        });

        let mut guard = Arc::clone(&self.active).lock_owned().await;
        if guard.as_ref().is_some_and(|hub| !hub.devices.uses(choice)) {
            let (finder, choice) = (self.finder.clone(), choice.clone());
            // On a task of its own: a call that ends meanwhile must not leave the others in silence.
            let switch = tokio::spawn(async move {
                if let Some(hub) = guard.as_mut() {
                    hub.devices.switch(&finder, choice).await?;
                }
                Ok(guard)
            });
            guard = switch.await.map_err(|e| SipError::Audio(e.to_string()))??;
        }
        let client = match guard.as_ref() {
            Some(hub) => match hub.calls.send(client) {
                Ok(()) => {
                    return Ok(AudioStreams {
                        mic: mic_rx,
                        speaker: spk_tx,
                        stop: stop_tx,
                    });
                }
                // The hub task died: open the devices again instead of failing every later call.
                Err(mpsc::error::SendError(client)) => {
                    tracing::warn!("the audio hub stopped unexpectedly; starting it again");
                    *guard = None;
                    client
                }
            },
            None => client,
        };

        let available = self.finder.can_speakerphone(choice).await;
        let devices = self.finder.open(choice, false).await?;
        let (calls, calls_rx) = mpsc::unbounded_channel();
        let (changes, changes_rx) = mpsc::unbounded_channel();
        *guard = Some(ActiveHub {
            calls,
            devices: ActiveDevices::new(
                choice.clone(),
                available,
                devices.names.clone(),
                changes,
                self.events.clone(),
            ),
        });
        let runner = Runner {
            devices,
            clients: vec![*client],
            calls: calls_rx,
            changes: changes_rx,
            finder: self.finder.clone(),
            active: Arc::clone(&self.active),
            watch: DeviceWatch::default(),
            sound: Sound::new(self.tuning.subscribe(), self.events.clone()),
        };
        tokio::spawn(runner.run());

        Ok(AudioStreams {
            mic: mic_rx,
            speaker: spk_tx,
            stop: stop_tx,
        })
    }
}

/// The sound itself, between the devices and the calls.
struct Sound {
    processing: Processing,
    events: mpsc::UnboundedSender<SipEvent>,
    microphone: Microphone,
    mic_meter: Meter,
    speaker_meter: Meter,
    frames: u32,
    reported: AudioLevels,
}

impl Sound {
    fn new(tuning: watch::Receiver<AudioTuning>, events: mpsc::UnboundedSender<SipEvent>) -> Self {
        Self {
            processing: Processing::new(tuning),
            events,
            microphone: Microphone::new(),
            mic_meter: Meter::default(),
            speaker_meter: Meter::default(),
            frames: 0,
            reported: AudioLevels::default(),
        }
    }

    fn devices_changed(&mut self, microphone_changed: bool, loudspeaker: bool) {
        self.microphone = Microphone::new();
        self.processing
            .devices_changed(microphone_changed, loudspeaker);
    }

    /// The microphone's frame as the calls get it.
    fn captured(&mut self, frame: &[i16]) -> Vec<i16> {
        let mut samples: Vec<f32> = frame.iter().map(|&s| f32::from(s)).collect();
        self.processing.microphone(&mut samples);
        self.mic_meter.hear(&samples);
        to_pcm(&samples)
    }

    /// Plays the mix of all calls; `None` is silence.
    fn play(&mut self, mix: Option<Vec<f32>>, speaker: &mpsc::Sender<Vec<i16>>) {
        let Some(mut mix) = mix else {
            self.processing.played(&[0.0; HUB_FRAME]);
            return;
        };
        self.processing.speaker(&mut mix);
        self.speaker_meter.hear(&mix);
        if speaker.try_send(to_pcm(&mix)).is_err() {
            tracing::trace!("audio hub speaker queue full; frame dropped");
            // What was never played cannot come back as an echo.
            mix.fill(0.0);
        }
        self.processing.played(&mix);
    }

    fn frame_done(&mut self) {
        self.frames += 1;
        if self.frames.is_multiple_of(LEVEL_FRAMES) {
            let levels = AudioLevels {
                microphone: self.mic_meter.read(),
                speaker: self.speaker_meter.read(),
            };
            self.report(levels);
        }
    }

    fn report(&mut self, levels: AudioLevels) {
        if levels == self.reported {
            return;
        }
        self.reported = levels;
        if self.events.send(SipEvent::AudioLevels(levels)).is_err() {
            tracing::debug!("SIP event receiver is closed");
        }
    }
}

fn to_pcm(samples: &[f32]) -> Vec<i16> {
    // The cast saturates.
    samples.iter().map(|s| s.round() as i16).collect()
}

fn change_devices(change: DeviceChange, current: &mut Devices, sound: &mut Sound) {
    match change {
        DeviceChange::Replace {
            devices,
            microphone_changed,
            loudspeaker,
        } => {
            *current = devices;
            sound.devices_changed(microphone_changed, loudspeaker);
        }
        DeviceChange::Release(reply) => {
            // Nobody waits any more: the streams are dropped, which closes them too.
            let released = std::mem::replace(current, Devices::silent());
            reply.send(released.streams).ok();
        }
    }
}

/// The task of the hub: it runs as long as there are calls.
struct Runner {
    devices: Devices,
    clients: Vec<Client>,
    calls: mpsc::UnboundedReceiver<Box<Client>>,
    changes: mpsc::UnboundedReceiver<DeviceChange>,
    finder: DeviceFinder,
    active: Arc<Mutex<Option<ActiveHub>>>,
    watch: DeviceWatch,
    sound: Sound,
}

impl Runner {
    async fn run(mut self) {
        let mut clock = interval(Duration::from_millis(u64::from(PTIME_MS)));
        clock.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            tokio::select! {
                // A call that joins after a change of the devices never hears the ones before it.
                biased;
                change = self.changes.recv() => match change {
                    Some(change) => change_devices(change, &mut self.devices, &mut self.sound),
                    None => break,
                },
                client = self.calls.recv() => match client {
                    Some(client) => self.clients.push(*client),
                    None => break,
                },
                _ = clock.tick() => {
                    self.clients.retain(|client| !matches!(
                        client.stop_rx.try_recv(),
                        Err(std::sync::mpsc::TryRecvError::Disconnected)
                    ));
                    if self.clients.is_empty() {
                        // Whoever holds it is attaching a call, and may wait for this task to answer.
                        let Ok(mut active) = self.active.try_lock() else { continue };
                        // A call that joined just before `active` was locked goes on with this hub.
                        while let Ok(client) = self.calls.try_recv() {
                            self.clients.push(*client);
                        }
                        if self.clients.is_empty() {
                            *active = None;
                            break;
                        }
                    }
                    self.frame();
                }
            }
        }
        drop(self.devices);
        self.sound.report(AudioLevels::default());
    }

    /// One frame of sound in both directions.
    fn frame(&mut self) {
        let captured = self.sound.microphone.next(&mut self.devices.streams.mic);
        let captured = captured.filter(|frame| frame.len() == HUB_FRAME);
        let mic = captured.unwrap_or_else(|| vec![0; HUB_FRAME]);
        let mic = self.sound.captured(&mic);
        let mix = exchange(&mut self.clients, &mic);
        self.sound.play(mix, &self.devices.streams.speaker);
        self.sound.frame_done();
        let (finder, active) = (&self.finder, &self.active);
        self.watch.frame_done(&self.devices.lost, |lost| {
            let (finder, active) = (finder.clone(), Arc::clone(active));
            async move {
                if let Some(hub) = active.lock().await.as_mut() {
                    hub.devices.follow(&finder, lost).await;
                }
            }
        });
    }
}

#[cfg(test)]
mod tests;
