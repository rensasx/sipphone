//! A call is taken to the loudspeaker and back, by the user or because the devices change.

use super::*;
use crate::SpeakerphoneState;

type Reported = mpsc::UnboundedReceiver<SipEvent>;

const IN_THE_HEADSET: SpeakerphoneState = SpeakerphoneState {
    active: false,
    available: true,
};
const ALOUD: SpeakerphoneState = SpeakerphoneState {
    active: true,
    available: true,
};

/// The next event that is about the loudspeaker.
async fn next(reported: &mut Reported) -> SipEvent {
    let event = async {
        loop {
            let event = reported.recv().await.expect("the hub is there");
            if matches!(
                event,
                SipEvent::Speakerphone(_) | SipEvent::SpeakerphoneFailed { .. }
            ) {
                return event;
            }
        }
    };
    timeout(SOON, event).await.expect("in time")
}

async fn expect(reported: &mut Reported, state: SpeakerphoneState) {
    assert_eq!(next(reported).await, SipEvent::Speakerphone(state));
}

async fn expect_failure(reported: &mut Reported) {
    let event = next(reported).await;
    assert!(
        matches!(&event, SipEvent::SpeakerphoneFailed { reason } if reason.contains("busy")),
        "{event:?}"
    );
}

/// A call in the headset, for which there is a loudspeaker.
macro_rules! call_in_the_headset {
    () => {{
        let (machine, hub, mut reported) = reporting_machine!(BUILT_IN, HEADSET);
        let mut call = attached_with(&hub, BUILT_IN, true).await.expect("attach");
        hears_the_microphone(&mut call).await;
        expect(&mut reported, IN_THE_HEADSET).await;
        (machine, hub, reported, call)
    }};
}

#[tokio::test]
async fn a_call_goes_to_the_loudspeaker_and_back_and_the_next_one_starts_in_the_headset() {
    let (machine, hub, mut reported, mut call) = call_in_the_headset!();
    hub.set_speakerphone(true);
    expect(&mut reported, ALOUD).await;
    opened(machine, &[HEADSET, BUILT_IN]).await;
    hears_the_microphone(&mut call).await;

    hub.set_speakerphone(false);
    expect(&mut reported, IN_THE_HEADSET).await;
    opened(machine, &[HEADSET, BUILT_IN, HEADSET]).await;

    hub.set_speakerphone(true);
    expect(&mut reported, ALOUD).await;
    drop(call);
    expect(&mut reported, SpeakerphoneState::default()).await;
    closed(machine).await;
    let _call = attached_with(&hub, BUILT_IN, true).await.expect("attach");
    expect(&mut reported, IN_THE_HEADSET).await;
}

#[tokio::test]
async fn without_a_headset_there_is_nothing_to_switch() {
    let (machine, hub, mut reported) = reporting_machine!(BUILT_IN);
    let mut call = attached(&hub, BUILT_IN).await.expect("attach");
    hub.set_speakerphone(true);
    // Longer than between two looks at the devices.
    for _ in 0..LOOK_FRAMES + RETRY_FRAMES {
        call.mic.recv().await.expect("a frame");
    }
    while let Ok(event) = reported.try_recv() {
        assert!(!matches!(event, SipEvent::Speakerphone(_)), "{event:?}");
    }
    opened(machine, &[BUILT_IN]).await;
}

#[tokio::test]
async fn a_loudspeaker_that_does_not_open_is_reported_and_the_call_stays_in_the_headset() {
    let (machine, hub, mut reported, mut call) = call_in_the_headset!();
    with(machine, |system| system.broken.push(BUILT_IN));
    hub.set_speakerphone(true);
    expect_failure(&mut reported).await;
    // At once, and not at the next look at the devices.
    let opened = with(machine, |system| system.opened.clone());
    assert_eq!(opened, [HEADSET, HEADSET]);
    hears_the_microphone(&mut call).await;

    // The user may try again.
    with(machine, |system| system.broken.clear());
    hub.set_speakerphone(true);
    expect(&mut reported, ALOUD).await;
}

#[tokio::test]
async fn an_unplugged_headset_ends_the_choice_of_the_loudspeaker() {
    let (machine, hub, mut reported, mut call) = call_in_the_headset!();
    hub.set_speakerphone(true);
    expect(&mut reported, ALOUD).await;

    with(machine, |system| system.connected = vec![BUILT_IN]);
    expect(&mut reported, SpeakerphoneState::default()).await;
    opened(machine, &[HEADSET, BUILT_IN, BUILT_IN]).await;
    hears_the_microphone(&mut call).await;

    // Plugged in again, it is used again.
    with(machine, |system| system.connected.push(HEADSET));
    expect(&mut reported, IN_THE_HEADSET).await;
    opened(machine, &[HEADSET, BUILT_IN, BUILT_IN, HEADSET]).await;
    hears_the_microphone(&mut call).await;
}

#[tokio::test]
async fn a_call_that_the_system_moved_to_a_headset_is_not_shown_on_the_loudspeaker() {
    let (machine, hub, mut reported, mut call) = call_in_the_headset!();
    hub.set_speakerphone(true);
    expect(&mut reported, ALOUD).await;

    with(machine, |system| system.moved = true);
    expect(&mut reported, IN_THE_HEADSET).await;
    opened(machine, &[HEADSET, BUILT_IN, HEADSET]).await;
    hears_the_microphone(&mut call).await;
}

#[tokio::test]
async fn a_loudspeaker_that_stops_working_gives_the_call_back_to_the_headset() {
    let (machine, hub, mut reported, mut call) = call_in_the_headset!();
    hub.set_speakerphone(true);
    expect(&mut reported, ALOUD).await;

    with(machine, |system| {
        system.broken.push(BUILT_IN);
        system.lost.report();
    });
    expect(&mut reported, IN_THE_HEADSET).await;
    expect_failure(&mut reported).await;
    opened(machine, &[HEADSET, BUILT_IN, HEADSET]).await;
    hears_the_microphone(&mut call).await;
}

#[tokio::test]
async fn other_devices_chosen_during_the_call_leave_it_on_the_loudspeaker() {
    let (machine, hub, mut reported, _call) = call_in_the_headset!();
    hub.set_speakerphone(true);
    expect(&mut reported, ALOUD).await;
    let mut call = attached_with(&hub, HEADSET, true).await.expect("switch");
    hears_the_microphone(&mut call).await;
    opened(machine, &[HEADSET, BUILT_IN, BUILT_IN]).await;
    hub.set_speakerphone(false);
    expect(&mut reported, IN_THE_HEADSET).await;
}

#[tokio::test]
async fn the_hub_is_told_when_its_sound_is_heard_in_the_room() {
    let backend = AudioBackend::Stub {
        open: |_, _, _| Ok(Devices::silent()),
        names: |_, speakerphone, _| {
            Some(DeviceNames {
                microphone: String::from("Microphone"),
                speaker: speakerphone.to_string(),
            })
        },
        keeps_loudspeaker: || true,
    };
    let finder = DeviceFinder::new(backend);
    let (changes, mut told) = mpsc::unbounded_channel();
    let events = mpsc::unbounded_channel().0;
    let (choice, names) = (AudioChoice::default(), DeviceNames::default());
    let mut active = ActiveDevices::new(choice, true, names, changes, events);
    for on in [true, false] {
        active.set_speakerphone(&finder, on).await;
        let change = told.recv().await.expect("a change");
        assert!(matches!(change, DeviceChange::Replace { loudspeaker, .. } if loudspeaker == on));
    }
}
