//! Session timers (RFC 4028).

use super::super::fakes::uas::LONGER_SESSION;
use super::*;

/// A session interval far below RFC 4028's minimum, so the tests need not wait minutes.
const TEST_SESSION_SECS: u32 = 2;

#[tokio::test]
async fn a_call_we_place_asks_for_a_session_timer_and_refreshes_it_when_it_is_the_refresher() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) =
        client_with_options("", std::time::Duration::from_secs(60), TEST_SESSION_SECS);
    let id = engine
        .dial(&line_for(&uas), "200", audio())
        .expect("queued");
    while next_call(&mut events).await.1 != CallEvent::Answered {}

    let invite = uas.requests("INVITE").pop().expect("invite");
    let supported: Vec<&str> = invite
        .lines()
        .filter_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.trim()
                .eq_ignore_ascii_case("Supported")
                .then_some(value.trim())
        })
        .collect();
    assert!(
        supported.iter().any(|v| v.contains("timer")),
        "expected Supported: timer in {supported:?}"
    );
    assert!(
        supported.iter().any(|v| v.contains("100rel")),
        "expected Supported: 100rel in {supported:?}"
    );
    assert_eq!(header(&invite, "Session-Expires"), Some("2;refresher=uac"));
    assert!(header(&invite, "Min-SE").is_some());

    // Half the interval later the engine refreshes with a re-INVITE that carries it again.
    uas.until("the session refresh", |u| {
        u.requests("INVITE")
            .iter()
            .filter(|r| header(r, "To").is_some_and(|to| to.contains("tag=")))
            .any(|r| header(r, "Session-Expires").is_some())
    })
    .await;
    // And the call goes on afterwards.
    assert!(
        tokio::time::timeout(
            std::time::Duration::from_millis(300),
            next_call(&mut events)
        )
        .await
        .is_err(),
        "the call must not end by itself"
    );
    engine.hangup(id).expect("queued");
    assert_eq!(
        next_call(&mut events).await,
        (id, CallEvent::Ended(CallEnd::LocalHangup))
    );
}

#[tokio::test]
async fn an_incoming_call_with_a_session_timer_is_answered_with_it_and_ended_if_never_refreshed() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) =
        client_with_options("", std::time::Duration::from_secs(60), TEST_SESSION_SECS);
    registered(&uas, &mut engine, &mut events).await;
    uas.invite_engine_with(
        "timer1",
        "Supported: timer\r\nSession-Expires: 90;refresher=uac\r\nMin-SE: 1\r\n",
    )
    .await;
    let (id, event) = next_call(&mut events).await;
    assert!(matches!(event, CallEvent::Incoming { .. }), "{event:?}");
    engine.answer(id, audio()).expect("queued");
    assert_eq!(next_call(&mut events).await, (id, CallEvent::Answered));

    let is_ok = |r: &String| r.starts_with("SIP/2.0 200") && r.contains("Call-ID: timer1");
    uas.until("200 OK", |u| u.responses().iter().any(is_ok))
        .await;
    let ok = uas.responses().into_iter().find(is_ok).expect("200 OK");
    assert!(
        header(&ok, "Session-Expires").is_some_and(|v| v.contains("refresher=uac")),
        "{ok}"
    );
    assert_eq!(header(&ok, "Require"), Some("timer"));

    // The caller promised to refresh and does not: the call is ended and a BYE is sent.
    let (call, event) = next_call(&mut events).await;
    assert_eq!(call, id);
    assert!(
        matches!(event, CallEvent::Ended(CallEnd::Failed(_))),
        "{event:?}"
    );
    uas.until("BYE", |u| !u.requests("BYE").is_empty()).await;
}

#[tokio::test]
async fn outgoing_call_refreshes_session_timer_with_update_when_allowed() {
    let uas = Uas::start(Answer::AcceptAllowUpdate).await;
    let (mut engine, mut events) =
        client_with_options("", std::time::Duration::from_secs(60), TEST_SESSION_SECS);
    let id = engine
        .dial(&line_for(&uas), "200", audio())
        .expect("queued");
    while next_call(&mut events).await.1 != CallEvent::Answered {}

    uas.until("outgoing UPDATE session refresh", |u| {
        u.requests("UPDATE")
            .iter()
            .any(|r| header(r, "Session-Expires").is_some())
    })
    .await;

    engine.hangup(id).expect("queued");
    assert_eq!(
        next_call(&mut events).await,
        (id, CallEvent::Ended(CallEnd::LocalHangup))
    );
}

/// RFC 4028 section 7.1: also in the requests that say nothing else about timers.
#[tokio::test]
async fn every_request_says_that_we_know_timers() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) =
        client_with_options("", std::time::Duration::from_secs(60), TEST_SESSION_SECS);
    let id = engine
        .dial(&line_for(&uas), "200", audio())
        .expect("queued");
    while next_call(&mut events).await.1 != CallEvent::Answered {}
    engine.hangup(id).expect("queued");
    uas.until("BYE", |u| !u.requests("BYE").is_empty()).await;
    let bye = uas.requests("BYE").remove(0);
    let is_told = |line: &str| line.starts_with("Supported:") && line.contains("timer");
    assert!(bye.lines().any(is_told), "{bye}");
}

/// RFC 4028 section 7.3.
#[tokio::test]
async fn a_call_whose_session_is_too_short_is_placed_again_with_a_longer_one() {
    let uas = Uas::start(Answer::AcceptLongSessions(90)).await;
    let (mut engine, mut events) =
        client_with_options("", std::time::Duration::from_secs(60), TEST_SESSION_SECS);
    let id = engine
        .dial(&line_for(&uas), "200", audio())
        .expect("queued");
    while next_call(&mut events).await != (id, CallEvent::Answered) {}
    let invites = uas.requests("INVITE");
    let (first, last) = (&invites[0], invites.last().expect("an INVITE"));
    let interval = header(last, "Session-Expires").expect("Session-Expires");
    assert!(interval.starts_with("90"), "{interval}");
    assert_eq!(header(last, "Min-SE"), Some("90"));
    assert_eq!(header(last, "Call-ID"), header(first, "Call-ID"));
}

#[tokio::test]
async fn a_refresh_that_comes_too_often_is_sent_again_and_the_call_goes_on() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) =
        client_with_options("", std::time::Duration::from_secs(60), TEST_SESSION_SECS);
    engine
        .dial(&line_for(&uas), "200", audio())
        .expect("queued");
    while next_call(&mut events).await.1 != CallEvent::Answered {}
    uas.reject_next_reinvite(422, "Session Interval Too Small");
    let longer = |u: &Uas| {
        let wanted = format!("{LONGER_SESSION};");
        super::state::reinvites(u)
            .iter()
            .any(|r| header(r, "Session-Expires").is_some_and(|v| v.starts_with(&wanted)))
    };
    uas.until("the longer refresh", longer).await;
    let more = tokio::time::timeout(
        std::time::Duration::from_millis(500),
        next_call(&mut events),
    );
    assert!(more.await.is_err(), "the call goes on");
}

/// RFC 4028 section 9.
#[tokio::test]
async fn a_caller_with_too_short_a_session_is_told_the_shortest_one() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) =
        client_with_options("", std::time::Duration::from_secs(60), 1800);
    registered(&uas, &mut engine, &mut events).await;
    uas.invite_engine_with("short", "Supported: timer\r\nSession-Expires: 30\r\n")
        .await;
    let refused = uas.answer_to("INVITE", 1).await;
    assert!(refused.starts_with("SIP/2.0 422"), "{refused}");
    assert_eq!(header(&refused, "Min-SE"), Some("90"));
}
