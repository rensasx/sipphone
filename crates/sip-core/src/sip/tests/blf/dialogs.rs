//! A NOTIFY that tells of several calls of one extension (RFC 4235 section 4.1).

use super::*;

/// The busiest call counts, wherever it stands in the body.
#[tokio::test]
async fn the_lamp_shows_the_busiest_of_several_dialogs() {
    let pbx = FakePbx::start(PASSWORD).await;
    let (_engine, mut events) = started(&pbx, line(&pbx, PASSWORD)).await;
    let body = |version: usize, states: [&str; 3]| {
        let dialogs = states.map(|s| format!("<dialog id=\"{s}\"><state>{s}</state></dialog>"));
        let dialogs = dialogs.concat();
        format!("<dialog-info version=\"{version}\" state=\"full\">{dialogs}</dialog-info>")
    };
    let several = [
        ["terminated", "early", "confirmed"],
        ["confirmed", "early", "terminated"],
        ["early", "confirmed", "terminated"],
    ];
    for (version, states) in several.into_iter().enumerate() {
        pbx.notify_with(Notify {
            body: Some(&body(version, states)),
            ..Notify::default()
        })
        .await;
        assert_eq!(next_blf(&mut events).await.0, Presence::Busy, "{states:?}");
    }
}

/// Sends one document, and what the lamp shows then.
async fn lamp_after(
    pbx: &FakePbx,
    events: &mut UnboundedReceiver<SipEvent>,
    (version, kind): (u32, &str),
    dialogs: &str,
) -> Presence {
    let body =
        format!("<dialog-info version=\"{version}\" state=\"{kind}\">{dialogs}</dialog-info>");
    pbx.notify_with(Notify {
        body: Some(&body),
        ..Notify::default()
    })
    .await;
    next_blf(events).await.0
}

/// A call from the extension, from the first digit to the hold and the end (section 6.2 of the RFC).
#[tokio::test]
async fn the_lamp_follows_a_call_that_the_extension_makes() {
    let pbx = FakePbx::start(PASSWORD).await;
    let (_engine, mut events) = started(&pbx, line(&pbx, PASSWORD)).await;
    let call = |state: &str, more: &str| {
        format!(
            "<dialog id=\"a\" call-id=\"c\" local-tag=\"l\" remote-tag=\"r\" direction=\"initiator\"><state>{state}</state>{more}</dialog>"
        )
    };
    let target = |rendering: &str| {
        format!(
            "<local><target uri=\"sip:a@pc\"><param pname=\"+sip.rendering\" pval=\"{rendering}\"/></target></local>"
        )
    };
    let steps = [
        (call("trying", ""), Presence::Calling),
        (call("early", ""), Presence::Calling),
        (call("confirmed", ""), Presence::Busy),
        (call("confirmed", &target("no")), Presence::OnHold),
        (call("confirmed", &target("yes")), Presence::Busy),
        (call("terminated", ""), Presence::Available),
    ];
    for (version, (dialog, shown)) in (0..).zip(steps) {
        let kind = if version == 0 { "full" } else { "partial" };
        let lamp = lamp_after(&pbx, &mut events, (version, kind), &dialog).await;
        assert_eq!(lamp, shown, "{dialog}");
    }
}

/// RFC 4235 section 4.3: a lost document is asked for with a SUBSCRIBE, which brings the full state.
#[tokio::test]
async fn a_lost_document_is_asked_for_again() {
    let pbx = FakePbx::start(PASSWORD).await;
    let (_engine, mut events) = started(&pbx, line(&pbx, PASSWORD)).await;
    let dialog =
        |id: &str, state: &str| format!("<dialog id=\"{id}\"><state>{state}</state></dialog>");
    let first = lamp_after(&pbx, &mut events, (0, "full"), &dialog("a", "confirmed")).await;
    assert_eq!(first, Presence::Busy);
    let other = lamp_after(&pbx, &mut events, (1, "partial"), &dialog("b", "early")).await;
    assert_eq!(other, Presence::Busy, "the first call goes on");
    let asked = pbx.subscribes().len();
    lamp_after(
        &pbx,
        &mut events,
        (3, "partial"),
        &dialog("b", "terminated"),
    )
    .await;
    until("a SUBSCRIBE for the full state", || {
        pbx.subscribes().len() > asked
    })
    .await;
}
