//! The engine is the only source of what each call is doing: its reports against the wire.

use tokio::sync::mpsc::UnboundedReceiver;

use super::super::fakes::uas::{Answer, Uas, audio, line_for, next_call, registered};
use super::super::{Commands, LINE_ID, SipClient, WAIT, client, header, is_failed, wait_for};
use crate::sip::StopReport;
use crate::{CallEnd, CallEvent, CallsState, RegistrationState, SipCommand, SipEvent};

/// The next report of the calls that `wanted` accepts.
async fn state_where(
    events: &mut UnboundedReceiver<SipEvent>,
    wanted: impl Fn(&CallsState) -> bool,
) -> CallsState {
    tokio::time::timeout(WAIT, async {
        loop {
            if let SipEvent::Calls(state) = events.recv().await.expect("events open")
                && wanted(&state)
            {
                return state;
            }
        }
    })
    .await
    .expect("a report of the calls")
}

pub(in crate::sip::tests) async fn dial_answered(
    uas: &Uas,
    engine: &mut SipClient,
    events: &mut UnboundedReceiver<SipEvent>,
) -> u64 {
    let id = engine.dial(&line_for(uas), "200", audio()).expect("queued");
    while next_call(events).await != (id, CallEvent::Answered) {}
    id
}

pub(in crate::sip::tests) fn reinvites(uas: &Uas) -> Vec<String> {
    let mut requests = uas.requests("INVITE");
    requests.retain(|r| header(r, "To").is_some_and(|to| to.contains("tag=")));
    requests
}

/// The `o=` line's session id and version.
fn origin(message: &str) -> (String, u64) {
    let line = message.lines().find(|l| l.starts_with("o=")).expect("o=");
    let mut fields = line.split_whitespace().skip(1);
    let id = fields.next().expect("session id").to_owned();
    let version = fields.next().expect("version").parse().expect("number");
    (id, version)
}

#[tokio::test]
async fn hold_and_resume_keep_a_call_muted_and_one_sdp_session() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let id = dial_answered(&uas, &mut engine, &mut events).await;

    let mute = SipCommand::SetMute {
        call_id: id,
        muted: true,
    };
    engine.send(mute).expect("queued");
    for held in [true, false] {
        let hold = SipCommand::SetHold { call_id: id, held };
        engine.send(hold).expect("queued");
        let count = if held { 1 } else { 2 };
        uas.until("the far end is told", |u| reinvites(u).len() >= count)
            .await;
        let state = state_where(&mut events, |s| {
            s.get(id).is_some_and(|c| c.held == held && c.muted)
        })
        .await;
        assert_eq!(state.current, Some(id));
    }

    let (session, mut version) = origin(&uas.requests("INVITE")[0]);
    for offer in reinvites(&uas) {
        let (id, next) = origin(&offer);
        assert_eq!(id, session, "one SDP session per call");
        assert!(next > version, "every offer has a higher version");
        version = next;
    }
}

#[tokio::test]
async fn of_three_calls_the_last_used_one_resumes() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let _first = dial_answered(&uas, &mut engine, &mut events).await;
    let second = dial_answered(&uas, &mut engine, &mut events).await;
    let third = dial_answered(&uas, &mut engine, &mut events).await;

    engine.hangup(third).expect("queued");
    let state = state_where(&mut events, |s| s.get(third).is_none()).await;
    assert_eq!(state.current, Some(second));
    let talking: Vec<u64> = state
        .calls
        .iter()
        .filter(|c| !c.held)
        .map(|c| c.call_id)
        .collect();
    assert_eq!(talking, [second], "all the others stay on hold");
}

#[tokio::test]
async fn an_answer_no_call_can_run_on_is_followed_by_a_bye() {
    let uas = Uas::start(Answer::AcceptUnusable).await;
    let (mut engine, mut events) = client("");
    let id = engine
        .dial(&line_for(&uas), "200", audio())
        .expect("queued");
    uas.until("BYE", |u| !u.requests("BYE").is_empty()).await;
    loop {
        let (call_id, event) = next_call(&mut events).await;
        assert_eq!(call_id, id);
        match event {
            CallEvent::Ringing => {}
            CallEvent::Ended(CallEnd::Failed(_)) => break,
            other => panic!("unexpected {other:?}"),
        }
    }
}

#[tokio::test]
async fn hanging_up_right_after_dialing_ends_the_call() {
    let uas = Uas::start(Answer::RingForever).await;
    let (mut engine, mut events) = client("");
    let id = engine
        .dial(&line_for(&uas), "200", audio())
        .expect("queued");
    engine.hangup(id).expect("queued");
    while next_call(&mut events).await != (id, CallEvent::Ended(CallEnd::LocalHangup)) {}
}

#[tokio::test]
async fn shutdown_says_goodbye_to_a_running_call() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;
    dial_answered(&uas, &mut engine, &mut events).await;
    uas.until("ACK", |u| !u.requests("ACK").is_empty()).await;
    engine.shutdown().await;
    assert_eq!(uas.requests("BYE").len(), 1);
}

#[tokio::test]
async fn a_recording_reaches_its_own_sink_and_ends_with_the_call() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let id = dial_answered(&uas, &mut engine, &mut events).await;
    let (sink, mut audio) = tokio::sync::mpsc::channel(4);
    let record = SipCommand::SetRecording {
        call_id: id,
        sink: Some(sink),
        beep: false,
    };
    engine.send(record).expect("queued");
    state_where(&mut events, |s| s.get(id).is_some_and(|c| c.recording)).await;
    let chunk = tokio::time::timeout(WAIT, audio.recv()).await;
    let chunk = chunk.expect("in time").expect("a chunk");
    assert_eq!(chunk.samples.len(), chunk.sample_rate as usize);
    engine.hangup(id).expect("queued");
    let rest = async { while audio.recv().await.is_some() {} };
    tokio::time::timeout(WAIT, rest)
        .await
        .expect("the sink closes");
}

#[tokio::test]
async fn a_server_name_that_does_not_resolve_is_tried_again() {
    let uas = Uas::start(Answer::Accept).await;
    let mut line = line_for(&uas);
    line.sip_server = String::from("no-such-host.invalid");
    let (mut engine, mut events) = client("");
    engine.register(&line).expect("queued");
    wait_for(&mut events, is_failed).await;
    engine.send(SipCommand::NetworkChanged).expect("queued");
    wait_for(&mut events, |s| *s == RegistrationState::Registering).await;
    wait_for(&mut events, is_failed).await;
    engine.unregister(LINE_ID).expect("queued");
}

#[test]
fn a_dead_engine_is_reported() {
    let (events, mut received) = tokio::sync::mpsc::unbounded_channel();
    let died = std::thread::spawn(move || {
        let _report = StopReport(events);
        panic!("a bug in the engine (expected in this test)");
    });
    assert!(died.join().is_err());
    assert!(matches!(received.try_recv(), Ok(SipEvent::Stopped { .. })));
}

#[tokio::test]
async fn a_hold_that_collides_with_the_far_end_is_sent_again() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let id = dial_answered(&uas, &mut engine, &mut events).await;

    uas.reject_next_reinvite(491, "Request Pending");
    let hold = SipCommand::SetHold {
        call_id: id,
        held: true,
    };
    engine.send(hold).expect("queued");
    uas.until("the hold is refused", |u| reinvites(u).len() == 1)
        .await;
    let refused = tokio::time::Instant::now();
    uas.until("the hold is sent again", |u| reinvites(u).len() == 2)
        .await;
    // We made the Call-ID, so RFC 3261 has us wait at least 2.1 seconds.
    assert!(refused.elapsed() >= std::time::Duration::from_secs(2));
    assert!(reinvites(&uas)[1].contains("a=sendonly"));

    engine.hangup(id).expect("queued");
    // Not a word about it to the user.
    let ended = CallEvent::Ended(CallEnd::LocalHangup);
    assert_eq!(next_call(&mut events).await, (id, ended));
}

#[tokio::test]
async fn a_conference_resumes_the_held_call_and_ends_with_a_bye_to_everybody() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let first = dial_answered(&uas, &mut engine, &mut events).await;
    let second = dial_answered(&uas, &mut engine, &mut events).await;
    uas.until("the first call is held", |u| reinvites(u).len() == 1)
        .await;

    let join = SipCommand::Conference { call_id: second };
    engine.send(join).expect("queued");
    let state = state_where(&mut events, |s| s.calls.iter().all(|c| c.conference)).await;
    assert!(state.calls.iter().all(|call| !call.held));
    assert_eq!(state.current, Some(second));
    uas.until("the first call is resumed", |u| reinvites(u).len() == 2)
        .await;
    assert!(reinvites(&uas)[1].contains("a=sendrecv"));

    let end = SipCommand::HangupConference { call_id: second };
    engine.send(end).expect("queued");
    uas.until("both calls get a BYE", |u| u.requests("BYE").len() == 2)
        .await;
    let mut ended = [
        next_call(&mut events).await.0,
        next_call(&mut events).await.0,
    ];
    ended.sort_unstable();
    assert_eq!(ended, [first, second]);
}
