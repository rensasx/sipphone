//! What the PBX is told of a line: PIDF (RFC 3863) with the activities of RFC 4480 and RFC 4479.

use crate::contract::tidy;
use crate::sip::call::LineActivity;

pub(super) const DOCUMENT: &str = "application/pidf+xml";

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The line is there as long as it is registered, so it is always `open`. No RFC has a word for Do Not
/// Disturb: watchers know it by the note, and those that read only the activities see that it is busy.
/// The words of the user come first, as many watchers show the first note only.
///
/// `tuple` names this phone among the others of the user, and never changes for one publication
/// (RFC 3903 section 10.4).
pub(super) fn presence(entity: &str, tuple: &str, line: &LineActivity) -> String {
    let (activities, notes) = (activities_of(line), notes_of(line));
    let notes = |prefix: &str| {
        let notes = notes.iter().map(|note| {
            let note = escaped(note);
            format!("<{prefix}note>{note}</{prefix}note>")
        });
        notes.collect::<String>()
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n\
         <presence xmlns=\"urn:ietf:params:xml:ns:pidf\" \
         xmlns:dm=\"urn:ietf:params:xml:ns:pidf:data-model\" \
         xmlns:rpid=\"urn:ietf:params:xml:ns:pidf:rpid\" entity=\"{entity}\">\r\n\
         <tuple id=\"{tuple}\"><status><basic>open</basic></status></tuple>\r\n\
         {}\r\n\
         <dm:person id=\"p{tuple}\"><rpid:activities>{activities}</rpid:activities>{}</dm:person>\r\n\
         </presence>\r\n",
        notes(""),
        notes("dm:"),
        entity = escaped(entity),
        tuple = escaped(tuple),
    )
}

fn activities_of(line: &LineActivity) -> String {
    let own = line.status.as_ref().and_then(|s| s.activity.element());
    let mut names = Vec::new();
    names.extend(line.is_in_call.then_some("on-the-phone"));
    names.extend(line.is_in_dnd.then_some("busy"));
    names.extend(own.filter(|own| !names.contains(own)));
    if names.is_empty() {
        names.push("unknown");
    }
    names.iter().map(|name| format!("<rpid:{name}/>")).collect()
}

fn notes_of(line: &LineActivity) -> Vec<String> {
    let own = line.status.as_ref().map(|status| tidy(&status.text));
    let mut notes: Vec<String> = own.into_iter().filter(|text| !text.is_empty()).collect();
    if line.is_in_dnd {
        notes.push("Do Not Disturb".into());
    } else if line.is_in_call {
        notes.push("On the phone".into());
    } else if notes.is_empty() {
        notes.push("Ready".into());
    }
    notes
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sip::blf::pidf;
    use crate::{Reach, UserActivity, UserStatus};

    fn line(is_in_call: bool, is_in_dnd: bool) -> LineActivity {
        LineActivity {
            is_in_call,
            is_in_dnd,
            status: None,
        }
    }

    #[test]
    fn every_state_is_told_in_words_and_in_activities() {
        let lunch = LineActivity {
            status: Some(UserStatus {
                activity: UserActivity::Meal,
                text: "Back <at> 14:00".into(),
            }),
            ..line(false, true)
        };
        for (line, notes, activities) in [
            (line(false, false), vec!["Ready"], vec!["unknown"]),
            (
                line(true, false),
                vec!["On the phone"],
                vec!["on-the-phone"],
            ),
            (line(false, true), vec!["Do Not Disturb"], vec!["busy"]),
            (
                line(true, true),
                vec!["Do Not Disturb"],
                vec!["on-the-phone", "busy"],
            ),
            (
                lunch,
                vec!["Back <at> 14:00", "Do Not Disturb"],
                vec!["busy", "meal"],
            ),
        ] {
            let text = presence("sip:a&b@pbx.example", "t1", &line);
            let document = roxmltree::Document::parse(&text).expect("XML");
            let root = document.root_element();
            assert_eq!(root.attribute("entity"), Some("sip:a&b@pbx.example"));
            let named = |name| {
                document
                    .descendants()
                    .filter(move |n| n.tag_name().name() == name)
            };
            assert_eq!(named("basic").next().and_then(|n| n.text()), Some("open"));
            let found: Vec<_> = named("note").filter_map(|n| n.text()).collect();
            assert_eq!(
                found,
                [notes.clone(), notes].concat(),
                "of the device and of the person"
            );
            let one = named("activities").next().expect("activities");
            let found: Vec<_> = one.children().map(|n| n.tag_name().name()).collect();
            assert_eq!(found, activities);
        }
    }

    #[test]
    fn another_phone_like_this_one_understands_it() {
        for (is_in_call, is_in_dnd) in [(false, false), (true, false), (false, true)] {
            for activity in UserActivity::ALL {
                let status = UserStatus {
                    activity,
                    text: "Room 5".into(),
                };
                let line = LineActivity {
                    status: Some(status.clone()),
                    ..line(is_in_call, is_in_dnd)
                };
                let told = pidf::read(&presence("sip:a@pbx", "t1", &line));
                let is_dnd = told.reach == Reach::DoNotDisturb;
                assert_eq!(is_dnd, is_in_dnd);
                // Who is in Do Not Disturb is busy anyway.
                if !(is_dnd && activity == UserActivity::Busy) {
                    assert_eq!(told.status, Some(status));
                }
            }
            let plain = pidf::read(&presence("sip:a@pbx", "t1", &line(is_in_call, is_in_dnd)));
            assert_eq!(plain.status, None);
        }
    }
}
