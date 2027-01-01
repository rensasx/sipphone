//! Layer guard: the desktop app reaches the engine only through `app-core`. Its tests may play the
//! engine with the public contract of `sip-core`, never with its SIP/RTP internals.

use arch_test::{CrateDir, assert_one_way, assert_unused, module_uses};

fn this_crate() -> CrateDir {
    CrateDir::new(env!("CARGO_MANIFEST_DIR"))
}

arch_test::shared_rules!(this_crate());

#[test]
fn only_the_tests_depend_on_sip_core() {
    let app = this_crate().read("Cargo.toml");
    let core = this_crate().read("../sip-core/Cargo.toml");
    let (production, _tests) = app
        .split_once("[dev-dependencies]")
        .expect("a [dev-dependencies] section at the end");
    assert!(
        !production.contains("sip-core"),
        "desktop-ui reaches the engine through app-core"
    );
    assert!(app.contains("app-core"), "desktop-ui must use app-core");
    assert!(
        !core.contains("desktop-ui"),
        "sip-core must not know desktop-ui"
    );
}

/// Each part can be tested, changed and taken out alone.
#[test]
fn the_modules_use_each_other_one_way() {
    assert_one_way(module_uses(&this_crate().production("src"), ""));
}

#[test]
fn ui_stays_pure_of_backend_app_io_and_direct_sip_core() {
    assert_unused(
        &this_crate().production("src/ui"),
        &[
            "crate::backend",
            "crate::app",
            "sip_core::",
            "rusqlite::",
            "keyring_core::",
            "std::fs",
            "cpal::",
            "rfd::",
            "tray_icon::",
        ],
    );
}

/// The state of the screen is testable without a window, a runtime or a disk.
#[test]
fn screen_state_stays_pure() {
    assert_unused(
        &this_crate().production("src/screen"),
        &[
            "iced::",
            "crate::app",
            "crate::backend",
            "crate::ui",
            "sip_core::",
            "tokio::",
            "std::fs",
        ],
    );
}

#[test]
fn backend_stays_free_of_ui_app_and_iced() {
    assert_unused(
        &this_crate().production("src/backend"),
        &["crate::ui", "crate::app", "iced::"],
    );
}

#[test]
fn feature_catalogs_match_current_version() {
    let expected = format!("v{}", env!("CARGO_PKG_VERSION"));
    let en = this_crate().read("../../FEATURES.md");
    let en_header: String = en.lines().take(10).collect::<Vec<_>>().join("\n");
    assert!(
        en_header.contains(&expected),
        "FEATURES.md header must name {expected}"
    );
    assert!(
        !this_crate().path("../../README.lt.md").exists(),
        "README.lt.md belongs in docs/, not the public repo root"
    );
    assert!(
        !this_crate().path("../../FEATURES.lt.md").exists(),
        "FEATURES.lt.md belongs in docs/, not the public repo root"
    );
    if this_crate().path("../../docs/FEATURES.lt.md").exists() {
        let lt = this_crate().read("../../docs/FEATURES.lt.md");
        let lt_header: String = lt.lines().take(10).collect::<Vec<_>>().join("\n");
        assert!(
            lt_header.contains(&expected),
            "docs/FEATURES.lt.md header must name {expected}"
        );
        let en_sections = en.lines().filter(|l| l.starts_with("## ")).count();
        let lt_sections = lt.lines().filter(|l| l.starts_with("## ")).count();
        assert_eq!(
            en_sections, lt_sections,
            "FEATURES.md and docs/FEATURES.lt.md must have the same number of ## sections"
        );
    }
}

#[test]
fn public_root_docs_have_no_private_or_lt_links() {
    for doc in ["../../README.md", "../../FEATURES.md", "../../CHANGELOG.md"] {
        let text = this_crate().read(doc);
        for forbidden in ["README.lt.md", "FEATURES.lt.md", "Lietuviškai"] {
            assert!(
                !text.contains(forbidden),
                "{doc} must stay English-only and not reference {forbidden}"
            );
        }
    }
}

/// `Cargo.toml` cannot read a constant, so the program and its file properties are held to it here.
#[test]
fn the_program_is_named_after_the_product() {
    let manifest = this_crate().read("Cargo.toml");
    let name = app_core::APP_NAME;
    for line in [
        format!("default-run = \"{name}\""),
        format!("name = \"{name}\""),
        format!("ProductName = \"{name}\""),
        format!("FileDescription = \"{name}\""),
        format!("OriginalFilename = \"{name}.exe\""),
    ] {
        assert!(manifest.contains(&line), "Cargo.toml needs `{line}`");
    }
}
