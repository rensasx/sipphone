//! Mobile OSes have no USB headsets to look after.

use app_core::HeadsetSignal;

use super::{HeadsetButton, HeadsetLights};
use crate::error::ShellResult;

pub struct Headset;

impl Headset {
    pub fn start() -> ShellResult<Self> {
        Ok(Self)
    }

    pub fn show(&mut self, _lights: Option<HeadsetLights>) {}

    pub fn report_unknown(&mut self, _on: bool) {}

    pub fn take_unknown(&self) -> Option<HeadsetSignal> {
        None
    }

    pub fn take_button(&self) -> Option<HeadsetButton> {
        None
    }

    pub fn stop(&self) -> impl Future<Output = ()> + Send + use<> {
        std::future::ready(())
    }
}
