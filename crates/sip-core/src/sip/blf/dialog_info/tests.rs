use super::*;

/// The lamp that this document alone gives.
fn presence_from_dialog_info(body: &str) -> Presence {
    let info = DialogInfo::parse(body).expect("a dialog-info document");
    let each = info.dialogs.iter().map(Dialog::presence);
    each.fold(Presence::Available, Presence::max_busy)
}

fn pickup_replaces_from_dialog_info(body: &str) -> Option<String> {
    let info = DialogInfo::parse(body).expect("a dialog-info document");
    info.dialogs.into_iter().find_map(|dialog| dialog.pickup)
}

fn dialog_info_version(body: &str) -> Option<u32> {
    DialogInfo::parse(body)?.version
}

/// One dialog with these attributes and this content.
fn one(attributes: &str, content: &str) -> Presence {
    presence_from_dialog_info(&format!(
        "<dialog-info version=\"1\" state=\"full\"><dialog id=\"d\" {attributes}>{content}</dialog></dialog-info>"
    ))
}

fn body(states: &[&str]) -> String {
    let dialogs: String = states
        .iter()
        .map(|s| format!("<dialog id=\"d\"><state>{s}</state></dialog>"))
        .collect();
    format!(
        "<?xml version=\"1.0\"?><dialog-info xmlns=\"urn:ietf:params:xml:ns:dialog-info\" \
         version=\"1\" state=\"full\" entity=\"sip:1001@pbx\">{dialogs}</dialog-info>"
    )
}

#[test]
fn terminated_and_empty_bodies_are_idle() {
    assert_eq!(
        presence_from_dialog_info(&body(&["terminated"])),
        Presence::Available
    );
    assert_eq!(presence_from_dialog_info(&body(&[])), Presence::Available);
}

#[test]
fn early_is_ringing_and_confirmed_is_busy() {
    assert_eq!(
        presence_from_dialog_info(&body(&["early"])),
        Presence::Ringing
    );
    assert_eq!(
        presence_from_dialog_info(&body(&["confirmed"])),
        Presence::Busy
    );
}

#[test]
fn the_busiest_dialog_wins() {
    assert_eq!(
        presence_from_dialog_info(&body(&["early", "confirmed", "terminated"])),
        Presence::Busy
    );
    assert_eq!(
        presence_from_dialog_info(&body(&["terminated", "early"])),
        Presence::Ringing
    );
}

#[test]
fn the_root_state_attribute_is_not_a_dialog_state() {
    let xml = "<dialog-info state=\"full\"><dialog><state>confirmed</state></dialog></dialog-info>";
    assert_eq!(presence_from_dialog_info(xml), Presence::Busy);
}

#[test]
fn extracts_replaces_from_ringing_dialog_for_pickup() {
    let xml = r#"<dialog-info version="2" state="full" entity="sip:1002@pbx">
            <dialog id="1" call-id="abc-123" local-tag="ltag" remote-tag="rtag" direction="recipient">
                <state>early</state>
            </dialog>
        </dialog-info>"#;
    assert_eq!(
        pickup_replaces_from_dialog_info(xml),
        Some(String::from("abc-123;to-tag=ltag;from-tag=rtag"))
    );
    let confirmed = xml.replace("<state>early</state>", "<state>confirmed</state>");
    assert_eq!(pickup_replaces_from_dialog_info(&confirmed), None);
}

#[test]
fn the_version_comes_from_the_root_element_only() {
    assert_eq!(dialog_info_version(&body(&["early"])), Some(1));
    assert_eq!(
        dialog_info_version("<dialog-info version='12' state=\"full\"/>"),
        Some(12)
    );
    assert_eq!(
        dialog_info_version("<dialog-info state=\"full\"><x version=\"9\"/></dialog-info>"),
        None
    );
    assert_eq!(dialog_info_version(""), None);
}

#[test]
fn a_value_that_would_add_headers_to_our_invite_is_refused() {
    let with = |call_id: &str, tag: &str| {
        format!(
            "<dialog-info version=\"2\"><dialog id=\"1\" call-id=\"{call_id}\" local-tag=\"{tag}\" remote-tag=\"r\"><state>early</state></dialog></dialog-info>"
        )
    };
    assert!(pickup_replaces_from_dialog_info(&with("a@b", "l")).is_some());
    for bad in [
        "a&#13;&#10;X-Injected: yes",
        "a&#10;b",
        "a b",
        "a;early-only",
        "a,b",
    ] {
        assert_eq!(
            pickup_replaces_from_dialog_info(&with(bad, "l")),
            None,
            "{bad:?}"
        );
        assert_eq!(
            pickup_replaces_from_dialog_info(&with("a", bad)),
            None,
            "{bad:?}"
        );
    }
}

/// RFC 4235 section 3.7.1: both sides of a call go through the same states.
#[test]
fn the_direction_tells_who_calls() {
    for state in ["trying", "proceeding", "early"] {
        let state = format!("<state>{state}</state>");
        assert_eq!(one("direction=\"initiator\"", &state), Presence::Calling);
        assert_eq!(one("direction=\"recipient\"", &state), Presence::Ringing);
    }
    for direction in ["", "direction=\"initiator\"", "direction=\"recipient\""] {
        assert_eq!(one(direction, "<state>confirmed</state>"), Presence::Busy);
        assert_eq!(
            one(direction, "<state event=\"cancelled\">terminated</state>"),
            Presence::Available
        );
    }
}

/// Section 6.2, "Seized": off the hook, and nobody is called yet.
#[test]
fn a_phone_off_the_hook_does_not_ring() {
    assert_eq!(one("", "<state>trying</state>"), Presence::Calling);
    // Many servers leave out the direction of a call that rings.
    assert_eq!(one("", "<state>early</state>"), Presence::Ringing);
}

#[test]
fn there_is_nothing_to_pick_up_at_an_extension_that_calls_somebody() {
    let xml = |direction: &str| {
        format!(
            "<dialog-info version=\"1\" state=\"full\"><dialog id=\"1\" call-id=\"c\" local-tag=\"l\" remote-tag=\"r\" direction=\"{direction}\"><state>early</state></dialog></dialog-info>"
        )
    };
    assert_eq!(pickup_replaces_from_dialog_info(&xml("initiator")), None);
    assert!(pickup_replaces_from_dialog_info(&xml("recipient")).is_some());
}

/// Sections 4.1.6.2 and 5.2, with the names of the RFC, of its examples and of Asterisk.
#[test]
fn a_call_whose_sound_the_extension_does_not_play_is_on_hold() {
    let confirmed = |part: &str, param: &str| {
        let part = format!("<{part}><target uri=\"sip:1@pbx\">{param}</target></{part}>");
        one("", &format!("<state>confirmed</state>{part}"))
    };
    for param in [
        "<param pname=\"sip.rendering\" pval=\"no\"/>",
        "<param pname=\"+sip.rendering\" pval=\"no\"/>",
        "<param pname=\"+sip.rendering\" pvalue=\"no\"/>",
    ] {
        assert_eq!(confirmed("local", param), Presence::OnHold, "{param}");
        // The other side holds: the extension itself is still in its call.
        assert_eq!(confirmed("remote", param), Presence::Busy, "{param}");
    }
    for param in [
        "",
        "<param pname=\"+sip.rendering\" pval=\"yes\"/>",
        "<param pname=\"+sip.rendering\" pval=\"unknown\"/>",
        "<param pname=\"+sip.byeless\" pval=\"no\"/>",
    ] {
        assert_eq!(confirmed("local", param), Presence::Busy, "{param}");
    }
}

/// Not known, which is not the same as free.
#[test]
fn what_is_no_such_document_tells_nothing() {
    for body in [
        "",
        "nothing",
        "<presence/>",
        "<dialog-info version=\"1\"><dialog>",
        "<dialog-info version=\"1\"><dialog call-id=\"a\0b\"/></dialog-info>",
    ] {
        assert_eq!(DialogInfo::parse(body), None, "{body:?}");
    }
}
