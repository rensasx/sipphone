//! Reads a presence document (PIDF, RFC 3863): whether an extension can be reached, whether it takes
//! calls, and what the person says about themselves (the notes, and the activities of RFC 4480).

use roxmltree::Node;

use crate::contract::tidy;
use crate::{Reach, UserActivity, UserStatus};

/// What one document tells.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Told {
    pub reach: Reach,
    pub status: Option<UserStatus>,
}

/// Notes that PBXs and phones write by themselves (Asterisk, FreeSWITCH, this one). The lamp says the
/// same better, and in the language of the user.
const USUAL_NOTES: [&str; 12] = [
    "available",
    "busy",
    "idle",
    "not online",
    "offline",
    "on hold",
    "on the phone",
    "online",
    "open",
    "ready",
    "ringing",
    "unavailable",
];

/// Only an explicit `<basic>closed</basic>` in every tuple is a verdict (Asterisk sends it with the note
/// "Unavailable" for an extension that is not registered).
pub(crate) fn read(body: &str) -> Told {
    let body = body.trim_start_matches('\u{feff}').trim();
    if body.is_empty() {
        return Told::default();
    }
    let document = match roxmltree::Document::parse(body) {
        Ok(document) => document,
        Err(err) => {
            tracing::warn!(%err, "cannot read a presence document");
            return Told::default();
        }
    };
    let root = document.root_element();
    let mut basics = all(root, "basic").map(|basic| basic.text().unwrap_or_default().trim());
    let first = basics.next();
    let is_closed = |basic: &str| basic.eq_ignore_ascii_case("closed");
    if first.is_some_and(is_closed) && basics.all(is_closed) {
        return Told {
            reach: Reach::Unreachable,
            status: None,
        };
    }
    let is_dnd = root.descendants().any(says_dnd);
    Told {
        reach: if is_dnd {
            Reach::DoNotDisturb
        } else {
            Reach::Reachable
        },
        status: status_in(root, is_dnd),
    }
}

fn all<'a, 'i>(root: Node<'a, 'i>, name: &'a str) -> impl Iterator<Item = Node<'a, 'i>> {
    let elements = root.descendants().filter(|node| node.is_element());
    elements.filter(move |node| node.tag_name().name() == name)
}

/// No RFC has a word for it, so each PBX has its own: a note for people, an activity, or the type of an
/// own element (Asterisk with `digium_presence`).
fn says_dnd(node: Node<'_, '_>) -> bool {
    if !node.is_element() {
        return false;
    }
    let name = node.tag_name().name();
    means_dnd(name)
        || (name == "note" && node.text().is_some_and(means_dnd))
        || (name.ends_with("presence") && node.attribute("type").is_some_and(means_dnd))
}

fn means_dnd(words: &str) -> bool {
    let letters = words.chars().filter(|c| c.is_alphanumeric());
    let word = letters.collect::<String>().to_ascii_lowercase();
    word == "dnd" || word == "donotdisturb"
}

/// Who refuses calls is told to be busy as well: that is no word of the person.
fn status_in(root: Node<'_, '_>, is_dnd: bool) -> Option<UserStatus> {
    let mut texts = all(root, "note")
        .filter_map(|note| note.text())
        .map(tidy)
        .filter(|text| {
            let usual = text.to_lowercase();
            !text.is_empty() && !means_dnd(text) && !USUAL_NOTES.contains(&usual.as_str())
        });
    let text = texts.next().unwrap_or_default();
    let named = all(root, "activities").flat_map(|activities| activities.children());
    let mut named = named.filter_map(|node| UserActivity::of_element(node.tag_name().name()));
    let activity = named.find(|activity| !(is_dnd && *activity == UserActivity::Busy));
    let status = UserStatus {
        activity: activity.unwrap_or_default(),
        text,
    };
    Some(status).filter(|status| *status != UserStatus::default())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pidf(content: &str) -> String {
        format!(
            "<?xml version=\"1.0\"?><presence entity=\"sip:1008@pbx\" \
             xmlns=\"urn:ietf:params:xml:ns:pidf\" xmlns:dm=\"urn:ietf:params:xml:ns:pidf:data-model\" \
             xmlns:ep=\"urn:ietf:params:xml:ns:pidf:rpid\">{content}</presence>"
        )
    }

    fn tuple(basic: &str) -> String {
        format!("<tuple id=\"1008\"><status><basic>{basic}</basic></status></tuple>")
    }

    #[test]
    fn only_an_extension_that_is_closed_everywhere_is_unreachable() {
        let reach = |content: &str| read(&pidf(content)).reach;
        assert_eq!(reach(&tuple(" closed ")), Reach::Unreachable);
        assert_eq!(reach(&tuple("open")), Reach::Reachable);
        let two = tuple("closed") + &tuple("open");
        assert_eq!(reach(&two), Reach::Reachable, "one of two phones is there");
        for no_verdict in [pidf("").as_str(), "", "no XML"] {
            assert_eq!(read(no_verdict).reach, Reach::Reachable, "{no_verdict}");
        }
    }

    #[test]
    fn do_not_disturb_is_read_in_every_way_it_is_told() {
        let activity = |name: &str| {
            format!("<dm:person><ep:activities><ep:{name}/></ep:activities></dm:person>")
        };
        for told in [
            String::from("<note>Do Not Disturb</note>"),
            String::from("<dm:person><dm:note>DND</dm:note></dm:person>"),
            activity("do-not-disturb"),
            activity("dnd"),
            String::from("<digium_presence type=\"dnd\" subtype=\"\">x</digium_presence>"),
        ] {
            let reach = |basic| read(&pidf(&(tuple(basic) + &told))).reach;
            assert_eq!(reach("open"), Reach::DoNotDisturb, "{told}");
            assert_eq!(reach("closed"), Reach::Unreachable, "{told}");
        }
        for other in [activity("busy"), String::from("<note>On the phone</note>")] {
            assert_eq!(
                read(&pidf(&(tuple("open") + &other))).reach,
                Reach::Reachable
            );
        }
    }

    #[test]
    fn what_people_say_about_themselves_is_read_and_what_pbxs_say_is_not() {
        let person = |activities: &str, note: &str| {
            let activities = format!("<ep:activities>{activities}</ep:activities>");
            pidf(&format!(
                "{}<note>{note}</note><dm:person>{activities}</dm:person>",
                tuple("open")
            ))
        };
        let status = |activity, text: &str| {
            let text = text.to_owned();
            Some(UserStatus { activity, text })
        };
        for (activities, note, expected) in [
            ("<ep:unknown/>", "Ready", None),
            ("<ep:on-the-phone/>", "On the phone", None),
            ("<ep:busy/>", "Do Not Disturb", None),
            ("<ep:busy/>", "Busy", status(UserActivity::Busy, "")),
            (
                "<ep:lunch/>",
                "Back\r\n at 14:00",
                status(UserActivity::Meal, "Back at 14:00"),
            ),
            (
                "",
                "Works from home",
                status(UserActivity::Available, "Works from home"),
            ),
            (
                "<ep:on-the-phone/><ep:meeting/>",
                "",
                status(UserActivity::Meeting, ""),
            ),
        ] {
            assert_eq!(
                read(&person(activities, note)).status,
                expected,
                "{activities} {note}"
            );
        }
        let gone = pidf(&(tuple("closed") + "<note>Back on Monday</note>"));
        assert_eq!(read(&gone).status, None, "nobody is there to say it now");
    }
}
