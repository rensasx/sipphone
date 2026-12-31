//! Expert mode and the statistics windows: one per call, open until that call ends.

use super::super::*;
use crate::test_support::sample_statistics;
use sip_core::CallStatus;

fn event(state: &mut AppState, call_id: u64, event: CallEvent) {
    state.apply(AppAction::SipEvent(SipEvent::Call { call_id, event }));
}

fn report(state: &mut AppState, call_id: u64) {
    event(
        state,
        call_id,
        CallEvent::Statistics(Box::new(sample_statistics())),
    );
}

/// Call `call_id` comes in beside the ones in `others`, is answered and is now on screen.
fn active_call(state: &mut AppState, call_id: u64, others: &[u64]) {
    let incoming = CallEvent::Incoming {
        line_id: LineId::from_u128(1),
        number: format!("10{call_id}"),
        name: None,
        diverted_from: None,
    };
    event(state, call_id, incoming);
    let status = |id: u64| CallStatus {
        call_id: id,
        held: id != call_id,
        muted: false,
        recording: false,
        conference: false,
        silenced: false,
        deafened: false,
        organizer: false,
    };
    state.apply(AppAction::SipEvent(SipEvent::Calls(CallsState {
        current: Some(call_id),
        can_join: false,
        calls: others
            .iter()
            .copied()
            .chain([call_id])
            .map(status)
            .collect(),
    })));
    event(state, call_id, CallEvent::Answered);
}

fn expert() -> AppState {
    let mut state = AppState::new();
    state.apply(AppAction::ToggleExpertMode);
    state
}

fn open(state: &AppState) -> Vec<u64> {
    state.statistics_calls().collect()
}

#[test]
fn only_expert_mode_offers_the_window_and_turning_it_off_closes_it() {
    let mut state = AppState::new();
    active_call(&mut state, 1, &[]);
    assert!(!state.offers_statistics(), "off by default");
    state.apply(AppAction::ToggleStatistics);
    assert!(open(&state).is_empty());

    state.apply(AppAction::ToggleExpertMode);
    assert!(state.offers_statistics());
    assert!(open(&state).is_empty(), "only the button opens it");
    state.apply(AppAction::ToggleStatistics);
    assert_eq!(open(&state), [1]);
    state.apply(AppAction::ToggleExpertMode);
    assert!(open(&state).is_empty());
}

#[test]
fn a_call_never_opens_the_window_by_itself_and_without_a_call_there_is_none() {
    let mut state = expert();
    state.apply(AppAction::ToggleStatistics);
    active_call(&mut state, 1, &[]);
    report(&mut state, 1);
    assert!(open(&state).is_empty());
    assert_eq!(state.call_statistics(1), None);
}

#[test]
fn the_window_closes_when_its_call_ends_whoever_ends_it() {
    let far_end_hangs_up = |state: &mut AppState| {
        event(state, 1, CallEvent::Ended(CallEnd::RemoteHangup));
    };
    let we_hang_up = |state: &mut AppState| drop(state.apply(AppAction::HangupCall));
    let engine_dies = |state: &mut AppState| {
        let reason = String::from("gone");
        state.apply(AppAction::SipEvent(SipEvent::Stopped { reason }));
    };
    let ends: [&dyn Fn(&mut AppState); 3] = [&far_end_hangs_up, &we_hang_up, &engine_dies];
    for end in ends {
        let mut state = expert();
        active_call(&mut state, 1, &[]);
        state.apply(AppAction::ToggleStatistics);
        report(&mut state, 1);
        assert_eq!(state.call_statistics(1), Some(&sample_statistics()));
        end(&mut state);
        assert!(open(&state).is_empty());
        // A report that was still on its way brings nothing back.
        report(&mut state, 1);
        assert!(open(&state).is_empty());
        assert_eq!(state.statistics_interval(), None);
    }
}

#[test]
fn every_call_has_its_own_window_and_keeps_it_while_another_call_is_on_screen() {
    let mut state = expert();
    active_call(&mut state, 1, &[]);
    state.apply(AppAction::ToggleStatistics);
    active_call(&mut state, 2, &[1]);
    assert!(!state.shows_statistics(), "the button is about call 2 now");
    assert_eq!(open(&state), [1]);
    state.apply(AppAction::ToggleStatistics);
    assert_eq!(open(&state), [1, 2]);

    // Each window gets the figures of its own call and says who it is with.
    let mut second = sample_statistics();
    second.sip_call_id = String::from("second");
    report(&mut state, 1);
    event(&mut state, 2, CallEvent::Statistics(Box::new(second)));
    let id = |state: &AppState, call| state.call_statistics(call).map(|s| s.sip_call_id.clone());
    assert_eq!(id(&state, 1).as_deref(), Some("abc@pbx.example"));
    assert_eq!(id(&state, 2).as_deref(), Some("second"));
    assert_eq!(state.call_party(1), Some("101"));
    assert_eq!(state.call_party(2), Some("102"));

    // The held call ends in the background: only its window goes.
    event(&mut state, 1, CallEvent::Ended(CallEnd::RemoteHangup));
    assert_eq!(open(&state), [2]);
    state.apply(AppAction::CloseStatistics(2));
    assert!(open(&state).is_empty());
    assert!(matches!(state.call_state, CallState::Active { .. }));
}

#[test]
fn the_interval_is_a_fraction_of_seconds_and_only_counts_while_a_window_is_open() {
    let mut state = expert();
    active_call(&mut state, 1, &[]);
    assert_eq!(state.statistics_interval(), None);
    state.apply(AppAction::ToggleStatistics);
    assert_eq!(state.statistics_interval(), Some(Duration::from_secs(1)));
    state.statistics_interval_secs = 0.5;
    let half = Some(Duration::from_millis(500));
    assert_eq!(state.statistics_interval(), half);
    for nonsense in [-1.0, f64::NAN, f64::INFINITY] {
        state.statistics_interval_secs = nonsense;
        assert_eq!(state.statistics_interval(), Some(Duration::from_secs(1)));
    }
}

#[test]
fn both_settings_survive_the_config_file_and_old_files_get_the_defaults() {
    let mut state = expert();
    state.statistics_interval_secs = 0.5;
    let saved = toml::to_string(&state.to_persisted()).expect("serializable");
    let mut restored = AppState::new();
    restored.apply_persisted(toml::from_str(&saved).expect("readable"));
    assert!(restored.expert_mode);
    assert_eq!(restored.statistics_interval_secs, 0.5);

    let with = |line: &str| {
        let kept = saved.lines().filter(|l| {
            !l.starts_with("statistics_interval_secs") && !l.starts_with("expert_mode")
        });
        // Before the first table, so that it stays a top-level key.
        let text: Vec<&str> = std::iter::once(line).chain(kept).collect();
        let config: PersistedConfig = toml::from_str(&text.join("\n")).expect("readable");
        config.prefs
    };
    let old = with("");
    assert!(!old.expert_mode);
    assert_eq!(old.statistics_interval_secs, 1.0);
    let whole = with("statistics_interval_secs = 2");
    assert_eq!(
        whole.statistics_interval_secs, 2.0,
        "a whole number is fine too"
    );
}
