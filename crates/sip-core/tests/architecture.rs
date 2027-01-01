//! Layer guard: `sip-core` stays free of UI, desktop and persistence crates, and keeps its
//! SIP/RTP internals private so shells can only use `SipCommand` / `SipEvent` / `SipHandle`.

use std::fs;
use std::path::Path;

use arch_test::{CrateDir, Source, assert_one_way, assert_unused, module_uses, workarounds_in};

/// Crates a UI-free engine must never depend on (UI toolkits, desktop shell, app persistence).
const FORBIDDEN_CRATES: &[&str] = &[
    "iced",
    "desktop-ui",
    "rfd",
    "tray-icon",
    "rusqlite",
    "keyring",
    "keyring-core",
    "apple-native-keyring-store",
    "android-native-keyring-store",
    "windows-native-keyring-store",
    "zbus-secret-service-keyring-store",
    "directories",
    "toml",
    "serde_json",
];

/// Modules `lib.rs` may export. Everything else (`sip`, `media`, ...) must stay private.
const PUBLIC_MODULES: &[&str] = &[];

fn this_crate() -> CrateDir {
    CrateDir::new(env!("CARGO_MANIFEST_DIR"))
}

arch_test::shared_rules!(this_crate());

/// Names of every dependency declared in any `[...dependencies]` section of a manifest.
fn dependency_names(manifest: &str) -> Vec<String> {
    let mut in_deps = false;
    let mut names = Vec::new();
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            in_deps = line.contains("dependencies");
        } else if in_deps
            && !line.starts_with('#')
            && let Some((key, _)) = line.split_once('=')
        {
            names.push(key.trim().trim_end_matches(".workspace").to_owned());
        }
    }
    names
}

#[test]
fn the_manifest_has_no_ui_or_persistence_dependencies() {
    let manifest = this_crate().read("Cargo.toml");
    let found: Vec<String> = dependency_names(&manifest)
        .into_iter()
        .filter(|name| FORBIDDEN_CRATES.contains(&name.as_str()))
        .collect();
    assert!(found.is_empty(), "sip-core must not depend on {found:?}");
}

#[test]
fn the_sources_do_not_use_ui_or_persistence_crates() {
    let paths: Vec<String> = FORBIDDEN_CRATES
        .iter()
        .map(|name| format!("{}::", name.replace('-', "_")))
        .collect();
    let paths: Vec<&str> = paths.iter().map(String::as_str).collect();
    assert_unused(&this_crate().production("src"), &paths);
}

/// Sound, RTP and their keys know nothing of the signalling, so each can be tested and changed alone.
#[test]
fn media_does_not_use_sip() {
    let media = this_crate().production("src/media");
    assert_unused(&media, &["crate::sip", "rsipstack::"]);
}

/// Each part can be tested, changed and taken out alone.
#[test]
fn the_modules_use_each_other_one_way() {
    let src = this_crate().production("src");
    for inside in ["", "sip", "media", "media/audio"] {
        assert_one_way(module_uses(&src, inside));
    }
}

/// The modules of a folder, the lowest layer first. A module uses only the layers before its own, so a
/// new one needs a place here.
type Layers = &'static [&'static [&'static str]];

const SIP_LAYERS: Layers = &[
    &["message", "network"],
    &["transport"],
    &["line"],
    &["registration", "subscription", "call"],
    &["mwi", "blf", "feature_sync", "publication"],
    &["lists"],
    &["incoming"],
    &["engine"],
];

const MEDIA_LAYERS: Layers = &[
    &["rtp"],
    &["sdp"],
    &["security", "nat", "audio", "rtcp"],
    &["session"],
];

fn assert_layers(folder: &str, layers: Layers) {
    let layer = |module: &str| {
        let found = layers.iter().position(|layer| layer.contains(&module));
        found.unwrap_or_else(|| panic!("`{module}` has no layer"))
    };
    let mut uses = module_uses(&this_crate().production("src"), folder);
    assert!(!uses.is_empty());
    uses.retain(|(user, used), _| layer(used) >= layer(user));
    assert!(uses.is_empty(), "not from a layer below: {uses:#?}");
}

#[test]
fn a_module_of_sip_uses_only_the_layers_below_it() {
    assert_layers("sip", SIP_LAYERS);
}

#[test]
fn a_module_of_media_uses_only_the_layers_below_it() {
    assert_layers("media", MEDIA_LAYERS);
}

/// How a file that reads what came from outside is tested with thousands of mutated inputs: the test
/// file, and what is called there.
type Mutated = (&'static str, &'static str);

const ROBUSTNESS: &str = "src/sip/tests/robustness.rs";

/// Every file that reads text or bytes of the far end. A new one needs a test with mutated inputs and
/// a place here.
const READERS: &[(&[&str], Mutated)] = &[
    (
        &[
            "src/media/sdp.rs",
            "src/media/sdp/certificate.rs",
            "src/media/sdp/keys.rs",
            "src/media/sdp/streams.rs",
            "src/media/sdp/transport.rs",
            "src/sip/call/in_dialog.rs",
            "src/sip/call/media.rs",
        ],
        (ROBUSTNESS, "AudioSdp::parse("),
    ),
    (
        &[
            "src/sip/lists/resource_list.rs",
            "src/sip/message/multipart.rs",
        ],
        (ROBUSTNESS, "resource_list::parse("),
    ),
    (
        &["src/sip/blf/dialog_info.rs"],
        (ROBUSTNESS, "DialogInfo::parse("),
    ),
    (&["src/sip/blf/pidf.rs"], (ROBUSTNESS, "pidf::read(")),
    (
        &["src/sip/mwi/summary.rs"],
        (ROBUSTNESS, "parse_mwi_summary("),
    ),
    (
        &["src/sip/message/subscription_state.rs"],
        (ROBUSTNESS, "SubscriptionState::parse("),
    ),
    (
        &["src/sip/transport/pinning.rs"],
        (ROBUSTNESS, "extract_spki_der("),
    ),
    (
        &["src/sip/feature_sync/document.rs"],
        ("src/sip/feature_sync/document.rs", "dnd_in("),
    ),
    (
        &["src/sip/call/identity.rs"],
        ("src/sip/call/identity.rs", "parse("),
    ),
    (&["src/media/rtp/mod.rs"], (ROBUSTNESS, "Packet::parse(")),
    (&["src/media/rtcp.rs"], (ROBUSTNESS, "rtcp.read(")),
    (
        &["src/media/security/srtp.rs"],
        (ROBUSTNESS, "srtp.unprotect("),
    ),
    (
        &["src/media/security/srtcp.rs"],
        (ROBUSTNESS, "srtcp.unprotect("),
    ),
    (
        &["src/media/security/dtls.rs"],
        (ROBUSTNESS, "server.receive("),
    ),
    (
        &["src/media/nat/message.rs", "src/media/nat/stun.rs"],
        (ROBUSTNESS, "query.read("),
    ),
    (&["src/media/nat/ice.rs"], (ROBUSTNESS, "agent.receive(")),
    (
        &[
            "src/media/nat/turn.rs",
            "src/media/nat/turn/answer.rs",
            "src/media/nat/turn/peers.rs",
        ],
        (ROBUSTNESS, "relay.receive("),
    ),
    (
        &[
            "src/media/audio/codec/g711.rs",
            "src/media/audio/codec/g722.rs",
            "src/media/audio/codec/mod.rs",
            "src/media/audio/codec/opus.rs",
        ],
        (ROBUSTNESS, "decoder.decode("),
    ),
];

/// Files whose reader takes only what the user typed.
const READS_SETTINGS: &[&str] = &["src/sip/line/params.rs"];

/// Whether `code` has a function that by its name reads something, and takes text or bytes.
fn reads_input(code: &str) -> bool {
    const VERBS: [&str; 5] = ["decode", "parse", "read", "receive", "unprotect"];
    code.split("fn ").skip(1).any(|function| {
        let head = function.split(['{', ';']).next().unwrap_or_default();
        let (name, rest) = head.split_once('(').unwrap_or_default();
        let taken = rest.split("->").next().unwrap_or_default();
        let takes = |kind| taken.split(": &").skip(1).any(|of| is_kind(of, kind));
        let verb = name.split(['_', '<']).next().unwrap_or_default();
        VERBS.contains(&verb) && (takes("str") || takes("[u8]"))
    })
}

/// Whether the type after a `&` is `kind`, with or without a lifetime.
fn is_kind(of: &str, kind: &str) -> bool {
    let plain = match of.strip_prefix('\'') {
        Some(named) => named.split_once(' ').map_or("", |(_, after)| after),
        None => of,
    };
    plain.starts_with(kind)
}

#[test]
fn a_reader_is_known_by_its_name_and_what_it_takes() {
    for reader in [
        "pub fn parse(body: &str) -> Option<Self> {",
        "fn read<'a>(&self, data: &'a [u8]) -> bool {",
        "fn unprotect_rtcp(\n    &mut self,\n    data: &[u8],\n) {",
    ] {
        assert!(reads_input(reader), "{reader}");
    }
    for other in [
        "fn receive(&self, buf: &mut [u8]) -> usize {",
        "fn received(&self, data: &[u8]) {",
        "fn read(&self) -> &str {",
    ] {
        assert!(!reads_input(other), "{other}");
    }
}

/// The text of every call of `fuzz` and `fuzz_text` in a test file.
fn mutated_calls(text: &str) -> impl Iterator<Item = &str> {
    let starts = ["fuzz(", "fuzz_text("].into_iter();
    let starts = starts.flat_map(|name| text.match_indices(name));
    starts.map(|(at, _)| {
        let call = &text[at..];
        let ends = ["});", "\n    );"].into_iter();
        let end = ends.filter_map(|end| call.find(end)).min();
        &call[..end.unwrap_or(call.len())]
    })
}

#[test]
fn every_reader_of_outside_data_is_tested_with_mutated_inputs() {
    let mut readers: Vec<String> = ["src/sip", "src/media"]
        .iter()
        .flat_map(|folder| this_crate().production(folder))
        .filter(|source| reads_input(&source.text))
        .map(|source| source.path.to_string_lossy().replace('\\', "/"))
        .collect();
    let mut listed: Vec<&str> = READS_SETTINGS.to_vec();
    for (files, (test, call)) in READERS {
        let text = this_crate().read(test);
        let mutated = mutated_calls(&text).any(|body| body.contains(call));
        assert!(mutated, "{test} does not give mutated inputs to `{call}`");
        listed.extend(*files);
    }
    readers.sort_unstable();
    listed.sort_unstable();
    assert_eq!(readers, listed, "found on the left, listed on the right");
}

/// What we do in place of the protocol libraries, and the versions that was checked against.
const LIBRARIES: &str = "../../docs/libraries.md";

/// The names in backticks in one cell of a table.
fn names_in(cell: &str) -> impl Iterator<Item = &str> {
    cell.split('`').skip(1).step_by(2)
}

/// The rows of the table whose heading holds `heading`, each as its cells.
fn table<'a>(text: &'a str, heading: &str) -> Vec<Vec<&'a str>> {
    let rows = text.lines().skip_while(|line| !line.contains(heading));
    let rows = rows.skip(2).take_while(|line| line.starts_with('|'));
    rows.map(|row| row.trim_matches('|').split('|').map(str::trim).collect())
        .collect()
}

#[test]
fn an_upgraded_library_is_checked_for_our_workarounds() {
    if !this_crate().path(LIBRARIES).exists() {
        return;
    }
    let text = this_crate().read(LIBRARIES);
    let lock = this_crate().read("../../Cargo.lock");
    let checked = table(&text, "| Checked version |");
    assert!(!checked.is_empty(), "no table of versions");
    for row in checked {
        let name = names_in(row[0]).next().expect("the name of a library");
        let entry = format!("name = \"{name}\"\nversion = \"{}\"\n", row[1]);
        assert!(
            lock.contains(&entry),
            "`{name}` is no longer {}: go through the rows of libraries.md, then change it there",
            row[1]
        );
    }
    let workarounds = table(&text, "| Delete when |");
    assert!(!workarounds.is_empty(), "no table of workarounds");
    for row in workarounds {
        for (folder, cell) in [("src", row[1]), ("src/sip/tests", row[2])] {
            for file in names_in(cell) {
                let path = this_crate().path(folder).join(file);
                assert!(path.is_file(), "libraries.md names {}", path.display());
            }
        }
    }
}

#[test]
fn the_code_and_the_table_name_the_same_workarounds() {
    if !this_crate().path(LIBRARIES).exists() {
        return;
    }
    let list = this_crate().read(LIBRARIES);
    let mut files = this_crate().production("src");
    let mut listed = Vec::new();
    for row in table(&list, "| Delete when |") {
        let library = names_in(row[0]).next().expect("the name of a library");
        for file in names_in(row[1]).filter(|name| name.ends_with(".rs")) {
            let path = Path::new("src").join(file);
            let source = files.iter().find(|source| source.path == path);
            let text = &source.expect("a file of the table").text;
            let is_marked = workarounds_in(text).any(|(of, _)| of.starts_with(library));
            assert!(is_marked, "{file} has no WORKAROUND({library} ...)");
            listed.push(path);
        }
    }
    files.retain(|Source { path, text }| {
        workarounds_in(text).next().is_some() && !listed.contains(path)
    });
    let unlisted: Vec<_> = files.iter().map(|file| file.path.display()).collect();
    assert!(unlisted.is_empty(), "not in libraries.md: {unlisted:#?}");
}

#[test]
fn only_the_contract_is_public() {
    let lib = this_crate().read("src/lib.rs");
    let public: Vec<&str> = lib
        .lines()
        .filter_map(|l| l.trim().strip_prefix("pub mod "))
        .map(|m| m.trim_end_matches(';').trim())
        .filter(|m| !PUBLIC_MODULES.contains(m))
        .collect();
    assert!(
        public.is_empty(),
        "export types through `pub use` in lib.rs instead of making {public:?} public"
    );
}

#[test]
fn sip_and_media_keep_submodules_in_subdirectories() {
    let check_dir = |subdir: &str, allowed: &[&str]| -> Vec<String> {
        let dir = this_crate().path("src").join(subdir);
        let mut extra = Vec::new();
        for entry in fs::read_dir(&dir).expect("readable directory") {
            let path = entry.expect("directory entry").path();
            if path.is_file() && path.extension().is_some_and(|e| e == "rs") {
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if !allowed.contains(&name) {
                    extra.push(format!("{subdir}/{name} belongs in a subdirectory"));
                }
            }
        }
        extra
    };
    let mut offenders = check_dir("sip", &["mod.rs", "engine.rs", "incoming.rs"]);
    offenders.extend(check_dir("media", &["mod.rs", "sdp.rs", "rtcp.rs"]));
    assert!(offenders.is_empty(), "{offenders:#?}");
}
