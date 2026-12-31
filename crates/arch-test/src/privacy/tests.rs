//! What counts as private data. The samples are put together here, as this file is published too.

use super::private_data;

fn found(line: &str) -> Vec<String> {
    let told = private_data(line, &[String::from("our-company")]);
    told.into_iter().map(|(_, what)| what).collect()
}

#[test]
fn real_data_is_found() {
    for (sample, before, after) in [
        (["8.8", "8.8"].join("."), "c=IN IP4 ", "\\r\\ns=x"),
        (["2a00", "1450::5"].join(":"), "[", "]:5060"),
        (["voip.company", "com"].join("."), "sip:101@", ":5061"),
        (["370612", "34567"].concat(), "\"+", "\""),
        (["370612", "34567"].concat(), "\"00", "\""),
        (["/Users", "somebody"].join("/"), "\"", "/file.wav\""),
        (String::from("our-company"), "// as at ", " today"),
    ] {
        let line = format!("{before}{sample}{after}");
        assert_eq!(found(&line), [sample], "{line}");
    }
    let spaced = ["+370 (612)", "34-567"].join(" ");
    assert_eq!(found(&spaced).len(), 1, "{spaced}");
    let capitals = "OUR-COMPANY";
    assert_eq!(found(capitals).len(), 1, "however it is written");
}

#[test]
fn examples_and_code_are_not() {
    for line in [
        "c=IN IP4 192.0.2.7, 10.0.0.5, 127.0.0.1, 100.64.0.1, 192.0.0.170, 0.0.0.0",
        "[2001:db8::7]:5060 fe80::1 64:ff9b::c000:201 std::net::Ipv6Addr",
        "sip:101@pbx.example.com, a.example, pbx.test, https://www.w3.org/2000/svg",
        "+37060000001, 0037060000001, +370 (600) 00-001",
        "self.net_state.local, mod.rs, a + 1, 0x0012_3456, 1_700_000_000",
        "/// RFC 3261 section 13.3.1.4.",
        "/// RFC 3261 §13.3.1.4.",
        "/// RFC 3261 section\n/// 13.3.1.4.",
    ] {
        assert!(found(line).is_empty(), "{line}: {:?}", found(line));
    }
}

#[test]
fn the_line_is_told() {
    let text = format!("one\ntwo\n{}\n", ["9.9", "9.9"].join("."));
    assert_eq!(private_data(&text, &[])[0].0, 3);
}
