//! Something a USB headset sent that the shell does not understand.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadsetSignal {
    /// The name the headset gives itself.
    pub headset: String,
    pub vendor: u16,
    pub product: u16,
    pub report: Vec<u8>,
    /// What the headset says about its reports; comes with the first signal only.
    pub descriptor: Option<Vec<u8>>,
}
