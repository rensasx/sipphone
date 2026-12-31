//! The sound of the calls: the hub they share, the devices of the OS, what is done to the sound, the
//! codecs, resampling and tones.

pub mod codec;
pub mod device;
mod devices;
mod frame;
pub mod hub;
mod microphone;
pub mod party;
mod processing;
pub mod resample;
pub mod tones;
#[cfg(test)]
mod voice;
