//! Brings `config.toml` and `lines.toml` of another version of the app to the one this version
//! writes: a key that is missing gets its default, and a value that means nothing here is ignored
//! and becomes the default. A key that means nothing to this version goes; the copy of the old
//! file keeps it. No I/O.

use serde::Serialize;
use serde::de::DeserializeOwned;
use sip_core::{LineId, SipLine, SrtpMode};
use toml::{Table, Value};
use zeroize::Zeroizing;

use crate::models::{PersistedConfig, PersistedLines};
use crate::state::AppState;
use crate::{AppError, AppResult};

const VERSION: &str = "version";
const LINES: &str = "lines";
/// The passwords of a line are no part of its schema, and stay (`storage/secrets.rs`).
const LINE_SECRETS: &[&str] = &["password"];

/// A file as this version writes it.
pub(crate) struct Upgraded {
    /// May hold passwords, like the file it comes from.
    pub(crate) text: Zeroizing<String>,
    /// The keys whose value was replaced by the default. Never the values: they may be private.
    pub(crate) reset: Vec<String>,
}

/// `Ok(None)`: the file is as this version writes it. An error: it is not TOML at all.
pub(crate) fn config(raw: &str) -> AppResult<Option<Upgraded>> {
    let stored: Table = toml::from_str(raw)?;
    let defaults = table_of(&AppState::new().to_persisted())?;
    let mut table = stored.clone();
    let reset = complete::<PersistedConfig>(&mut table, &defaults);
    let known = known::<PersistedConfig>(&table)?;
    drop_unknown(&mut table, &known, &[]);
    finish(&stored, table, reset, &defaults)
}

/// The same for `lines.toml`, line by line, so that one odd value never costs the other lines.
pub(crate) fn lines(raw: &str) -> AppResult<Option<Upgraded>> {
    let stored: Table = toml::from_str(raw)?;
    let defaults = table_of(&AppState::new().to_persisted_lines())?;
    let mut table = stored.clone();
    let mut reset = Vec::new();
    if let Some(Value::Array(entries)) = table.get_mut(LINES) {
        for (index, entry) in entries.iter_mut().enumerate() {
            let Value::Table(line) = entry else {
                continue;
            };
            let found = complete::<SipLine>(line, &default_line(index)?);
            reset.extend(found.iter().map(|key| format!("{LINES}[{index}].{key}")));
        }
        let before = entries.len();
        entries.retain(Value::is_table);
        if entries.len() < before {
            reset.push(String::from(LINES));
        }
    }
    reset.extend(complete::<PersistedLines>(&mut table, &defaults));
    let known = known::<PersistedLines>(&table)?;
    drop_unknown(&mut table, &known, LINE_SECRETS);
    finish(&stored, table, reset, &defaults)
}

/// What a line gets for a key that is missing or means nothing here. How the line wanted its calls
/// encrypted is then unknown, so they are not let through unencrypted.
fn default_line(index: usize) -> AppResult<Table> {
    let mut line = SipLine::new_template(LineId::now_v7(), index + 1);
    line.srtp = SrtpMode::Mandatory;
    table_of(&line)
}

fn table_of<T: Serialize>(value: &T) -> AppResult<Table> {
    Ok(Table::try_from(value)?)
}

/// Makes `table` readable as a `T` and names the keys whose value had to go.
fn complete<T: DeserializeOwned>(table: &mut Table, defaults: &Table) -> Vec<String> {
    for (key, value) in defaults {
        if !table.contains_key(key) {
            table.insert(key.clone(), value.clone());
        }
    }
    if is_readable::<T>(table) {
        return Vec::new();
    }
    let unusable: Vec<String> = table
        .iter()
        .filter(|(key, value)| {
            let mut alone = defaults.clone();
            alone.insert((*key).clone(), (*value).clone());
            !is_readable::<T>(&alone)
        })
        .map(|(key, _)| key.clone())
        .collect();
    for key in &unusable {
        match defaults.get(key) {
            Some(value) => table.insert(key.clone(), value.clone()),
            None => table.remove(key),
        };
    }
    unusable
}

fn is_readable<T: DeserializeOwned>(table: &Table) -> bool {
    table.clone().try_into::<T>().is_ok()
}

/// `table` as this version would write it: the keys that mean something to it.
fn known<T: Serialize + DeserializeOwned>(table: &Table) -> AppResult<Table> {
    table_of(&table.clone().try_into::<T>()?)
}

/// Removes, at every depth, the keys that `known` does not have, other than those in `keep`.
fn drop_unknown(table: &mut Table, known: &Table, keep: &[&str]) {
    table.retain(|key, _| known.contains_key(key) || keep.contains(&key));
    for (key, value) in table.iter_mut() {
        match (value, known.get(key)) {
            (Value::Table(inner), Some(Value::Table(known))) => drop_unknown(inner, known, keep),
            (Value::Array(entries), Some(Value::Array(known))) => {
                for pair in entries.iter_mut().zip(known) {
                    if let (Value::Table(inner), Value::Table(known)) = pair {
                        drop_unknown(inner, known, keep);
                    }
                }
            }
            _ => {}
        }
    }
}

/// Stamps the version. Nothing to do when that and everything else is as it was stored.
fn finish(
    stored: &Table,
    mut table: Table,
    reset: Vec<String>,
    defaults: &Table,
) -> AppResult<Option<Upgraded>> {
    if let Some(version) = defaults.get(VERSION) {
        table.insert(String::from(VERSION), version.clone());
    }
    if table == *stored {
        return Ok(None);
    }
    let text = Zeroizing::new(toml::to_string_pretty(&table).map_err(AppError::from)?);
    Ok(Some(Upgraded { text, reset }))
}

#[cfg(test)]
mod tests;
