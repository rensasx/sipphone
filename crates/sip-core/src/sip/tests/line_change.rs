//! A line is saved with other settings while it is in use.

use super::call::state::{dial_answered, reinvites};
use super::fakes::uas::{Answer, Uas, audio, line_for, next_call, registered_as, respond};
use super::{Commands, LINE_ID, client, header};
use crate::{CallEnd, CallEvent, Codec, LineId, RegistrationState, SipCommand, SipEvent};

fn removes(register: &str) -> bool {
    header(register, "Expires") == Some("0")
        || header(register, "Contact").is_some_and(|c| c.contains("expires=0"))
}

fn is_for(register: &str, user: &str) -> bool {
    header(register, "To").is_some_and(|to| to.contains(&format!("sip:{user}@")))
}

#[tokio::test]
async fn a_changed_user_leaves_the_old_registration_before_the_new_one_starts() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let mut line = line_for(&uas);
    registered_as(&line, &mut engine, &mut events).await;

    line.username = String::from("bob");
    engine.register(&line).expect("queued");
    loop {
        match events.recv().await.expect("events open") {
            SipEvent::Registration { state, .. } => match state {
                RegistrationState::Registering => {}
                RegistrationState::Registered => break,
                other => panic!("the line only connects anew: {other:?}"),
            },
            _ => continue,
        }
    }
    let registers = uas.requests("REGISTER");
    let removed = registers.iter().rposition(|r| removes(r)).expect("removed");
    let new = registers
        .iter()
        .position(|r| is_for(r, "bob"))
        .expect("new");
    assert!(is_for(&registers[removed], "alice") && removed < new);
}

#[tokio::test]
async fn a_changed_password_or_codec_registers_again_without_leaving() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let mut line = line_for(&uas);
    registered_as(&line, &mut engine, &mut events).await;
    line.codecs.reverse();
    registered_as(&line, &mut engine, &mut events).await;
    assert!(!uas.requests("REGISTER").iter().any(|r| removes(r)));
}

#[tokio::test]
async fn a_running_call_keeps_its_settings_and_the_next_one_gets_the_new() {
    let (old, new) = (
        Uas::start(Answer::Accept).await,
        Uas::start(Answer::Accept).await,
    );
    let (mut engine, mut events) = client("");
    registered_as(&line_for(&old), &mut engine, &mut events).await;
    let id = dial_answered(&old, &mut engine, &mut events).await;

    let mut line = line_for(&new);
    line.username = String::from("bob");
    for entry in &mut line.codecs {
        entry.enabled = entry.codec == Codec::Pcmu;
    }
    engine.register(&line).expect("queued");
    new.until("the new registration", |u| {
        u.requests("REGISTER").len() >= 2
    })
    .await;
    old.until("the old one removed", |u| {
        u.requests("REGISTER").iter().any(|r| removes(r))
    })
    .await;

    // The call goes on with the old server, user and codec.
    assert!(reinvites(&old).is_empty(), "the call is left alone");
    let hold = SipCommand::SetHold {
        call_id: id,
        held: true,
    };
    engine.send(hold).expect("queued");
    old.until("hold", |u| !reinvites(u).is_empty()).await;
    let held = reinvites(&old).remove(0);
    assert!(held.contains("RTP/AVP 8 "), "{held}");
    assert!(header(&held, "From").is_some_and(|from| from.contains("sip:alice@")));

    let next = engine.dial(&line, "200", audio()).expect("queued");
    while next_call(&mut events).await != (next, CallEvent::Answered) {}
    let invite = new.requests("INVITE").pop().expect("an INVITE");
    assert!(invite.contains("RTP/AVP 0 "), "{invite}");

    engine.hangup(id).expect("queued");
    while next_call(&mut events).await != (id, CallEvent::Ended(CallEnd::LocalHangup)) {}
    old.until("BYE", |u| !u.requests("BYE").is_empty()).await;
}

#[tokio::test]
async fn a_line_switched_off_during_a_call_leaves_the_call_to_both_sides() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let mut line = line_for(&uas);
    registered_as(&line, &mut engine, &mut events).await;
    let id = dial_answered(&uas, &mut engine, &mut events).await;
    let invite = uas.requests("INVITE").pop().expect("an INVITE");

    line.enabled = false;
    engine.register(&line).expect("queued");
    let off = SipEvent::Registration {
        line_id: line.id,
        state: RegistrationState::Unregistered,
    };
    while events.recv().await.expect("events open") != off {}
    let contact = "Contact: <sip:200@127.0.0.1>\r\n";
    let ok = respond(&invite, 200, "OK", Some("uas1"), contact, "");
    uas.send_in_dialog("BYE", &ok, true).await;
    while next_call(&mut events).await != (id, CallEvent::Ended(CallEnd::RemoteHangup)) {}
}

/// With another `Contact` the PBX would ring the old registration too, where nobody answers.
#[tokio::test]
async fn a_line_switched_off_and_on_keeps_its_contact_and_is_called_again() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let line = line_for(&uas);
    registered_as(&line, &mut engine, &mut events).await;
    let before = uas.contact_user();
    engine.unregister(line.id).expect("queued");
    let off = SipEvent::Registration {
        line_id: line.id,
        state: RegistrationState::Unregistered,
    };
    while events.recv().await.expect("events open") != off {}

    registered_as(&line, &mut engine, &mut events).await;
    assert_eq!(uas.contact_user(), before);
    uas.invite_engine("again").await;
    let (_, event) = next_call(&mut events).await;
    assert!(matches!(event, CallEvent::Incoming { .. }), "{event:?}");
}

/// Both lines trust the same address and both calls name `alice` in `To`.
#[tokio::test]
async fn of_two_lines_at_one_server_the_one_whose_contact_is_called_rings() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    let alice = line_for(&uas);
    let mut bob = line_for(&uas);
    bob.id = LineId::from_u128(LINE_ID.as_u128() + 1);
    bob.username = String::from("bob");
    let mut contacts = Vec::new();
    for line in [&alice, &bob] {
        registered_as(line, &mut engine, &mut events).await;
        contacts.push((line.id, uas.contact_user()));
    }
    assert_ne!(contacts[0].1, contacts[1].1);
    for (n, (called, user)) in contacts.iter().enumerate() {
        let invite = uas.invite_engine_as(user, &format!("call{n}")).await;
        let (id, event) = next_call(&mut events).await;
        assert!(
            matches!(&event, CallEvent::Incoming { line_id, .. } if line_id == called),
            "{event:?}"
        );
        uas.cancel(&invite, "").await;
        assert_eq!(
            next_call(&mut events).await,
            (id, CallEvent::Ended(CallEnd::Missed))
        );
    }
}
