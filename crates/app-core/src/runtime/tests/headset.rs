use super::super::AppCore;
use crate::{AppAction, HeadsetSignal};

#[test]
fn unknown_signals_of_a_headset_are_kept_unless_that_is_switched_off() {
    let (mut core, _) = AppCore::new(None);
    let signal = HeadsetSignal {
        headset: String::from("Headset"),
        vendor: 1,
        product: 2,
        report: vec![3],
        descriptor: None,
    };
    assert_eq!(
        core.handle(AppAction::HeadsetSignal(signal.clone())).len(),
        1
    );
    core.state.audio_codecs.log_headset_signals = false;
    assert!(core.handle(AppAction::HeadsetSignal(signal)).is_empty());
}
