//! Talks to the headset with `hidapi`, on a thread of its own. The thread sleeps while there is no
//! call: a button has nothing to do then.

use std::collections::HashSet;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError, channel};
use std::time::{Duration, Instant};

use app_core::HeadsetSignal;
use hidapi::{DeviceInfo, HidApi, HidDevice, HidResult, MAX_REPORT_DESCRIPTOR_SIZE};
use tokio::sync::oneshot;

use super::buttons::Buttons;
use super::descriptor::{Layout, TELEPHONY_PAGE};
use super::{HeadsetButton, HeadsetLights};
use crate::backend::wake::wake;
use crate::error::ShellResult;

/// How often a headset is looked for during a call that has none; `hidapi` does not report one that
/// is connected.
const LOOK_INTERVAL: Duration = Duration::from_secs(2);
/// How long to wait for a button before looking whether the lights change.
const BUTTON_WAIT_MS: i32 = 50;
/// After a press the headset is told everything again, in case the phone did not do what the
/// headset already shows.
const REPEAT_DELAY: Duration = Duration::from_secs(1);
/// How long quitting waits for the lights to go out.
const STOP_WAIT: Duration = Duration::from_secs(1);
const MAX_REPORT_BYTES: usize = 1024;
/// How many different unknown reports of one headset are passed on; some count all the time.
const MAX_UNKNOWN: usize = 64;

enum Order {
    /// `None` while there is no call.
    Show(Option<HeadsetLights>),
    /// Whether to pass on the reports that are not understood.
    ReportUnknown(bool),
    Stop(oneshot::Sender<()>),
}

/// The headset as the app sees it: lights to show, and buttons to take after a `wake`.
pub struct Headset {
    orders: Sender<Order>,
    buttons: Receiver<HeadsetButton>,
    unknown: Receiver<HeadsetSignal>,
    shown: Option<HeadsetLights>,
    reports_unknown: bool,
}

impl Headset {
    pub fn start() -> ShellResult<Self> {
        let (orders, for_worker) = channel();
        let (pressed, buttons) = channel();
        let (not_understood, unknown) = channel();
        let worker = Worker {
            orders: for_worker,
            pressed,
            not_understood,
            reports_unknown: false,
            api: None,
            connected: None,
            lights: None,
            refused: false,
        };
        std::thread::Builder::new()
            .name(String::from("headset"))
            .spawn(move || worker.run())?;
        Ok(Self {
            orders,
            buttons,
            unknown,
            shown: None,
            reports_unknown: false,
        })
    }

    pub fn show(&mut self, lights: Option<HeadsetLights>) {
        if self.shown == lights {
            return;
        }
        self.shown = lights;
        if self.orders.send(Order::Show(lights)).is_err() {
            tracing::debug!("the headset is no longer looked after");
        }
    }

    pub fn report_unknown(&mut self, on: bool) {
        if self.reports_unknown == on {
            return;
        }
        self.reports_unknown = on;
        if self.orders.send(Order::ReportUnknown(on)).is_err() {
            tracing::debug!("the headset is no longer looked after");
        }
    }

    /// Something the headset sent that is none of its known buttons; the same only once.
    pub fn take_unknown(&self) -> Option<HeadsetSignal> {
        self.unknown.try_recv().ok()
    }

    pub fn take_button(&self) -> Option<HeadsetButton> {
        self.buttons.try_recv().ok()
    }

    /// Completes when the lights are out and the headset is left alone.
    pub fn stop(&self) -> impl Future<Output = ()> + Send + use<> {
        let (done, stopped) = oneshot::channel();
        let sent = self.orders.send(Order::Stop(done)).is_ok();
        async move {
            // An error of `stopped` means that the thread has ended already.
            if sent && tokio::time::timeout(STOP_WAIT, stopped).await.is_err() {
                tracing::warn!("the lights of the headset take long to go out");
            }
        }
    }
}

struct Worker {
    orders: Receiver<Order>,
    pressed: Sender<HeadsetButton>,
    not_understood: Sender<HeadsetSignal>,
    reports_unknown: bool,
    api: Option<HidApi>,
    connected: Option<Connected>,
    lights: Option<HeadsetLights>,
    /// The last look failed; the reason is logged only once.
    refused: bool,
}

impl Worker {
    fn run(mut self) {
        loop {
            match self.next_order() {
                Ok(Order::Show(lights)) => self.show(lights),
                Ok(Order::ReportUnknown(on)) => self.reports_unknown = on,
                Ok(Order::Stop(done)) => {
                    self.show(None);
                    if done.send(()).is_err() {
                        tracing::debug!("nobody waited for the lights of the headset");
                    }
                    return;
                }
                Err(RecvTimeoutError::Timeout) => self.look_after(),
                Err(RecvTimeoutError::Disconnected) => return self.show(None),
            }
        }
    }

    /// Sleeps until an order while there is no call. During one it waits only as long as there is
    /// nothing else to do.
    fn next_order(&self) -> Result<Order, RecvTimeoutError> {
        if self.lights.is_none() {
            return self.orders.recv().map_err(RecvTimeoutError::from);
        }
        if self.connected.is_none() {
            return self.orders.recv_timeout(LOOK_INTERVAL);
        }
        self.orders.try_recv().map_err(|err| match err {
            TryRecvError::Empty => RecvTimeoutError::Timeout,
            TryRecvError::Disconnected => RecvTimeoutError::Disconnected,
        })
    }

    fn show(&mut self, lights: Option<HeadsetLights>) {
        let call_begins = self.lights.is_none() && lights.is_some();
        self.lights = lights;
        if call_begins && let Some(headset) = &mut self.connected {
            // What was pressed before the call is no answer to it.
            if let Err(err) = headset.skip_reports() {
                self.lost(&err);
            }
        }
        if lights.is_some() && self.connected.is_none() {
            self.connect();
        } else if let Some(headset) = &mut self.connected {
            headset.show(lights.unwrap_or_default());
        }
    }

    /// One round during a call: a button, or a headset that was not there before.
    fn look_after(&mut self) {
        let Some(headset) = &mut self.connected else {
            return self.connect();
        };
        headset.repeat_lights();
        match headset.wait_for_report(BUTTON_WAIT_MS) {
            Ok(Some(report)) => {
                let button = headset.button(&report);
                let unknown = self
                    .reports_unknown
                    .then(|| headset.unknown(report))
                    .flatten();
                self.pass_on(button, unknown);
            }
            Ok(None) => {}
            Err(err) => self.lost(&err),
        }
    }

    fn pass_on(&self, button: Option<HeadsetButton>, unknown: Option<HeadsetSignal>) {
        if button.is_none() && unknown.is_none() {
            return;
        }
        let button = button.is_none_or(|button| self.pressed.send(button).is_ok());
        let unknown = unknown.is_none_or(|signal| self.not_understood.send(signal).is_ok());
        if !button || !unknown {
            tracing::debug!("nobody takes what the headset sends");
        }
        wake();
    }

    fn lost(&mut self, err: &hidapi::HidError) {
        tracing::info!(%err, "the headset is gone");
        self.connected = None;
    }

    fn connect(&mut self) {
        match self.find() {
            Ok(found) => {
                self.refused = false;
                self.connected = found;
                if let Some(headset) = &mut self.connected {
                    headset.show(self.lights.unwrap_or_default());
                }
            }
            Err(err) => {
                if !self.refused {
                    tracing::warn!(%err, "a headset is connected, but its buttons cannot be used");
                }
                self.refused = true;
            }
        }
    }

    /// The first headset that opens and has buttons. An error only when one is there but none can be
    /// used.
    fn find(&mut self) -> HidResult<Option<Connected>> {
        let api = match self.api.take() {
            Some(mut api) => {
                api.refresh_devices()?;
                self.api.insert(api)
            }
            None => self.api.insert(HidApi::new()?),
        };
        let mut refusal = None;
        for device in api.device_list() {
            if device.usage_page() != TELEPHONY_PAGE {
                continue;
            }
            match device
                .open_device(api)
                .and_then(|opened| Connected::new(device, opened))
            {
                Ok(headset) if headset.layout.has_buttons() => {
                    tracing::info!(name = headset.name, "using the buttons of the headset");
                    return Ok(Some(headset));
                }
                Ok(_) => {}
                Err(err) => refusal = Some(err),
            }
        }
        refusal.map_or(Ok(None), Err)
    }
}

struct Connected {
    device: HidDevice,
    layout: Layout,
    buttons: Buttons,
    name: String,
    ids: (u16, u16),
    descriptor: Vec<u8>,
    /// The unknown reports that were passed on.
    unknown: HashSet<Vec<u8>>,
    lights: Option<HeadsetLights>,
    /// The last reports it was sent.
    sent: Vec<Vec<u8>>,
    repeat_at: Option<Instant>,
}

impl Connected {
    fn new(info: &DeviceInfo, device: HidDevice) -> HidResult<Self> {
        let mut descriptor = [0; MAX_REPORT_DESCRIPTOR_SIZE];
        let length = device.get_report_descriptor(&mut descriptor)?;
        let descriptor = descriptor.get(..length).unwrap_or(&descriptor);
        Ok(Self {
            device,
            layout: Layout::parse(info.vendor_id(), descriptor),
            buttons: Buttons::default(),
            name: info.product_string().unwrap_or_default().to_owned(),
            ids: (info.vendor_id(), info.product_id()),
            descriptor: descriptor.to_vec(),
            unknown: HashSet::new(),
            lights: None,
            sent: Vec::new(),
            repeat_at: None,
        })
    }

    /// Sends the reports that changed. A light that does not work is not worth losing the buttons.
    fn show(&mut self, lights: HeadsetLights) {
        let hook_changes = self.lights.map(|shown| shown.off_hook) != Some(lights.off_hook);
        self.lights = Some(lights);
        if hook_changes {
            self.buttons.told(lights.off_hook, Instant::now());
        }
        let reports = self.layout.reports(lights);
        for report in reports.iter().filter(|report| !self.sent.contains(report)) {
            if let Err(err) = self.device.write(report) {
                tracing::warn!(%err, "a light of the headset could not be set");
            }
        }
        self.sent = reports;
    }

    fn repeat_lights(&mut self) {
        if self.repeat_at.is_some_and(|at| Instant::now() >= at) {
            self.repeat_at = None;
            self.sent.clear();
            if let Some(lights) = self.lights.take() {
                self.show(lights);
            }
        }
    }

    fn wait_for_report(&self, wait_ms: i32) -> HidResult<Option<Vec<u8>>> {
        let mut report = [0; MAX_REPORT_BYTES];
        let length = self.device.read_timeout(&mut report, wait_ms)?;
        Ok(report
            .get(..length)
            .filter(|report| !report.is_empty())
            .map(<[u8]>::to_vec))
    }

    fn button(&mut self, report: &[u8]) -> Option<HeadsetButton> {
        let now = Instant::now();
        let button = self.buttons.pressed(&self.layout, report, now);
        let is_shown = !matches!(
            button,
            None | Some(HeadsetButton::Louder | HeadsetButton::Quieter)
        );
        if is_shown {
            self.repeat_at = Some(now + REPEAT_DELAY);
        }
        button
    }

    /// The report, when it is not understood and was not passed on before.
    fn unknown(&mut self, report: Vec<u8>) -> Option<HeadsetSignal> {
        if !self.layout.has_unknown(&report) || self.unknown.len() >= MAX_UNKNOWN {
            return None;
        }
        let is_first = self.unknown.is_empty();
        self.unknown.insert(report.clone()).then(|| HeadsetSignal {
            headset: self.name.clone(),
            vendor: self.ids.0,
            product: self.ids.1,
            report,
            descriptor: is_first.then(|| self.descriptor.clone()),
        })
    }

    /// Takes over the states of the buttons without doing anything about them.
    fn skip_reports(&mut self) -> HidResult<()> {
        while let Some(report) = self.wait_for_report(0)? {
            self.buttons.pressed(&self.layout, &report, Instant::now());
        }
        Ok(())
    }
}
