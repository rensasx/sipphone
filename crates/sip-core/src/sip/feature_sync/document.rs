//! The documents of ECMA-323 that tell about Do Not Disturb.

use crate::sip::message::multipart::{is_type, parts_of};

pub(super) const DOCUMENT: &str = "application/x-as-feature-event+xml";
/// Several documents at once, one for each feature.
pub(super) const DOCUMENTS: &str = "multipart/mixed";
const NAMESPACE: &str = "http://www.ecma-international.org/standards/ecma-323/csta/ed3";

/// Asks the PBX to switch Do Not Disturb of `user` on or off.
pub(super) fn set_dnd(user: &str, on: bool) -> String {
    let user = user
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;");
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\r\n\
         <SetDoNotDisturb xmlns=\"{NAMESPACE}\">\r\n\
         <device>{user}</device>\r\n\
         <doNotDisturbOn>{on}</doNotDisturbOn>\r\n\
         </SetDoNotDisturb>\r\n"
    )
}

/// Whether Do Not Disturb is on, if the body says so. The other features are not ours.
pub(super) fn dnd_in(content_type: &str, body: &str) -> Option<bool> {
    if is_type(content_type, DOCUMENTS) {
        let parts = parts_of(content_type, body)?;
        return parts.iter().find_map(|part| read(&part.body));
    }
    read(body)
}

fn read(xml: &str) -> Option<bool> {
    let xml = xml.trim_start_matches('\u{feff}').trim();
    let document = roxmltree::Document::parse(xml).ok()?;
    let event = document.root_element();
    if event.tag_name().name() != "DoNotDisturbEvent" {
        return None;
    }
    let mut children = event.children();
    let on = children.find(|child| child.tag_name().name() == "doNotDisturbOn")?;
    match on.text()?.trim() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::hint::black_box;

    use super::*;
    use crate::sip::tests::robustness::fuzz_text;

    fn event(name: &str, content: &str) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?>\r\n<{name} xmlns=\"{NAMESPACE}\">\
             <device>5559430902</device>{content}</{name}>"
        )
    }

    fn dnd(on: &str) -> String {
        let content = format!("<doNotDisturbOn>{on}</doNotDisturbOn>");
        event("DoNotDisturbEvent", &content)
    }

    #[test]
    fn the_state_is_read_alone_and_among_other_features() {
        for (told, on) in [
            ("true", Some(true)),
            (" 1 ", Some(true)),
            ("false", Some(false)),
            ("0", Some(false)),
            ("maybe", None),
        ] {
            assert_eq!(dnd_in(DOCUMENT, &dnd(told)), on, "{told}");
        }
        let forwarding = event("ForwardingEvent", "<forwardStatus>true</forwardStatus>");
        assert_eq!(dnd_in(DOCUMENT, &forwarding), None);
        assert_eq!(dnd_in(DOCUMENT, "no XML"), None);

        let part = |body: &str| format!("--Boundary\r\nContent-Type:{DOCUMENT}\r\n\r\n{body}\r\n");
        let all = format!(
            "{}{}--Boundary--\r\n",
            part(&forwarding),
            part(&dnd("true"))
        );
        let several = "multipart/mixed; boundary=Boundary";
        assert_eq!(dnd_in(several, &all), Some(true));
        assert_eq!(dnd_in(DOCUMENTS, &all), None, "without a boundary");
        fuzz_text(&[&all, &dnd("true")], |body| {
            black_box((dnd_in(several, body), dnd_in(DOCUMENT, body)));
        });
    }

    #[test]
    fn what_we_ask_for_can_be_read_whatever_the_name() {
        let request = set_dnd("a<b&c", true);
        let document = roxmltree::Document::parse(&request).expect("XML");
        let root = document.root_element();
        assert_eq!(root.tag_name().name(), "SetDoNotDisturb");
        assert_eq!(root.tag_name().namespace(), Some(NAMESPACE));
        let texts = root.children().filter(roxmltree::Node::is_element);
        let texts: Vec<_> = texts.filter_map(|node| node.text()).collect();
        assert_eq!(texts, ["a<b&c", "true"]);
    }
}
