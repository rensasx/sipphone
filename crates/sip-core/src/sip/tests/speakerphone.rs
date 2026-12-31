//! `SipCommand::SetSpeakerphone` during a call, from the command to what the shell is told.

use tokio::sync::mpsc::UnboundedReceiver;

use super::fakes::uas::{Answer, Uas, audio, line_for, next_call};
use super::gaps::client_with_audio;
use super::{Commands, SipClient, WAIT};
use crate::error::SipError;
use crate::media::audio::device::Devices;
use crate::{
    AudioBackend, AudioChoice, CallEnd, CallEvent, DeviceNames, SipCommand, SipEvent,
    SpeakerphoneState,
};

const LOUDSPEAKER: &str = "Loudspeaker";
const HEADSET: &str = "Headset";
/// As the loudspeaker of the user: it is there, but does not open.
const BROKEN: &str = "Broken";

fn names(choice: &AudioChoice, speakerphone: bool) -> DeviceNames {
    let loudspeaker = choice.loudspeaker.as_deref().unwrap_or(LOUDSPEAKER);
    let name = if speakerphone { loudspeaker } else { HEADSET };
    DeviceNames {
        microphone: name.to_owned(),
        speaker: name.to_owned(),
    }
}

/// An answered call in a headset, whose user has chosen this loudspeaker.
async fn call_in_a_headset(
    loudspeaker: Option<&str>,
) -> (Uas, SipClient, UnboundedReceiver<SipEvent>, u64) {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client_with_audio(AudioBackend::Stub {
        open: |choice, speakerphone, _| {
            let names = names(choice, speakerphone);
            if names.speaker == BROKEN {
                return Err(SipError::Audio(String::from("the device is busy")));
            }
            Ok(Devices {
                names,
                ..Devices::silent()
            })
        },
        names: |choice, speakerphone, _| Some(names(choice, speakerphone)),
        keeps_loudspeaker: || true,
    });
    let audio = AudioChoice {
        loudspeaker: loudspeaker.map(str::to_owned),
        ..audio()
    };
    let id = engine.dial(&line_for(&uas), "200", audio).expect("queued");
    let is_ready = |event: &SipEvent| *event == speakerphone(false);
    told(&mut events, is_ready).await;
    (uas, engine, events, id)
}

fn speakerphone(active: bool) -> SipEvent {
    SipEvent::Speakerphone(SpeakerphoneState {
        active,
        available: true,
    })
}

async fn told(
    events: &mut UnboundedReceiver<SipEvent>,
    is_it: impl Fn(&SipEvent) -> bool,
) -> SipEvent {
    let event = async {
        loop {
            let event = events.recv().await.expect("the engine runs");
            if is_it(&event) {
                return event;
            }
        }
    };
    tokio::time::timeout(WAIT, event).await.expect("in time")
}

#[tokio::test]
async fn the_command_takes_the_call_to_the_loudspeaker_and_back() {
    let (_uas, engine, mut events, _) = call_in_a_headset(None).await;
    for (on, device) in [(true, LOUDSPEAKER), (false, HEADSET)] {
        engine
            .send(SipCommand::SetSpeakerphone { on })
            .expect("queued");
        let is_it = |event: &SipEvent| matches!(event, SipEvent::AudioDevices(Some(now)) if now.speaker == device);
        told(&mut events, is_it).await;
        told(&mut events, |event| *event == speakerphone(on)).await;
    }
}

#[tokio::test]
async fn a_loudspeaker_that_does_not_open_is_reported_and_the_call_goes_on() {
    let (_uas, mut engine, mut events, id) = call_in_a_headset(Some(BROKEN)).await;
    engine
        .send(SipCommand::SetSpeakerphone { on: true })
        .expect("queued");
    let is_failure = |event: &SipEvent| matches!(event, SipEvent::SpeakerphoneFailed { .. });
    let failure = told(&mut events, is_failure).await;
    assert!(
        matches!(&failure, SipEvent::SpeakerphoneFailed { reason } if reason.contains("busy")),
        "{failure:?}"
    );
    engine.hangup(id).expect("queued");
    while next_call(&mut events).await.1 != CallEvent::Ended(CallEnd::LocalHangup) {}
}
