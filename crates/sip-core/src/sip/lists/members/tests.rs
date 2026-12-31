//! RFC 4662 section 5.6.

use super::super::resource_list::Instance;
use super::*;

fn document(version: u32, kind: &str, dialogs: &[(&str, &str)]) -> InstanceState {
    let dialogs: String = dialogs
        .iter()
        .map(|(id, state)| format!("<dialog id=\"{id}\" call-id=\"{id}\" local-tag=\"l\" remote-tag=\"r\"><state>{state}</state></dialog>"))
        .collect();
    InstanceState::Active(Some(format!(
        "<dialog-info version=\"{version}\" state=\"{kind}\">{dialogs}</dialog-info>"
    )))
}

fn member(user: &str, instances: Vec<(&str, InstanceState)>) -> Resource {
    let instance = |(id, state): (&str, InstanceState)| Instance {
        id: id.to_owned(),
        state,
    };
    Resource {
        user: user.to_owned(),
        name: None,
        instances: instances.into_iter().map(instance).collect(),
    }
}

/// The lamps after one NOTIFY, and whether nothing was lost before it.
fn read(heard: &mut Heard, version: u32, full: bool, resources: Vec<Resource>) -> Lamps {
    let report = ListReport {
        version,
        full,
        resources,
    };
    let told = heard.read(About::Lamps, report).expect("a newer report");
    let ListUpdate::Members { members, .. } = told.update else {
        panic!("no members");
    };
    let lamps = members.iter().map(|member| member.presence).collect();
    (lamps, told.is_complete)
}

type Lamps = (Vec<Option<Presence>>, bool);

#[test]
fn the_calls_of_a_member_are_put_together_too() {
    let mut heard = Heard::default();
    let both = document(0, "full", &[("x", "confirmed"), ("y", "early")]);
    let first = read(&mut heard, 0, true, vec![member("101", vec![("i", both)])]);
    assert_eq!(first, (vec![Some(Presence::Busy)], true));
    let ended = document(1, "partial", &[("y", "terminated")]);
    let second = read(
        &mut heard,
        1,
        false,
        vec![member("101", vec![("i", ended)])],
    );
    assert_eq!(second, (vec![Some(Presence::Busy)], true));
    // Version 2 of this member never came, though no NOTIFY of the list is missing.
    let late = document(3, "partial", &[("x", "terminated")]);
    let third = read(&mut heard, 2, false, vec![member("101", vec![("i", late)])]);
    assert_eq!(third, (vec![Some(Presence::Available)], false));
}

#[test]
fn a_lost_notify_of_the_list_is_noticed() {
    let mut heard = Heard::default();
    assert!(read(&mut heard, 0, true, Vec::new()).1);
    assert!(read(&mut heard, 1, false, Vec::new()).1);
    assert!(!read(&mut heard, 3, false, Vec::new()).1);
    assert!(read(&mut heard, 9, true, Vec::new()).1);
    let old = ListReport {
        version: 9,
        full: true,
        resources: Vec::new(),
    };
    assert!(heard.read(About::Lamps, old).is_none());
}

/// Its next instance may have the same id, and starts with nothing.
#[test]
fn a_member_that_is_gone_leaves_nothing_behind() {
    let busy = || document(0, "full", &[("x", "confirmed")]);
    let nothing_new = || vec![member("101", vec![("i", document(1, "partial", &[]))])];

    let mut heard = Heard::default();
    read(
        &mut heard,
        0,
        true,
        vec![member("101", vec![("i", busy())])],
    );
    read(&mut heard, 1, true, Vec::new());
    let back = read(&mut heard, 2, false, nothing_new());
    assert_eq!(back, (vec![Some(Presence::Available)], false));

    let mut heard = Heard::default();
    read(
        &mut heard,
        0,
        true,
        vec![member("101", vec![("i", busy())])],
    );
    let over = vec![member("101", vec![("i", InstanceState::Terminated)])];
    assert_eq!(
        read(&mut heard, 1, false, over).0,
        [Some(Presence::Unknown)]
    );
    let back = read(&mut heard, 2, false, nothing_new());
    assert_eq!(back, (vec![Some(Presence::Available)], false));
}

/// One phone of the extension rings, the other does not.
#[test]
fn the_call_to_pick_up_is_looked_for_in_every_instance() {
    let mut heard = Heard::default();
    let report = ListReport {
        version: 0,
        full: true,
        resources: vec![member(
            "101",
            vec![
                ("i", document(0, "full", &[("x", "early")])),
                ("j", document(0, "full", &[])),
            ],
        )],
    };
    let told = heard.read(About::Lamps, report).expect("a report");
    let replaces = String::from("x;to-tag=l;from-tag=r");
    assert_eq!(told.pickups, [(String::from("101"), Some(replaces))]);
}

#[test]
fn a_state_that_cannot_be_read_is_not_known() {
    let mut heard = Heard::default();
    let broken = InstanceState::Active(Some(String::from("<dialog-info")));
    let lamps = read(
        &mut heard,
        0,
        true,
        vec![member("101", vec![("i", broken)])],
    );
    assert_eq!(lamps.0, [Some(Presence::Unknown)]);
}
