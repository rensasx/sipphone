//! The rules every crate of the application keeps. [`crate::shared_rules`] makes a test of each.

use crate::sources::{CrateDir, Source};

const MAX_FILE_LINES: usize = 500;

/// `sip-core` internals nobody outside it must name, even if they were ever made public.
const INTERNAL_MODULES: &[&str] = &["sip", "media", "config", "contract", "line", "error"];

/// File names that may hold code for one OS or OS family; the sibling `mod.rs` selects them.
const OS_FILES: &[&str] = &[
    "macos.rs",
    "windows.rs",
    "linux.rs",
    "android.rs",
    "ios.rs",
    "desktop.rs",
    "mobile.rs",
    "native.rs",
    "fallback.rs",
];

/// Crates and modules that exist only on some OSes.
const OS_ONLY: &[&str] = &[
    "objc2",
    "zbus::",
    "cpal::",
    "hidapi::",
    "keyring_store::",
    "rfd::",
    "tray_icon::",
    "rustls_native_certs::",
    "std::os::windows",
];

/// A name made from the product's is built from `APP_NAME`, and a test names nothing after it, so
/// that the project can go under another name.
pub fn the_product_name_is_not_typed_by_hand(dir: &CrateDir) {
    let mut files = dir.rust_files("src");
    files.extend(dir.rust_files("tests"));
    assert_unused(&files, &["\"sipphone-", "\"sipPhone-", "\"sipphone_"]);
}

/// Fails when a line of code in `files` (comments aside) names one of `forbidden`.
pub fn assert_unused(files: &[Source], forbidden: &[&str]) {
    let mut offenders = Vec::new();
    for file in files {
        let code = file.text.lines().enumerate();
        for (at, line) in code.filter(|(_, line)| !line.trim_start().starts_with("//")) {
            for token in forbidden.iter().filter(|token| line.contains(**token)) {
                offenders.push(format!(
                    "{}:{}: uses `{token}`",
                    file.path.display(),
                    at + 1
                ));
            }
        }
    }
    assert!(offenders.is_empty(), "{offenders:#?}");
}

pub fn only_the_public_api_of_sip_core_is_used(dir: &CrateDir) {
    let mut offenders = Vec::new();
    for Source { path, text } in dir.rust_files("src") {
        for module in INTERNAL_MODULES {
            // `sip_core::sip::..`, `sip_core::{sip, ..}` and `sip_core::{.., media::..}` forms.
            let direct = format!("sip_core::{module}::");
            let grouped = text
                .match_indices("sip_core::{")
                .filter_map(|(at, _)| text[at..].split_once('}').map(|(group, _)| group))
                .any(|group| {
                    group
                        .trim_start_matches("sip_core::{")
                        .split(',')
                        .map(str::trim)
                        .any(|item| item == *module || item.starts_with(&format!("{module}::")))
                });
            if text.contains(&direct) || grouped {
                offenders.push(format!(
                    "{} reaches into sip_core::{module}",
                    path.display()
                ));
            }
        }
    }
    assert!(offenders.is_empty(), "{offenders:#?}");
}

/// A test sees the inside of its module from `#[cfg(test)] mod tests`, in the file of the module or in
/// `tests.rs` of its folder, where `mod` finds it by itself. `tests/` holds what uses a crate from outside.
pub fn tests_stand_where_rust_looks_for_them(dir: &CrateDir) {
    let mut files = dir.production("src");
    files.retain(|file| file.text.contains("#[test]") || file.text.contains("#[tokio::test"));
    let outside = paths(&files);
    assert!(
        outside.is_empty(),
        "move these tests into `#[cfg(test)] mod tests`: {outside:#?}"
    );
    let mut files = dir.rust_files("src");
    files.extend(dir.rust_files("tests"));
    files.retain(|file| file.text.contains("#[path"));
    let linked = paths(&files);
    assert!(
        linked.is_empty(),
        "let `mod` find the file by its name: {linked:#?}"
    );
}

fn paths(files: &[Source]) -> Vec<String> {
    let paths = files.iter().map(|file| file.path.display().to_string());
    paths.collect()
}

pub fn files_stay_within_line_limit(dir: &CrateDir) {
    let mut offenders = Vec::new();
    for file in dir.rust_files("src").iter().chain(&dir.rust_files("tests")) {
        let lines = file.text.lines().count();
        if lines > MAX_FILE_LINES {
            offenders.push(format!(
                "{} has {lines} lines (max {MAX_FILE_LINES})",
                file.path.display()
            ));
        }
    }
    assert!(offenders.is_empty(), "{offenders:#?}");
}

/// What each `WORKAROUND(...)` in `text` names, with the words that follow it.
pub fn workarounds_in(text: &str) -> impl Iterator<Item = (&str, &str)> {
    let marked = text.split("WORKAROUND(").skip(1);
    marked.filter_map(|rest| rest.split_once("):"))
}

/// `WORKAROUND(library version): what is wrong. Delete when ...`: an upgrade of the library fails here
/// until somebody has looked whether the workaround is still needed.
pub fn workarounds_name_the_version_in_use_and_say_when_they_go(dir: &CrateDir) {
    let lock = dir.read("../../Cargo.lock");
    for Source { path, text } in dir.production("src") {
        let file = path.display();
        assert_eq!(
            workarounds_in(&text).count(),
            text.matches("WORKAROUND").count(),
            "{file}: write `WORKAROUND(library version): ...`"
        );
        for (of, words) in workarounds_in(&text) {
            let (name, version) = of.split_once(' ').unwrap_or((of, ""));
            assert!(
                lock.contains(&format!("name = \"{name}\"\nversion = \"{version}\"\n")),
                "{file} was checked against {of}: is it still needed? Then change the version there"
            );
            assert!(words.contains("Delete when"), "{file} does not say when");
        }
    }
}

pub fn os_only_crates_stay_in_os_files(dir: &CrateDir) {
    let mut files = dir.production("src");
    files.retain(|file| !is_os_file(file));
    assert_unused(&files, OS_ONLY);
}

pub(crate) fn is_os_file(file: &Source) -> bool {
    let name = file.path.file_name().and_then(|name| name.to_str());
    name.is_some_and(|name| OS_FILES.contains(&name))
}
