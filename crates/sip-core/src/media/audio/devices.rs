//! Which sound devices the running hub uses: the wanted ones, or the default ones of the system while
//! the wanted ones are not connected. A headset that is unplugged during a call, or plugged in
//! again, changes them without anybody asking.

use std::time::Duration;

use tokio::sync::{mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::timeout;

use super::device::{Arrivals, AudioStreams, Devices, Lost};
use super::frame::{HUB_FRAME, HUB_RATE};
use crate::error::{SipError, SipResult};
use crate::{AudioBackend, AudioChoice, DeviceNames, SipEvent, SpeakerphoneState};

/// How long devices may take to close before others are opened all the same.
const CLOSE_WAIT: Duration = Duration::from_secs(1);
/// Frames between two looks at which devices are connected (1 s).
const LOOK_FRAMES: u32 = 50;
/// Frames before devices that keep failing are opened once more (0.5 s).
const RETRY_FRAMES: u32 = 25;

/// What the hub has to do with its devices.
pub(super) enum DeviceChange {
    Replace {
        devices: Devices,
        microphone_changed: bool,
        /// The far end is heard in the room, and by the microphone.
        loudspeaker: bool,
    },
    /// Hands over the open devices; the calls stay in silence until others replace them.
    Release(oneshot::Sender<AudioStreams>),
}

/// The devices the running hub was given, and the way to give it others.
pub(super) struct ActiveDevices {
    wanted: AudioChoice,
    speakerphone: bool,
    reported_speakerphone: SpeakerphoneState,
    /// The last devices it had.
    names: DeviceNames,
    /// Off while nothing could be opened: the calls are in silence.
    open: bool,
    /// Connected devices that would be used but do not open; not tried again until others are.
    refused: Option<DeviceNames>,
    changes: mpsc::UnboundedSender<DeviceChange>,
    events: mpsc::UnboundedSender<SipEvent>,
}

impl ActiveDevices {
    pub fn new(
        wanted: AudioChoice,
        available: bool,
        names: DeviceNames,
        changes: mpsc::UnboundedSender<DeviceChange>,
        events: mpsc::UnboundedSender<SipEvent>,
    ) -> Self {
        let mut active = Self {
            wanted,
            speakerphone: false,
            reported_speakerphone: SpeakerphoneState::default(),
            names,
            open: true,
            refused: None,
            changes,
            events,
        };
        active.report_speakerphone(available);
        active
    }

    pub fn uses(&self, choice: &AudioChoice) -> bool {
        self.open && self.wanted == *choice
    }

    pub fn speakerphone(&self) -> bool {
        self.speakerphone
    }

    /// Gives the hub other devices. When they cannot be opened, the calls go on with the ones they
    /// had.
    pub async fn switch(&mut self, finder: &DeviceFinder, choice: AudioChoice) -> SipResult<()> {
        let available = finder.can_speakerphone(&choice).await;
        let speakerphone = self.speakerphone && available;
        match self.replacement(finder, &choice, speakerphone).await {
            Ok(devices) => {
                self.wanted = choice;
                self.speakerphone = speakerphone;
                self.refused = None;
                self.install(devices);
                self.report_speakerphone(available);
                self.report_audio_devices();
                Ok(())
            }
            Err(err) => {
                self.restore(finder).await;
                Err(err)
            }
        }
    }

    /// Routes call audio to the loudspeaker (`true`) or back to the normal device/headset (`false`).
    pub async fn set_speakerphone(&mut self, finder: &DeviceFinder, on: bool) {
        let available = finder.can_speakerphone(&self.wanted).await;
        let wanted = on && available;
        if wanted == self.speakerphone && self.open {
            self.report_speakerphone(available);
            return;
        }
        let choice = self.wanted.clone();
        match self.replacement(finder, &choice, wanted).await {
            Ok(devices) => {
                self.speakerphone = wanted;
                self.refused = None;
                self.install(devices);
                self.report_audio_devices();
            }
            Err(err) => {
                tracing::warn!(%err, wanted, "cannot switch speakerphone audio devices");
                self.restore(finder).await;
                self.report_speakerphone_failed(&err);
            }
        }
        self.report_speakerphone(available);
    }

    /// Goes to the default devices when the wanted ones are gone, and back when they are there. A
    /// call on the loudspeaker leaves it when there is no other way for the sound any more, or when
    /// the system itself has taken the sound elsewhere.
    pub async fn follow(&mut self, finder: &DeviceFinder, lost: bool) {
        let available = finder.can_speakerphone(&self.wanted).await;
        let left_loudspeaker =
            self.speakerphone && !(available && finder.keeps_loudspeaker().await);
        if left_loudspeaker {
            self.speakerphone = false;
        }
        self.report_speakerphone(available);
        let connected = finder.connected(&self.wanted, self.speakerphone).await;
        let nothing_new = connected.as_ref().is_none_or(|connected| {
            *connected == self.names || self.refused.as_ref() == Some(connected)
        });
        if !lost && !left_loudspeaker && self.open && nothing_new {
            return;
        }
        let was_open = self.open;
        match self.reopened(finder, available).await {
            Ok(devices) => {
                let DeviceNames {
                    microphone,
                    speaker,
                } = &devices.names;
                tracing::info!(microphone, speaker, "the audio devices changed");
                self.refused = connected.filter(|connected| *connected != devices.names);
                self.install(devices);
                self.report_audio_devices();
            }
            Err(err) if was_open => {
                tracing::warn!(%err, "no audio devices; the calls are in silence until there are");
            }
            Err(err) => tracing::debug!(%err, "still no audio devices"),
        }
    }

    /// The devices to use now. A loudspeaker that does not open must not leave the calls in silence.
    async fn reopened(&mut self, finder: &DeviceFinder, available: bool) -> SipResult<Devices> {
        let choice = self.wanted.clone();
        let opened = self.replacement(finder, &choice, self.speakerphone).await;
        match opened {
            Err(err) if self.speakerphone => {
                tracing::warn!(%err, "the loudspeaker does not open any more");
                self.speakerphone = false;
                self.report_speakerphone(available);
                self.report_speakerphone_failed(&err);
                self.replacement(finder, &choice, false).await
            }
            opened => opened,
        }
    }

    /// Gives the calls back the devices they had, after others did not open.
    async fn restore(&mut self, finder: &DeviceFinder) {
        if self.open {
            return;
        }
        match finder.open(&self.wanted, self.speakerphone).await {
            Ok(devices) => self.install(devices),
            Err(err) => tracing::error!(%err, "the last audio devices do not open"),
        }
    }

    /// Opens devices next to the current ones, so that the sound does not stop. A system that does
    /// not allow this gets the current ones closed first.
    async fn replacement(
        &mut self,
        finder: &DeviceFinder,
        choice: &AudioChoice,
        speakerphone: bool,
    ) -> SipResult<Devices> {
        let refused = match finder.open(choice, speakerphone).await {
            Ok(devices) => return Ok(devices),
            Err(err) => err,
        };
        if !self.open {
            return Err(refused);
        }
        tracing::info!(%refused, "audio devices do not open next to the current ones");
        self.release().await;
        finder.open(choice, speakerphone).await
    }

    fn install(&mut self, devices: Devices) {
        let microphone_changed = self.names.microphone != devices.names.microphone;
        self.names = devices.names.clone();
        self.open = true;
        let replace = DeviceChange::Replace {
            devices,
            microphone_changed,
            loudspeaker: self.speakerphone,
        };
        if self.changes.send(replace).is_err() {
            tracing::debug!("the audio hub ended before it got its new devices");
        }
    }

    async fn release(&mut self) {
        self.open = false;
        let (tx, rx) = oneshot::channel();
        // A hub that is gone has closed its devices.
        if self.changes.send(DeviceChange::Release(tx)).is_err() {
            return;
        }
        let Ok(streams) = rx.await else { return };
        if timeout(CLOSE_WAIT, streams.close()).await.is_err() {
            tracing::warn!("the audio devices take long to close");
        }
    }

    fn report_speakerphone(&mut self, available: bool) {
        let state = SpeakerphoneState {
            active: self.speakerphone && available,
            available,
        };
        if state == self.reported_speakerphone {
            return;
        }
        self.reported_speakerphone = state;
        self.tell(SipEvent::Speakerphone(state));
    }

    fn report_speakerphone_failed(&self, err: &SipError) {
        self.tell(SipEvent::SpeakerphoneFailed {
            reason: err.to_string(),
        });
    }

    fn report_audio_devices(&self) {
        self.tell(SipEvent::AudioDevices(Some(self.names.clone())));
    }

    fn tell(&self, event: SipEvent) {
        if self.events.send(event).is_err() {
            tracing::debug!("SIP event receiver is closed");
        }
    }
}

impl Drop for ActiveDevices {
    fn drop(&mut self) {
        self.speakerphone = false;
        self.report_speakerphone(false);
    }
}

/// Finds and opens the devices of the system, and remembers which headset was connected last.
#[derive(Clone)]
pub(super) struct DeviceFinder {
    backend: AudioBackend,
    arrivals: Arrivals,
}

impl DeviceFinder {
    pub fn new(backend: AudioBackend) -> Self {
        Self {
            backend,
            arrivals: Arrivals::default(),
        }
    }

    /// Opens the wanted devices. A headset that is only preferred must not cost anybody a call: if
    /// it does not open, the one connected before it is used, and then the other devices.
    pub async fn open(&self, choice: &AudioChoice, speakerphone: bool) -> SipResult<Devices> {
        let (finder, choice) = (self.clone(), choice.clone());
        tokio::task::spawn_blocking(move || finder.open_first(choice, speakerphone))
            .await
            .map_err(|e| SipError::Audio(e.to_string()))?
    }

    fn open_first(&self, mut choice: AudioChoice, speakerphone: bool) -> SipResult<Devices> {
        let mut refused = 0;
        loop {
            match self
                .backend
                .open(HUB_RATE, HUB_FRAME, &choice, speakerphone, &self.arrivals)
            {
                Err(err) if !speakerphone && choice.prefer_headset => {
                    tracing::info!(%err, "the preferred headset does not open; trying the next one");
                    self.arrivals.pass_over();
                    refused += 1;
                    choice.prefer_headset = refused < self.arrivals.count();
                }
                opened => return opened,
            }
        }
    }

    /// The devices that would be opened now.
    pub async fn connected(&self, choice: &AudioChoice, speakerphone: bool) -> Option<DeviceNames> {
        let (finder, choice) = (self.clone(), choice.clone());
        let look = move || {
            finder
                .backend
                .names(&choice, speakerphone, &finder.arrivals)
        };
        tokio::task::spawn_blocking(look).await.ok()?
    }

    /// Whether a call that was taken to the loudspeaker is still there.
    pub async fn keeps_loudspeaker(&self) -> bool {
        let backend = self.backend;
        tokio::task::spawn_blocking(move || backend.keeps_loudspeaker())
            .await
            .unwrap_or(true)
    }

    /// Whether toggling speakerphone would change the active audio output route.
    pub async fn can_speakerphone(&self, choice: &AudioChoice) -> bool {
        let (finder, choice) = (self.clone(), choice.clone());
        tokio::task::spawn_blocking(move || {
            finder.backend.can_speakerphone(&choice, &finder.arrivals)
        })
        .await
        .unwrap_or(false)
    }
}

/// Knows when to look after the devices while the hub runs. The look itself is done on another task,
/// because the hub has a frame to deliver every 20 ms.
#[derive(Default)]
pub(super) struct DeviceWatch {
    frames: u32,
    work: Option<JoinHandle<()>>,
}

impl DeviceWatch {
    /// Starts `look` when it is time and the last one has ended. It is told whether a device is lost.
    pub fn frame_done<F>(&mut self, lost: &Lost, look: impl FnOnce(bool) -> F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        self.frames += 1;
        let lost = lost.is_reported();
        let wait = if lost { RETRY_FRAMES } else { LOOK_FRAMES };
        if self.frames < wait || self.work.as_ref().is_some_and(|work| !work.is_finished()) {
            return;
        }
        self.frames = 0;
        self.work = Some(tokio::spawn(look(lost)));
    }
}

#[cfg(test)]
mod tests;
