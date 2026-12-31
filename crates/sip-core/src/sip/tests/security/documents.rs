//! Documents that are small on the way and huge once they are read.

use std::time::{Duration, Instant};

use crate::sip::blf::dialog_info::DialogInfo;
use crate::sip::blf::pidf::{self, Told};
use crate::sip::lists::resource_list;

/// The longest message of all, over a WebSocket.
const LONGEST: usize = 1024 * 1024;
/// Nobody waits longer for a lamp. Tests are built without optimization, so this is generous.
const PATIENCE: Duration = Duration::from_secs(5);

const LIST_TYPE: &str = "multipart/related;type=\"application/rlmi+xml\";boundary=\"B\"";

/// Gives `document` to every reader of XML; each has to be done in time.
fn read_everywhere(what: &str, document: &str) {
    let list = format!("--B\r\nContent-Type: application/rlmi+xml\r\n\r\n{document}\r\n--B--\r\n");
    let readers: [(&str, &dyn Fn()); 3] = [
        ("dialogs", &|| drop(DialogInfo::parse(document))),
        ("presence", &|| drop(pidf::read(document))),
        ("list", &|| drop(resource_list::parse(LIST_TYPE, &list))),
    ];
    for (reader, read) in readers {
        let started = Instant::now();
        read();
        let took = started.elapsed();
        assert!(took < PATIENCE, "{what}, {reader}: {took:?}");
    }
}

/// "Billion laughs": each entity stands for ten of the one before.
#[test]
fn entities_are_not_expanded() {
    let mut bomb = String::from("<?xml version=\"1.0\"?><!DOCTYPE x [<!ENTITY a0 \"ha\">");
    for level in 1..12 {
        let before = format!("&a{};", level - 1).repeat(10);
        bomb.push_str(&format!("<!ENTITY a{level} \"{before}\">"));
    }
    let file = "<!DOCTYPE x [<!ENTITY f SYSTEM \"file:///etc/hosts\">]>";
    for (doctype, entity) in [(bomb.as_str(), "&a11;"), (file, "&f;")] {
        let doctype = if doctype.ends_with("]>") {
            doctype.to_owned()
        } else {
            format!("{doctype}]>")
        };
        let presence = format!(
            "{doctype}<presence><tuple><note>{entity}</note><status><basic>open</basic></status></tuple></presence>"
        );
        read_everywhere("entities", &presence);
        assert_eq!(pidf::read(&presence), Told::default(), "not read at all");
        let dialogs = format!(
            "{doctype}<dialog-info version=\"1\" state=\"full\"><dialog id=\"{entity}\"/></dialog-info>"
        );
        assert!(DialogInfo::parse(&dialogs).is_none());
    }
}

#[test]
fn a_document_as_long_as_can_be_is_read_in_time() {
    let fill = |begin: &str, part: &dyn Fn(usize) -> String, end: &str| {
        let mut text = begin.to_owned();
        for at in 0.. {
            let part = part(at);
            if text.len() + part.len() + end.len() > LONGEST {
                break;
            }
            text.push_str(&part);
        }
        text + end
    };
    let dialogs = fill(
        "<dialog-info version=\"1\" state=\"full\">",
        &|at| format!("<dialog id=\"{at}\"><state>early</state></dialog>"),
        "</dialog-info>",
    );
    let deep = fill("<list version=\"1\">", &|_| String::from("<a>"), "");
    let attributes = fill("<presence ", &|at| format!("a{at}=\"\" "), "/>");
    let resources = fill(
        "<list version=\"1\">",
        &|at| format!("<resource uri=\"sip:{at}@x\"/>"),
        "</list>",
    );
    for (what, document) in [
        ("many calls", &dialogs),
        ("elements in elements", &deep),
        ("attributes of one element", &attributes),
        ("many resources", &resources),
    ] {
        read_everywhere(what, document);
    }
}
