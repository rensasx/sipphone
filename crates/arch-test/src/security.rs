//! What no code of the application may do, whoever writes it: rules that need no knowledge of the
//! crate they look at.

use crate::rules::{assert_unused, is_os_file};
use crate::sources::{CrateDir, Source};

/// A field with one of these in its name holds something that must not reach a log.
const SECRET_NAMES: &[&str] = &[
    "password",
    "passphrase",
    "secret",
    "private_key",
    "master_key",
    "client_identity",
    "token",
    "pwd",
];

/// Types that `Debug` prints as they are. A type of our own hides its secret by itself.
const PLAIN_TYPES: &[&str] = &["String", "str", "u8"];

/// Turning off the check of certificates, and running a shell with text put together here.
const BANNED: &[&str] = &[
    "danger_accept_invalid",
    "Command::new(\"sh\"",
    "Command::new(\"bash\"",
    "Command::new(\"cmd\"",
    "Command::new(\"powershell\"",
    "Command::new(\"osascript\"",
];

/// How a statement of SQL begins.
const SQL: &[&str] = &[
    "SELECT ", "INSERT ", "UPDATE ", "DELETE ", "PRAGMA ", "ALTER ", "CREATE ", "DROP ",
];

pub fn secrets_have_no_derived_debug(dir: &CrateDir) {
    let mut offenders = Vec::new();
    for Source { path, text } in dir.production("src") {
        for (name, field) in debugged_secrets(&text) {
            offenders.push(format!("{}: `{name}` shows `{field}`", path.display()));
        }
    }
    assert!(
        offenders.is_empty(),
        "write `Debug` by hand and print `<redacted>`: {offenders:#?}"
    );
}

/// The types in `text` that derive `Debug`, each with a field that holds a secret as plain text.
fn debugged_secrets(text: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    // The words of the last attribute, and the type we are in when its `Debug` is a derived one.
    let (mut derives, mut inside) = (String::new(), None);
    for line in text.lines() {
        let code = line.trim();
        if line.starts_with('}') {
            inside = None;
        }
        if let Some(name) = &inside {
            let field = code.split_once("//").map_or(code, |(code, _)| code);
            // `password: String` of a struct, `Password(String)` of an enum.
            let named = field.split_once([':', '(', '{']);
            let is_secret = named.is_some_and(|(name, kind)| {
                let name = snake_case(name.rsplit(' ').next().unwrap_or(name));
                SECRET_NAMES.iter().any(|secret| name.contains(secret))
                    && kind
                        .split(|c: char| !c.is_alphanumeric())
                        .any(|word| PLAIN_TYPES.contains(&word))
            });
            if is_secret {
                found.push((String::clone(name), field.to_owned()));
            }
        } else if code.starts_with("#[derive(") || !derives.is_empty() && !derives.contains(')') {
            derives.push_str(code);
        } else if let Some(name) = type_name(code) {
            inside = (derives.contains("Debug") && code.ends_with('{')).then_some(name);
            derives.clear();
        } else if !code.starts_with("#[") && !code.starts_with("//") {
            derives.clear();
        }
    }
    found
}

/// `Login` of `pub(super) struct Login<'a> {`.
fn type_name(code: &str) -> Option<String> {
    let mut words = code.split(|c: char| !c.is_alphanumeric() && c != '_');
    words.find(|word| ["struct", "enum"].contains(word))?;
    words.next().map(str::to_owned)
}

fn snake_case(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_uppercase() {
            out.push('_');
        }
        out.extend(c.to_lowercase());
    }
    out
}

pub fn nothing_dangerous_is_used(dir: &CrateDir) {
    let files = dir.production("src");
    assert_unused(&files, BANNED);
    let offenders: Vec<_> = files
        .iter()
        .filter(|file| formats_sql(&file.text))
        .map(|file| file.path.display())
        .collect();
    assert!(
        offenders.is_empty(),
        "bind the values of a statement, do not write them into it: {offenders:#?}"
    );
}

fn formats_sql(text: &str) -> bool {
    text.split("format!(").skip(1).any(|call| {
        let words = call.trim_start().trim_start_matches(['r', '#', '"']);
        let words = words.trim_start().trim_start_matches('\\').trim_start();
        SQL.iter().any(|begin| words.starts_with(begin))
    })
}

/// What the compiler cannot check is checked by people, so it stands in few places: beside the
/// functions of an OS, which cannot be called without it.
pub fn unsafe_code_stays_in_os_files(dir: &CrateDir) {
    let mut files = dir.production("src");
    files.retain(|file| !is_os_file(file));
    assert_unused(
        &files,
        &["unsafe {", "unsafe fn", "unsafe impl", "unsafe extern"],
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_in_a_debugged_type_is_found() {
        let text = "#[derive(Clone, Debug)]\npub struct Login {\n    pub user: String,\n    pub password: String,\n}\n\n\
                    #[derive(\n    Debug,\n    Clone,\n)]\n/// Words.\n#[serde(default)]\nenum Typed {\n    Name(String),\n    NewPassword(String),\n}\n";
        let found = debugged_secrets(text);
        let types: Vec<&str> = found.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(types, ["Login", "Typed"]);
    }

    #[test]
    fn a_type_that_hides_it_is_not() {
        for text in [
            "#[derive(Clone)]\nstruct Login {\n    password: String,\n}\n",
            "#[derive(Debug)]\nstruct Login {\n    password: SecretText,\n    has_password: bool,\n}\n",
            "#[derive(Debug)]\nstruct Other;\nstruct Login {\n    password: String,\n}\n",
        ] {
            assert!(debugged_secrets(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn values_in_a_statement_are_found() {
        assert!(formats_sql(
            "conn.execute(&format!(\n    \"DELETE FROM calls WHERE id = {id}\"\n))"
        ));
        assert!(!formats_sql(
            "format!(\"call-{id}\"); \"DELETE FROM calls WHERE id = ?1\""
        ));
    }
}
