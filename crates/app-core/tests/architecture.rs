//! Layer guard: `app-core` knows the engine but no user interface, so any shell can sit on it.

use arch_test::{CrateDir, assert_one_way, assert_unused, module_uses};

/// Crates that belong to a shell.
const FORBIDDEN_CRATES: &[&str] = &["desktop-ui", "iced", "muda", "objc2", "rfd", "tray-icon"];

fn this_crate() -> CrateDir {
    CrateDir::new(env!("CARGO_MANIFEST_DIR"))
}

arch_test::shared_rules!(this_crate());

#[test]
fn app_core_depends_on_no_user_interface() {
    let text = this_crate().read("Cargo.toml");
    let found: Vec<&str> = text
        .lines()
        .filter_map(|line| line.split(['=', '.', ' ']).next())
        .filter(|name| FORBIDDEN_CRATES.contains(name))
        .collect();
    assert!(found.is_empty(), "app-core must not depend on {found:?}");
}

#[test]
fn state_and_models_stay_free_of_io() {
    let forbidden = [
        "crate::audio",
        "crate::calls_db",
        "crate::recording::",
        "crate::storage",
        "crate::tls_files",
        "crate::private_file",
        "crate::old_copies",
        "crate::headset_log",
        "crate::runtime",
        "rusqlite::",
        "keyring_core::",
        "std::fs",
        "cpal::",
        "tokio::",
    ];
    for layer in ["src/state", "src/models"] {
        assert_unused(&this_crate().production(layer), &forbidden);
    }
}

/// Each part can be tested, changed and taken out alone.
#[test]
fn the_modules_use_each_other_one_way() {
    assert_one_way(module_uses(&this_crate().production("src"), ""));
}

/// A shell that could call the storage or the call log itself would bypass `AppCore`.
#[test]
fn modules_are_private_and_the_public_api_is_named_in_lib_rs() {
    let text = this_crate().read("src/lib.rs");
    let public: Vec<&str> = text
        .lines()
        .filter(|line| line.starts_with("pub mod ") && *line != "pub mod test_support;")
        .collect();
    assert!(public.is_empty(), "{public:#?}");
}

/// What an app holds belongs to its `AppCore`, so two of them (tests, profiles) never meet.
#[test]
fn nothing_is_kept_in_global_state() {
    let mut files = this_crate().production("src");
    assert_unused(
        &files,
        &["OnceLock", "LazyLock", "thread_local!", "static mut "],
    );
    files.retain(|file| {
        file.text.lines().any(|line| {
            let line = line.trim_start();
            line.starts_with("static ")
                || line.contains("pub static ")
                || line.contains(") static ")
        })
    });
    let global: Vec<_> = files.iter().map(|file| file.path.display()).collect();
    assert!(
        global.is_empty(),
        "keep this in `AppCore` instead: {global:#?}"
    );
}
