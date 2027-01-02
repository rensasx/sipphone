//! What `config.toml` keeps.

use super::*;

#[test]
fn persisted_config_toml_round_trip() {
    let state = AppState::new();
    let cfg = state.to_persisted();
    let serialized = toml::to_string_pretty(&cfg).expect("serialize config");
    let parsed: PersistedConfig = toml::from_str(&serialized).expect("deserialize config");
    assert_eq!(parsed.version, cfg.version);
    assert_eq!(parsed.prefs.language, cfg.prefs.language);
    assert_eq!(
        parsed.prefs.separate_console_window,
        cfg.prefs.separate_console_window
    );
    assert_eq!(parsed.prefs.history_retention, cfg.prefs.history_retention);
    assert_eq!(
        parsed.prefs.lock_retention_settings,
        cfg.prefs.lock_retention_settings
    );
}

#[test]
fn the_period_of_the_history_can_be_changed_unless_config_locks_it() {
    let saved = toml::to_string_pretty(&AppState::new().to_persisted()).expect("serialize");
    // What an earlier version wrote no longer locks anything.
    let old = saved.replace(
        "lock_retention_settings = false",
        "show_retention_settings = false",
    );
    let parsed: PersistedConfig = toml::from_str(&old).expect("old config still loads");
    assert!(!parsed.prefs.lock_retention_settings);

    let locked = saved.replace(
        "lock_retention_settings = false",
        "lock_retention_settings = true",
    );
    let mut state = AppState::new();
    state.apply_persisted(toml::from_str(&locked).expect("locked config loads"));
    assert!(state.lock_retention_settings);
}
