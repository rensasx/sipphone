//! Picking up a ringing extension from the contacts.

use super::*;

/// A phone with the line 101, whose own lamp is among the contacts.
fn phone_101() -> AppCore {
    let mut core = AppCore::new(None).0;
    let mut line = SipLine::new_template(LineId::from_u128(1), 1);
    line.username = String::from("101");
    line.domain = String::from("pbx.example");
    core.state_mut().lines = vec![line];
    core
}

fn pick_up(core: &mut AppCore, number: &str) {
    drop(core.handle(AppAction::PickupBlf {
        number: number.to_owned(),
        contact_name: None,
    }));
}

#[test]
fn picking_up_a_call_that_rings_in_this_phone_answers_it() {
    let mut core = phone_101();
    put_incoming(&mut core, 10);
    assert!(core.state().rings_here("101@pbx.example"));
    core.command_log.clear();
    pick_up(&mut core, "101@pbx.example");
    assert!(matches!(
        core.command_log.as_slice(),
        [SipCommand::Answer { call_id: 10, .. }]
    ));
}

#[test]
fn picking_up_another_extension_does_not_answer_the_call_that_rings_here() {
    let mut core = phone_101();
    put_incoming(&mut core, 10);
    core.command_log.clear();
    for other in ["105@pbx.example", "101@other.example"] {
        assert!(!core.state().rings_here(other));
        pick_up(&mut core, other);
    }
    assert!(core.command_log.is_empty());
    assert!(core.state().call_state.is_incoming());
}
