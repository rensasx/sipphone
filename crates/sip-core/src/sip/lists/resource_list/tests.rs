use super::*;

const TYPE: &str =
    "multipart/related;type=\"application/rlmi+xml\";start=\"<index@pbx>\";boundary=\"AbC-1\"";

/// A NOTIFY body as Asterisk writes it.
fn body(index: &str, parts: &[(&str, &str, &str)]) -> String {
    let mut out = format!(
        "--AbC-1\r\nContent-ID: <index@pbx>\r\nContent-Type: application/rlmi+xml;charset=\"UTF-8\"\r\n\r\n{index}\r\n"
    );
    for (id, kind, text) in parts {
        out.push_str(&format!(
            "--AbC-1\r\nContent-ID: <{id}>\r\nContent-Type: {kind}\r\n\r\n{text}\r\n"
        ));
    }
    out + "--AbC-1--\r\n"
}

fn index(attributes: &str, resources: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<list xmlns=\"urn:ietf:params:xml:ns:rlmi\" uri=\"sip:parking@pbx.example\" {attributes}><name xml:lang=\"en\">parking</name>{resources}</list>"
    )
}

fn resource(user: &str, instance: &str) -> String {
    format!(
        "<resource uri=\"sip:{user}@pbx.example\"><name xml:lang=\"en\">{user}</name>{instance}</resource>"
    )
}

fn instance(id: &str, state: InstanceState) -> Instance {
    let id = id.to_owned();
    Instance { id, state }
}

#[test]
fn a_full_list_names_every_member_with_its_state() {
    let xml = index(
        "version=\"0\" fullState=\"true\"",
        &[
            resource(
                "701",
                "<instance id=\"a\" state=\"active\" cid=\"one@pbx\"/>",
            ),
            resource("702", "<instance id=\"b\" state=\"pending\"/>"),
            resource(
                "703",
                "<instance id=\"c\" state=\"terminated\" reason=\"noresource\"/>",
            ),
        ]
        .concat(),
    );
    let text = body(
        &xml,
        &[("one@pbx", "application/dialog-info+xml", "<state/>")],
    );
    let report = parse(TYPE, &text).expect("a valid list");
    assert!(report.full);
    assert_eq!(report.version, 0);
    let users: Vec<&str> = report.resources.iter().map(|r| r.user.as_str()).collect();
    assert_eq!(users, ["701", "702", "703"]);
    assert_eq!(report.resources[0].name.as_deref(), Some("701"));
    assert_eq!(
        report.resources[0].instances,
        [instance(
            "a",
            InstanceState::Active(Some(String::from("<state/>")))
        )]
    );
    let (second, third) = (&report.resources[1], &report.resources[2]);
    assert_eq!(second.instances, [instance("b", InstanceState::Pending)]);
    assert_eq!(third.instances, [instance("c", InstanceState::Terminated)]);
}

#[test]
fn the_index_is_the_first_part_when_no_start_names_it() {
    let xml = index("version=\"7\" fullState=\"0\"", "");
    let report = parse(
        "Multipart/Related; boundary=AbC-1; type=\"application/rlmi+xml\"",
        &body(&xml, &[]),
    )
    .expect("a valid list");
    assert_eq!((report.version, report.full), (7, false));
}

#[test]
fn the_members_of_a_list_inside_the_list_stand_in_its_place() {
    let inner_index = index(
        "version=\"0\" fullState=\"true\"",
        &resource("801", "<instance id=\"x\" state=\"pending\"/>"),
    );
    let inner = body(&inner_index, &[]).replace("AbC-1", "AbC-1-inner");
    let outer = index(
        "version=\"0\" fullState=\"true\"",
        &[
            resource(
                "group",
                "<instance id=\"g\" state=\"active\" cid=\"in@pbx\"/>",
            ),
            resource("701", "<instance id=\"a\" state=\"pending\"/>"),
        ]
        .concat(),
    );
    let kind = TYPE.replace("AbC-1", "AbC-1-inner");
    let report = parse(TYPE, &body(&outer, &[("in@pbx", &kind, &inner)])).expect("a valid list");
    let users: Vec<&str> = report.resources.iter().map(|r| r.user.as_str()).collect();
    assert_eq!(users, ["801", "701"]);
}

#[test]
fn what_is_not_a_list_is_refused() {
    let good = body(&index("version=\"0\" fullState=\"true\"", ""), &[]);
    assert!(parse(TYPE, &good).is_some());
    for (kind, text) in [
        ("application/dialog-info+xml", good.as_str()),
        ("multipart/related", good.as_str()),
        (TYPE, ""),
        (TYPE, "--AbC-1\r\n"),
        (TYPE, &good[..good.len() / 2]),
        (TYPE, &good.replace("rlmi+xml;", "other;")),
        (TYPE, &good.replace(" version=\"0\"", "")),
        (TYPE, &good.replace("</list>", "")),
        (TYPE, &good.replace("list", "lost")),
    ] {
        assert_eq!(parse(kind, text), None, "{kind}: {text}");
    }
}

#[test]
fn a_boundary_is_case_sensitive_and_addresses_lose_scheme_and_host() {
    let good = body(&index("version=\"0\" fullState=\"true\"", ""), &[]);
    assert_eq!(parse(&TYPE.to_ascii_lowercase(), &good), None);
    for (uri, user) in [
        ("sip:701@pbx.example;transport=tls", Some("701")),
        ("sips:701@10.0.0.1:5061", Some("701")),
        ("701@pbx.example", None),
        ("sip:@pbx.example", None),
    ] {
        assert_eq!(user_of(uri).as_deref(), user, "{uri}");
    }
}

#[test]
fn parameters_are_found_among_odd_ones_and_an_empty_boundary_is_none() {
    for (kind, boundary) in [
        ("multipart/related; foo; boundary=abc", Some("abc")),
        ("multipart/related;boundary=abc ;foo", Some("abc")),
        (
            "multipart/related;x=\"a;boundary=b\"; BOUNDARY=\"a;c\"",
            Some("a;c"),
        ),
        ("multipart/related;boundary=\"\"", None),
        ("multipart/related;boundary=", None),
        ("multipart/related", None),
    ] {
        assert_eq!(parameter(kind, "boundary").as_deref(), boundary, "{kind}");
    }
}

#[test]
fn a_member_that_would_break_out_of_a_uri_is_left_out() {
    for bad in [
        "sip:70\r\nX: y@pbx",
        "sip:7 1@pbx",
        "sip:7>1@pbx",
        "sip:7\"1@pbx",
    ] {
        assert_eq!(user_of(bad), None, "{bad:?}");
    }
}

/// Were a part read for every instance that names it, this message of 30 KB would become a million
/// resources.
#[test]
fn a_part_that_many_resources_name_is_read_once() {
    let list = |resources: &str| index("version=\"0\" fullState=\"true\"", resources);
    let nested = resource(
        "701",
        "<instance id=\"a\" state=\"active\" cid=\"in@pbx\"/>",
    );
    let mut kind = TYPE.to_owned();
    let mut text = body(&list(&resource("702", "")), &[]);
    for boundary in ["outer-1", "outer-2", "outer-3"] {
        let around = body(&list(&nested.repeat(100)), &[("in@pbx", "KIND", "TEXT")]);
        let around = around.replace("AbC-1", boundary).replace("KIND", &kind);
        text = around.replace("TEXT", &text);
        kind = TYPE.replace("AbC-1", boundary);
    }
    assert!(text.len() < 65_535, "it fits into one datagram");
    let report = parse(&kind, &text).expect("a valid list");
    let members = report.resources.iter().filter(|r| r.user == "702");
    assert_eq!(members.count(), 1);
    assert_eq!(report.resources.len(), 1 + 3 * 99);
}

/// Were its text kept for each of them, a large part named a thousand times would fill the memory.
#[test]
fn the_state_that_many_resources_name_belongs_to_the_first() {
    let instance = "<instance id=\"a\" state=\"active\" cid=\"p@pbx\"/>";
    let resources = resource("701", instance) + &resource("702", instance);
    let list = index("version=\"0\" fullState=\"true\"", &resources);
    let parts = [("p@pbx", "application/dialog-info+xml", "<dialog-info/>")];
    let report = parse(TYPE, &body(&list, &parts)).expect("a valid list");
    let states: Vec<_> = report.resources.iter().map(|r| &r.instances).collect();
    let said = |at: usize| match &states[at][0].state {
        InstanceState::Active(said) => said.as_deref(),
        _ => panic!("active"),
    };
    assert_eq!((said(0), said(1)), (Some("<dialog-info/>"), None));
}
