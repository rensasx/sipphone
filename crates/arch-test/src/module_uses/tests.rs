use super::{Uses, assert_one_way, module_uses};
use crate::sources::Source;

/// Measures a crate of `files`.
fn measured(files: &[(&str, &str)], inside: &str) -> Uses {
    let files = files.iter().map(|(file, text)| Source {
        path: format!("src/{file}").into(),
        text: (*text).to_owned(),
    });
    module_uses(&files.collect::<Vec<_>>(), inside)
}

fn pairs(uses: &Uses) -> Vec<(&str, &str)> {
    uses.keys().map(|(a, b)| (a.as_str(), b.as_str())).collect()
}

#[test]
fn module_uses_sees_groups_super_and_reexports() {
    let files = [
        (
            "lib.rs",
            "mod a; mod b; mod c; mod d; mod e;\npub use d::Shown;",
        ),
        (
            "a/mod.rs",
            "mod deep;\nuse crate::{b::X, c};\nfn f() { c::g(); }",
        ),
        (
            "a/deep.rs",
            "use crate::Shown;\nfn f() { super::super::e::h() }",
        ),
        ("b.rs", "pub struct X;"),
        (
            "c.rs",
            "use super::b::X as Y;\nuse std::{fmt, io::{self, Read}};",
        ),
        ("d/mod.rs", "mod inner;\npub use inner::Shown;"),
        ("d/inner.rs", "pub struct Shown;"),
        ("e.rs", "pub fn h() {}"),
    ];
    let uses = measured(&files, "");
    let expected = [("a", "b"), ("a", "c"), ("a", "d"), ("a", "e"), ("c", "b")];
    assert_eq!(pairs(&uses), expected);
}

#[test]
fn module_uses_counts_only_code() {
    let text = r##"
        //! crate::b::X
        /* crate::b::X */
        pub(in crate::b) fn f<'a>(x: &'a str) -> char { let _ = "crate::b::X \" crate::b::X"; '"' }
        const RAW: &str = r#"crate::b::X " crate::b::X"#;
        fn g() { Vec::<u8>::new(); b::other_crate(); }
    "##;
    let files = [("lib.rs", "mod a; mod b;"), ("a.rs", text), ("b.rs", "")];
    assert_eq!(pairs(&measured(&files, "")), []);
}

#[test]
fn module_uses_measures_the_modules_of_one_folder() {
    let files = [
        ("lib.rs", "mod top; mod other;"),
        ("other.rs", "use crate::top::one::A;"),
        (
            "top/mod.rs",
            "mod one; mod two;\nuse two::B;\npub struct Own;",
        ),
        ("top/one.rs", "use super::{B, Own};\nuse crate::other;"),
        ("top/two.rs", "pub struct B;"),
    ];
    assert_eq!(pairs(&measured(&files, "top")), [("one", "two")]);
}

#[test]
#[should_panic(expected = "modules use each other")]
fn a_circle_of_three_is_found() {
    let files = [
        ("lib.rs", "mod a; mod b; mod c;"),
        ("a.rs", "use crate::b::B;"),
        ("b.rs", "use crate::c::C;"),
        ("c.rs", "use crate::a::A;"),
    ];
    assert_one_way(measured(&files, ""));
}
