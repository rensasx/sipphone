//! Measures which module of a crate uses which, from the text of its sources.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use crate::sources::Source;

/// The names on the way to a module or an item, from the root of the crate.
type Names = Vec<String>;

/// Who uses whom, with one file where it can be seen.
pub type Uses = BTreeMap<(String, String), String>;

/// A re-export may lead to another one; more steps than this are a circle.
const MAX_REEXPORTS: usize = 16;

struct Module {
    file: String,
    /// What its `use` lines bind: the name here, and the path it stands for.
    bound: HashMap<String, Names>,
    /// Every path in the file, also those of the `use` lines.
    paths: Vec<Names>,
}

/// How the modules directly in `inside` (`""`: the crate itself) use each other. `files` are those of the
/// whole `src`. A name that is re-exported counts for the module it comes from. The file that
/// holds the modules together (`lib.rs`, `mod.rs`) is not measured: it knows them all.
pub fn module_uses(files: &[Source], inside: &str) -> Uses {
    let modules = files.iter().map(|file| {
        let words = words(&file.text);
        let shown = file.path.display().to_string();
        (names_of(&file.path), parse(&words, shown))
    });
    let modules: BTreeMap<Names, Module> = modules.collect();
    let inside: Names = inside
        .split('/')
        .filter(|name| !name.is_empty())
        .map(String::from)
        .collect();
    assert!(
        inside.is_empty() || modules.contains_key(&inside),
        "no module {inside:?}"
    );
    let part = |module: &Names| -> Option<String> {
        module.strip_prefix(inside.as_slice())?.first().cloned()
    };
    let mut uses = Uses::new();
    for (at, module) in &modules {
        let Some(user) = part(at) else { continue };
        for path in &module.paths {
            let used = home_of(&modules, at, path, 0).and_then(|home| part(&home));
            if let Some(used) = used.filter(|used| *used != user) {
                uses.entry((user.clone(), used))
                    .or_insert_with(|| module.file.clone());
            }
        }
    }
    uses
}

/// Fails when modules use each other, directly or in a circle.
pub fn assert_one_way(mut uses: Uses) {
    // What nobody uses, or uses nobody, is in no circle.
    loop {
        let users: BTreeSet<String> = uses.keys().map(|(user, _)| user.clone()).collect();
        let used: BTreeSet<String> = uses.keys().map(|(_, used)| used.clone()).collect();
        let before = uses.len();
        uses.retain(|(from, to), _| used.contains(from) && users.contains(to));
        if uses.len() == before {
            break;
        }
    }
    assert!(uses.is_empty(), "modules use each other: {uses:#?}");
}

/// The module that the file `path`, `src/..`, holds.
fn names_of(path: &Path) -> Names {
    let path = path.with_extension("");
    let names = path.iter().skip(1);
    let mut names: Names = names.map(|name| name.to_string_lossy().into()).collect();
    if matches!(
        names.last().map(String::as_str),
        Some("lib" | "main" | "mod")
    ) {
        names.pop();
    }
    names
}

/// The module that defines what `path` means in the module `at`; `None` for another crate and for
/// names of the language.
fn home_of(
    modules: &BTreeMap<Names, Module>,
    at: &Names,
    path: &[String],
    steps: usize,
) -> Option<Names> {
    assert!(steps < MAX_REEXPORTS, "{path:?} leads in a circle");
    let mut home = at.clone();
    let mut rest = path;
    let mut is_ours = false;
    while let Some((first, others)) = rest.split_first() {
        match first.as_str() {
            "crate" => home.clear(),
            "self" => {}
            "super" => {
                home.pop();
            }
            _ => break,
        }
        (rest, is_ours) = (others, true);
    }
    while let Some((name, others)) = rest.split_first() {
        let mut child = home.clone();
        child.push(name.clone());
        if modules.contains_key(&child) {
            (home, rest, is_ours) = (child, others, true);
            continue;
        }
        let bound = modules.get(&home).and_then(|module| module.bound.get(name));
        // `use time;` binds a name to itself, which leads nowhere.
        if let Some(target) = bound.filter(|target| target.first() != Some(name)) {
            let whole = [target.as_slice(), others].concat();
            return home_of(modules, &home, &whole, steps + 1);
        }
        // Not ours, unless something of ours has led here: an item of `home`.
        return (is_ours && bound.is_none()).then_some(home);
    }
    is_ours.then_some(home)
}

/// The names and signs of `text`, without comments, strings and characters.
fn words(text: &str) -> Vec<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut found = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let next = chars.get(at + 1).copied();
        match chars[at] {
            '/' if next == Some('/') => at = after(&chars, at, "\n"),
            '/' if next == Some('*') => at = after(&chars, at + 2, "*/"),
            'r' if matches!(next, Some('"' | '#')) => {
                let hashes = chars[at + 1..].iter().take_while(|c| **c == '#').count();
                if chars.get(at + 1 + hashes) == Some(&'"') {
                    let end = format!("\"{}", "#".repeat(hashes));
                    at = after(&chars, at + 2 + hashes, &end);
                } else {
                    // `r#name`
                    at += 2;
                }
            }
            '"' => at = after_quote(&chars, at + 1, '"'),
            '\'' if next == Some('\\') || chars.get(at + 2) == Some(&'\'') => {
                at = after_quote(&chars, at + 1, '\'');
            }
            ':' if next == Some(':') => {
                found.push(String::from("::"));
                at += 2;
            }
            c if c.is_alphanumeric() || c == '_' => {
                let name = chars[at..].iter();
                let name: String = name
                    .take_while(|c| c.is_alphanumeric() || **c == '_')
                    .collect();
                at += name.chars().count();
                found.push(name);
            }
            c => {
                if !c.is_whitespace() {
                    found.push(c.into());
                }
                at += 1;
            }
        }
    }
    found
}

/// Where the text goes on after the next `end`.
fn after(chars: &[char], from: usize, end: &str) -> usize {
    let end: Vec<char> = end.chars().collect();
    let found = chars[from..].windows(end.len()).position(|w| *w == end[..]);
    found.map_or(chars.len(), |at| from + at + end.len())
}

fn after_quote(chars: &[char], mut at: usize, quote: char) -> usize {
    while at < chars.len() && chars[at] != quote {
        at += if chars[at] == '\\' { 2 } else { 1 };
    }
    at + 1
}

fn parse(words: &[String], file: String) -> Module {
    let mut module = Module {
        file,
        bound: HashMap::new(),
        paths: Vec::new(),
    };
    let word = |at: usize| words.get(at).map_or("", String::as_str);
    let mut at = 0;
    while at < words.len() {
        if word(at) == "pub" && word(at + 1) == "(" {
            // `pub(in crate::sip)` says who may see it, and uses nothing.
            at += words[at..].iter().take_while(|w| *w != ")").count();
        } else if word(at) == "use" {
            at = use_tree(words, at + 1, &Names::new(), &mut module);
        } else if is_name(word(at)) {
            let mut path = vec![words[at].clone()];
            while word(at + 1) == "::" && is_name(word(at + 2)) {
                path.push(words[at + 2].clone());
                at += 2;
            }
            // A single name is in the `use` lines already, or belongs to this module.
            if path.len() > 1 {
                module.paths.push(path);
            }
        }
        at += 1;
    }
    module
}

fn is_name(word: &str) -> bool {
    word.starts_with(|c: char| c.is_alphabetic() || c == '_')
}

/// Reads one branch of a `use` line from `at` on, below `before`; returns where it ends.
fn use_tree(words: &[String], mut at: usize, before: &Names, module: &mut Module) -> usize {
    let mut path = before.clone();
    let mut name = None;
    while let Some(word) = words.get(at) {
        match word.as_str() {
            "{" => {
                while words.get(at).is_some_and(|word| word != "}") {
                    at = use_tree(words, at + 1, &path, module);
                }
                return at + 1;
            }
            "as" => {
                name = words.get(at + 1).cloned();
                at += 1;
            }
            "," | "}" | ";" => break,
            "self" if !path.is_empty() => {}
            word if is_name(word) => path.push(word.to_owned()),
            _ => {}
        }
        at += 1;
    }
    if path.len() > before.len() || words.get(at.wrapping_sub(1)).is_some_and(|w| w == "self") {
        if let Some(name) = name.or_else(|| path.last().cloned()) {
            module.bound.insert(name, path.clone());
        }
        module.paths.push(path);
    }
    at
}

#[cfg(test)]
mod tests;
