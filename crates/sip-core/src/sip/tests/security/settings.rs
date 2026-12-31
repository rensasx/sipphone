//! The settings of a line may come from a file that somebody else has made: a backup.

use super::super::fakes::uas::{Answer, Uas, audio, line_for, next_call};
use super::super::*;
use crate::CallEvent;

/// Would add a header, or end the message and begin another one.
const BREAKS: [&str; 3] = [
    "\r\nInjected: yes",
    "\nInjected: yes",
    "\r\n\r\nInjected: yes",
];

type Field = (&'static str, fn(&mut SipLine) -> &mut String);

const FIELDS: [Field; 8] = [
    ("extension", |line| &mut line.extension),
    ("display name", |line| &mut line.display_name),
    ("domain", |line| &mut line.domain),
    ("server", |line| &mut line.sip_server),
    ("proxy", |line| &mut line.outbound_proxy),
    ("user name", |line| &mut line.username),
    ("name to sign in with", |line| &mut line.auth_id),
    ("password", |line| &mut line.password),
];

#[tokio::test]
async fn no_setting_of_a_line_adds_a_header() {
    let tries = FIELDS.map(|(name, field)| async move {
        for text in BREAKS {
            let uas = Uas::start(Answer::Accept).await;
            let mut line = line_for(&uas);
            field(&mut line).push_str(text);
            let (mut engine, mut events) = client("");
            // Either the line is refused, or what it sends is in order.
            if engine.register(&line).is_ok() {
                wait_for(&mut events, |s| *s != RegistrationState::Registering).await;
                if engine.dial(&line, "200", audio()).is_ok() {
                    next_call(&mut events).await;
                }
            }
            engine.shutdown().await;
            assert!(!uas.has_heard_line("Injected"), "{name}: {text:?}");
        }
    });
    futures_util::future::join_all(tries).await;
}

#[tokio::test]
async fn no_number_adds_a_header() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    for text in BREAKS {
        let target = format!("200{text}");
        engine
            .dial(&line_for(&uas), &target, audio())
            .expect("queued");
        let (_, event) = next_call(&mut events).await;
        assert!(matches!(event, CallEvent::Ended(_)), "{event:?}");
    }
    assert!(uas.requests("INVITE").is_empty());
    let call = engine
        .dial(&line_for(&uas), "200", audio())
        .expect("queued");
    while next_call(&mut events).await != (call, CallEvent::Answered) {}
    for text in BREAKS {
        engine
            .transfer(call, &format!("300{text}"))
            .expect("queued");
        assert!(matches!(
            next_call(&mut events).await,
            (_, CallEvent::Notice(_))
        ));
    }
    assert!(uas.requests("REFER").is_empty() && !uas.has_heard_line("Injected"));
    engine.shutdown().await;
}
