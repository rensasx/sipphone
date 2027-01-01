//! No private data in what is published: addresses, names and numbers in the repository are the ones
//! that standards keep for examples, never those of a real server or person.

use std::fs;
use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::Path;

use crate::sources::CrateDir;

/// What is published and written by us. `vendor/` holds the code of others.
const PUBLISHED: &[&str] = &[
    "README.md",
    "FEATURES.md",
    "CHANGELOG.md",
    "Cargo.toml",
    "clippy.toml",
    ".gitignore",
    ".github",
    "crates",
    "scripts",
];

/// Words only the owner may know, one on a line: they stand in the private repository, because a list of
/// them here would publish them. A public clone has no such file.
const PRIVATE_WORDS: &str = "docs/private-words.txt";

/// Real names end so; `line.local` and `mod.rs` are code.
const TOP_DOMAINS: &[&str] = &[
    "com", "net", "org", "lt", "lv", "ee", "eu", "pl", "de", "uk", "ru", "biz", "cloud",
];

/// Names of standards and tools that everybody may see.
const PUBLIC_HOSTS: &[&str] = &[
    "wixtoolset.org",
    "www.w3.org",
    "www.ecma-international.org",
    "www.apple.com",
    "github.com",
    "img.shields.io",
    "raw.githubusercontent.com",
];

/// RFC 2606 keeps these, and what is below them, for examples.
const EXAMPLE_HOSTS: &[&str] = &["example.com", "example.net", "example.org"];

/// A number with so many zeros in a row is seen to be made up.
const MADE_UP: &str = "00000";
const PHONE_DIGITS: std::ops::RangeInclusive<usize> = 7..=15;

/// `root`: the folder of the workspace.
pub fn nothing_private_is_published(root: &CrateDir) {
    let words = private_words(&root.path(PRIVATE_WORDS));
    let mut offenders = Vec::new();
    for published in PUBLISHED {
        look_into(&root.path(published), &words, &mut offenders);
    }
    assert!(
        offenders.is_empty(),
        "use 192.0.2.x, 2001:db8::x, *.example and +37060000001 in place of real data: {offenders:#?}"
    );
}

fn private_words(list: &Path) -> Vec<String> {
    if !list.exists() {
        return Vec::new();
    }
    let text = fs::read_to_string(list).expect("readable list of private words");
    let words = text.lines().map(|line| line.trim().to_lowercase());
    words
        .filter(|word| !word.is_empty() && !word.starts_with('#'))
        .collect()
}

fn look_into(path: &Path, words: &[String], offenders: &mut Vec<String>) {
    if path.is_dir() {
        for entry in fs::read_dir(path).expect("readable directory") {
            look_into(&entry.expect("directory entry").path(), words, offenders);
        }
        return;
    }
    let bytes = fs::read(path).unwrap_or_else(|err| panic!("{}: {err}", path.display()));
    // A picture or a compiled file has no lines to look at.
    let Ok(text) = String::from_utf8(bytes) else {
        return;
    };
    for (line, found) in private_data(&text, words) {
        offenders.push(format!("{}:{line}: {found}", path.display()));
    }
}

/// The private data in `text`, each with the number of its line.
fn private_data(text: &str, words: &[String]) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    let mut before = "";
    for (at, line) in text.lines().enumerate() {
        // `RFC 3261 section 13.3.1.4` looks like an address, also at the start of the next line.
        let names_section = [before, line]
            .iter()
            .any(|line| line.contains("ection") || line.contains('§'));
        let mut told = real_hosts(line);
        told.extend(real_numbers(line));
        told.extend(home_folders(line));
        if !names_section {
            told.extend(real_addresses(line));
        }
        let lower = line.to_lowercase();
        told.extend(words.iter().filter(|word| lower.contains(*word)).cloned());
        found.extend(told.into_iter().map(|what| (at + 1, what)));
        before = line;
    }
    found
}

/// The longest pieces of `line` made of what `belongs` accepts, without the dots around them.
fn pieces(line: &str, belongs: fn(char) -> bool) -> impl Iterator<Item = &str> {
    line.split(move |c| !belongs(c))
        .map(|piece| piece.trim_matches('.'))
        .filter(|piece| !piece.is_empty())
}

fn real_addresses(line: &str) -> Vec<String> {
    let v4 = pieces(line, |c| c.is_ascii_digit() || c == '.')
        .filter(|piece| piece.parse().is_ok_and(is_real_v4));
    let v6 = pieces(line, |c| c.is_ascii_hexdigit() || c == ':')
        .filter(|piece| piece.parse().is_ok_and(is_real_v6));
    v4.chain(v6).map(str::to_owned).collect()
}

fn is_real_v4(ip: Ipv4Addr) -> bool {
    let is_reserved = ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_documentation()
        || ip.is_multicast()
        || matches!(
            ip.octets(),
            [0 | 255, ..] | [100, 64..=127, ..] | [192, 0, 0, _]
        );
    !is_reserved
}

/// A global unicast address (RFC 4291 section 2.4) that is not kept for examples (RFC 3849).
fn is_real_v6(ip: Ipv6Addr) -> bool {
    let [first, second, ..] = ip.segments();
    first & 0xe000 == 0x2000 && (first, second) != (0x2001, 0x0db8)
}

fn real_hosts(line: &str) -> Vec<String> {
    let names = pieces(line, |c| c.is_ascii_alphanumeric() || ".-_".contains(c));
    let is_real = |name: &&str| {
        let name = name.to_ascii_lowercase();
        let ends_so = name.rsplit_once('.').map(|(_, end)| end);
        let is_example = EXAMPLE_HOSTS.iter().any(|example| {
            let below = name.strip_suffix(example);
            below.is_some_and(|below| below.is_empty() || below.ends_with('.'))
        });
        ends_so.is_some_and(|end| TOP_DOMAINS.contains(&end))
            && !is_example
            && !PUBLIC_HOSTS.contains(&name.as_str())
    };
    names.filter(is_real).map(str::to_owned).collect()
}

/// Numbers of the international form, `+370 (600) 00-001` or `0037060000001`.
fn real_numbers(line: &str) -> Vec<String> {
    let starts = line.match_indices(['+', '0']).filter_map(|(at, sign)| {
        let is_inside = line[..at].ends_with(|c: char| c.is_ascii_alphanumeric());
        let rest = match sign {
            "+" => &line[at + 1..],
            _ if is_inside => return None,
            _ => line[at..].strip_prefix("00")?,
        };
        rest.starts_with(|c| matches!(c, '1'..='9')).then_some(rest)
    });
    let numbers = starts.map(|rest| {
        let written = rest
            .chars()
            .take_while(|c| c.is_ascii_digit() || " ()-".contains(*c));
        written.filter(char::is_ascii_digit).collect::<String>()
    });
    numbers
        .filter(|number| PHONE_DIGITS.contains(&number.len()) && !number.contains(MADE_UP))
        .collect()
}

/// The folder of a user tells who works on the project.
fn home_folders(line: &str) -> Vec<String> {
    let folders = ["/Users/", "/home/"].into_iter().flat_map(|homes| {
        let names = line.split(homes).skip(1);
        names.map(move |rest| {
            let name = rest.chars().take_while(|c| c.is_ascii_alphanumeric());
            (homes, name.collect::<String>())
        })
    });
    folders
        .filter(|(_, name)| !name.is_empty())
        .map(|(homes, name)| format!("{homes}{name}"))
        .collect()
}

#[cfg(test)]
mod tests;
