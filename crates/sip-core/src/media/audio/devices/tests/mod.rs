//! The devices of running calls change.

use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex as Shared};

use super::super::hub::AudioHub;
use super::*;
use crate::media::rtp::PTIME_MS;

mod speakerphone;

const HEADSET: &str = "Headset";
const BUILT_IN: &str = "Built-in";
/// A device that is there but does not open.
const BROKEN: &str = "Broken";
/// More than any step of these tests needs.
const SOON: Duration = Duration::from_secs(8);

/// The sound devices of a system that opens only one pair at a time, and closes it slowly.
struct System {
    connected: Vec<&'static str>,
    /// Those that are there but do not open.
    broken: Vec<&'static str>,
    /// The system itself has moved the sound from the loudspeaker to a headset, as phones do.
    moved: bool,
    in_use: bool,
    /// Everything that was opened, in order.
    opened: Vec<String>,
    lost: Lost,
}

type Machine = Shared<Option<System>>;

fn plug_in(machine: &Machine, connected: &[&'static str]) {
    *machine.lock().expect("lock") = Some(System {
        connected: connected.to_vec(),
        broken: vec![BROKEN],
        moved: false,
        in_use: false,
        opened: Vec::new(),
        lost: Lost::default(),
    });
}

fn with<T>(machine: &Machine, act: impl FnOnce(&mut System) -> T) -> T {
    act(machine.lock().expect("lock").as_mut().expect("plugged in"))
}

/// The device to use, as the real backend finds it: everything but the built-in one is a headset.
fn found(
    machine: &Machine,
    choice: &AudioChoice,
    speakerphone: bool,
    arrivals: &Arrivals,
) -> Option<DeviceNames> {
    let name = with(machine, |system| {
        let connected = || system.connected.iter();
        if speakerphone {
            return connected()
                .find(|name| **name == BUILT_IN)
                .or(system.connected.first())
                .copied();
        }
        let headsets = connected().filter(|name| choice.prefer_headset && **name != BUILT_IN);
        let headsets: Vec<String> = headsets.map(|&name| name.to_owned()).collect();
        let latest = arrivals.first(&headsets, None, choice.switch_to_new_headset);
        let headset = connected().find(|name| latest.as_deref() == Some(**name));
        let wanted = headset.or_else(|| connected().find(|name| **name == choice.microphone));
        wanted.or(system.connected.first()).copied()
    })?;
    Some(DeviceNames {
        microphone: name.to_owned(),
        speaker: name.to_owned(),
    })
}

fn open_one(
    machine: &'static Machine,
    choice: &AudioChoice,
    speakerphone: bool,
    arrivals: &Arrivals,
) -> SipResult<Devices> {
    let opens = |names: &DeviceNames| {
        with(machine, |system| {
            !system.broken.contains(&names.speaker.as_str())
        })
    };
    let names = found(machine, choice, speakerphone, arrivals).filter(opens);
    let free = with(machine, |system| {
        !std::mem::replace(&mut system.in_use, true)
    });
    let (Some(names), true) = (names, free) else {
        if free {
            with(machine, |system| system.in_use = false);
        }
        std::thread::sleep(Duration::from_millis(40));
        return Err(SipError::Audio(String::from("the device is busy")));
    };
    let lost = Lost::default();
    with(machine, |system| {
        system.opened.push(names.microphone.clone());
        system.lost = lost.clone();
    });
    let (mic_tx, mic) = mpsc::channel(4);
    let (speaker, spk_rx) = mpsc::channel::<Vec<i16>>(4);
    let (stop, stop_rx) = std::sync::mpsc::channel::<()>();
    let gone = lost.clone();
    std::thread::spawn(move || {
        let frame = Duration::from_millis(u64::from(PTIME_MS));
        while stop_rx.recv_timeout(frame) != Err(RecvTimeoutError::Disconnected) {
            if !gone.is_reported() {
                mic_tx.try_send(vec![1_000; HUB_FRAME]).ok();
            }
        }
        std::thread::sleep(Duration::from_millis(50));
        with(machine, |system| system.in_use = false);
        drop((mic_tx, spk_rx));
    });
    Ok(Devices {
        streams: AudioStreams { mic, speaker, stop },
        names,
        lost,
    })
}

/// A machine of its own for each test, the hub that uses it, and what the hub reports.
macro_rules! reporting_machine {
    ($($connected:expr),*) => {{
        static MACHINE: Machine = Shared::new(None);
        plug_in(&MACHINE, &[$($connected),*]);
        let backend = AudioBackend::Stub {
            open: |choice, speakerphone, arrivals| open_one(&MACHINE, choice, speakerphone, arrivals),
            names: |choice, speakerphone, arrivals| found(&MACHINE, choice, speakerphone, arrivals),
            keeps_loudspeaker: || with(&MACHINE, |system| !system.moved),
        };
        let (events, reported) = mpsc::unbounded_channel();
        (&MACHINE, AudioHub::new(backend, events), reported)
    }};
}
use reporting_machine;

macro_rules! machine {
    ($($connected:expr),*) => {{
        let (machine, hub, _) = reporting_machine!($($connected),*);
        (machine, hub)
    }};
}

async fn attached(hub: &AudioHub, microphone: &str) -> SipResult<AudioStreams> {
    attached_with(hub, microphone, false).await
}

async fn attached_with(
    hub: &AudioHub,
    microphone: &str,
    prefer_headset: bool,
) -> SipResult<AudioStreams> {
    let choice = AudioChoice {
        microphone: microphone.to_owned(),
        prefer_headset,
        switch_to_new_headset: true,
        ..AudioChoice::default()
    };
    let attach = hub.attach(HUB_RATE, HUB_FRAME, &choice, Arc::default());
    timeout(SOON, attach).await.expect("in time")
}

/// Waits until the call gets the sound of an open microphone.
async fn hears_the_microphone(call: &mut AudioStreams) {
    while call.mic.try_recv().is_ok() {}
    let heard = async { while call.mic.recv().await.expect("a frame")[0] == 0 {} };
    timeout(SOON, heard).await.expect("the microphone is open");
}

/// Waits until the machine has opened these devices, in this order.
async fn opened(machine: &Machine, expected: &[&str]) {
    let all = async {
        while with(machine, |system| system.opened != expected) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let in_time = timeout(SOON, all).await.is_ok();
    let opened = with(machine, |system| system.opened.clone());
    assert!(in_time, "{opened:?} instead of {expected:?}");
}

/// Waits until no device is open.
async fn closed(machine: &Machine) {
    let all = async {
        while with(machine, |system| system.in_use) {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    timeout(SOON, all).await.expect("the devices are closed");
}

#[tokio::test]
async fn devices_that_do_not_open_next_to_the_current_ones_open_after_them() {
    let (machine, hub) = machine!(BUILT_IN, HEADSET);
    let mut call = attached(&hub, BUILT_IN).await.expect("attach");
    hears_the_microphone(&mut call).await;
    let mut switched = attached(&hub, HEADSET).await.expect("switch");
    hears_the_microphone(&mut switched).await;
    opened(machine, &[BUILT_IN, HEADSET]).await;
}

#[tokio::test]
async fn devices_that_do_not_open_at_all_leave_the_call_with_the_ones_it_had() {
    let (machine, hub) = machine!(BUILT_IN, BROKEN);
    let mut call = attached(&hub, BUILT_IN).await.expect("attach");
    hears_the_microphone(&mut call).await;
    assert!(attached(&hub, BROKEN).await.is_err());
    opened(machine, &[BUILT_IN, BUILT_IN]).await;
    hears_the_microphone(&mut call).await;
}

#[tokio::test]
async fn a_switch_whose_call_ended_is_still_finished() {
    let (machine, hub) = machine!(BUILT_IN, HEADSET);
    let mut call = attached(&hub, BUILT_IN).await.expect("attach");
    hears_the_microphone(&mut call).await;
    // Given up while the current devices are closing.
    let given_up = timeout(Duration::from_millis(60), attached(&hub, HEADSET)).await;
    assert!(given_up.is_err(), "too late to give up");
    opened(machine, &[BUILT_IN, HEADSET]).await;
    hears_the_microphone(&mut call).await;
}

#[tokio::test]
async fn devices_can_change_right_after_the_last_call_ended() {
    let (_machine, hub) = machine!(BUILT_IN, HEADSET);
    drop(attached(&hub, BUILT_IN).await.expect("attach"));
    let mut call = attached(&hub, HEADSET).await.expect("the next call");
    hears_the_microphone(&mut call).await;
}

#[tokio::test]
async fn a_call_leaves_an_unplugged_headset_and_returns_to_it() {
    let (machine, hub) = machine!(BUILT_IN, HEADSET);
    let mut call = attached(&hub, HEADSET).await.expect("attach");
    hears_the_microphone(&mut call).await;

    with(machine, |system| {
        system.connected = vec![BUILT_IN];
        system.lost.report();
    });
    opened(machine, &[HEADSET, BUILT_IN]).await;
    hears_the_microphone(&mut call).await;

    with(machine, |system| system.connected = vec![BUILT_IN, HEADSET]);
    opened(machine, &[HEADSET, BUILT_IN, HEADSET]).await;
    hears_the_microphone(&mut call).await;
}

#[tokio::test]
async fn a_call_without_any_device_waits_in_silence_for_one() {
    let (machine, hub) = machine!(HEADSET);
    let mut call = attached(&hub, HEADSET).await.expect("attach");
    hears_the_microphone(&mut call).await;

    with(machine, |system| {
        system.connected.clear();
        system.lost.report();
    });
    closed(machine).await;

    with(machine, |system| system.connected.push(BUILT_IN));
    opened(machine, &[HEADSET, BUILT_IN]).await;
    hears_the_microphone(&mut call).await;
}

#[tokio::test]
async fn devices_that_stay_as_they_are_stay_open() {
    let (machine, hub) = machine!(BUILT_IN, HEADSET);
    let mut call = attached(&hub, HEADSET).await.expect("attach");
    // Plugged in during the call, but neither chosen nor preferred.
    with(machine, |system| system.connected.push("Another Headset"));
    // Longer than between two looks at the devices.
    for _ in 0..LOOK_FRAMES + RETRY_FRAMES {
        call.mic.recv().await.expect("a frame");
    }
    opened(machine, &[HEADSET]).await;
}

#[tokio::test]
async fn a_preferred_headset_takes_over_the_call_when_it_is_plugged_in() {
    let (machine, hub) = machine!(BUILT_IN);
    let mut call = attached_with(&hub, BUILT_IN, true).await.expect("attach");
    hears_the_microphone(&mut call).await;

    with(machine, |system| system.connected.push(HEADSET));
    opened(machine, &[BUILT_IN, HEADSET]).await;
    hears_the_microphone(&mut call).await;

    with(machine, |system| {
        system.connected = vec![BUILT_IN];
        system.lost.report();
    });
    opened(machine, &[BUILT_IN, HEADSET, BUILT_IN]).await;
    hears_the_microphone(&mut call).await;
}

#[tokio::test]
async fn the_last_headset_takes_over_and_gives_back_to_the_one_before_it() {
    const SECOND: &str = "Second Headset";
    let (machine, hub) = machine!(BUILT_IN, HEADSET);
    let mut call = attached_with(&hub, BUILT_IN, true).await.expect("attach");
    hears_the_microphone(&mut call).await;

    // The system lists it before the one in use.
    with(machine, |system| {
        system.connected = vec![BUILT_IN, SECOND, HEADSET];
    });
    opened(machine, &[HEADSET, SECOND]).await;
    hears_the_microphone(&mut call).await;

    with(machine, |system| {
        system.connected = vec![BUILT_IN, HEADSET];
        system.lost.report();
    });
    opened(machine, &[HEADSET, SECOND, HEADSET]).await;
    hears_the_microphone(&mut call).await;
}

#[tokio::test]
async fn a_second_headset_that_does_not_open_leaves_the_call_on_the_first() {
    let (machine, hub) = machine!(BUILT_IN, HEADSET);
    let mut call = attached_with(&hub, BUILT_IN, true).await.expect("attach");
    with(machine, |system| system.connected.push(BROKEN));
    for _ in 0..3 * LOOK_FRAMES {
        call.mic.recv().await.expect("a frame");
    }
    opened(machine, &[HEADSET, HEADSET]).await;
    hears_the_microphone(&mut call).await;
}

#[tokio::test]
async fn a_preferred_headset_that_does_not_open_costs_nobody_the_call() {
    let (machine, hub) = machine!(BUILT_IN, BROKEN);
    let mut call = attached_with(&hub, BUILT_IN, true).await.expect("attach");
    // It is tried once more, and then left alone: every try interrupts the sound.
    for _ in 0..3 * LOOK_FRAMES {
        call.mic.recv().await.expect("a frame");
    }
    opened(machine, &[BUILT_IN, BUILT_IN]).await;
    hears_the_microphone(&mut call).await;
}

#[tokio::test]
async fn the_shell_learns_which_devices_calls_use() {
    let (machine, hub, mut reported) = reporting_machine!(BUILT_IN, HEADSET);
    for (prefer_headset, expected) in [(false, BUILT_IN), (true, HEADSET)] {
        hub.report_devices(AudioChoice {
            prefer_headset,
            ..AudioChoice::default()
        });
        let event = timeout(SOON, reported.recv()).await.expect("in time");
        let Some(crate::SipEvent::AudioDevices(Some(names))) = event else {
            panic!("{event:?}");
        };
        assert_eq!(names.speaker, expected);
    }
    assert!(with(machine, |system| system.opened.is_empty()));
}

#[tokio::test]
async fn a_look_at_the_devices_waits_for_the_last_one_and_comes_sooner_when_one_is_lost() {
    let mut watch = DeviceWatch::default();
    let looks = std::cell::Cell::new(0);
    let mut frames = |lost: &Lost, count: u32, ends: bool| {
        for _ in 0..count {
            watch.frame_done(lost, |_| {
                looks.set(looks.get() + 1);
                async move {
                    if !ends {
                        std::future::pending::<()>().await;
                    }
                }
            });
        }
        looks.take()
    };
    let there = Lost::default();
    assert_eq!(frames(&there, LOOK_FRAMES - 1, true), 0);
    assert_eq!(frames(&there, 1, true), 1);
    tokio::time::sleep(Duration::from_millis(20)).await;
    let gone = Lost::default();
    gone.report();
    assert_eq!(frames(&gone, RETRY_FRAMES, false), 1);
    assert_eq!(
        frames(&gone, 3 * LOOK_FRAMES, false),
        0,
        "one is still busy"
    );
}
