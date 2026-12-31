//! Which missed calls count as returned.

use super::*;
use crate::state::AppState;
use crate::{AppAction, HistoryFilter};

const ANSWERED: u16 = 200;
const BUSY: u16 = 486;
const CANCELLED: u16 = 487;

/// A call on the PBX `pbx` that ended at `at`, which is its id too.
fn call(at: u64, direction: CallDirection, number: &str, code: u16) -> CallLogEntry {
    CallLogEntry {
        id: at,
        call_id: None,
        name_or_number: number.to_owned(),
        number: number.to_owned(),
        direction,
        duration_secs: 0,
        created_epoch: at,
        line_id: None,
        line_label: String::new(),
        sip_server: String::from("pbx"),
        transport: String::new(),
        srtp_used: String::new(),
        codec: String::new(),
        sip_status_code: code,
        hangup_reason: String::new(),
        jitter_ms: 0.0,
        packet_loss_pct: 0.0,
        rtt_ms: 0.0,
        recorded: false,
        recording_path: None,
        recording_exists: false,
        note: None,
    }
}

fn missed(at: u64, number: &str) -> CallLogEntry {
    call(at, CallDirection::Missed, number, CANCELLED)
}

fn dialled(at: u64, number: &str, code: u16) -> CallLogEntry {
    call(at, CallDirection::Outgoing, number, code)
}

/// The follow-up of the call missed at `missed_at`; `log` is written oldest first.
fn follow_up(mut log: Vec<CallLogEntry>, missed_at: u64) -> Option<(FollowUp, u64)> {
    log.reverse();
    callbacks(&log)
        .get(&missed_at)
        .map(|callback| (callback.follow_up, callback.at))
}

#[test]
fn only_a_later_call_to_the_same_number_returns_a_missed_one() {
    let log = vec![
        dialled(1, "102", ANSWERED),
        missed(2, "102"),
        dialled(3, "103", ANSWERED),
    ];
    assert_eq!(follow_up(log.clone(), 2), None);
    let mut returned = log;
    returned.push(dialled(4, "102@pbx.example", ANSWERED));
    assert_eq!(
        follow_up(returned.clone(), 2),
        Some((FollowUp::CalledBack, 4))
    );
    returned.reverse();
    assert_eq!(
        callbacks(&returned).len(),
        1,
        "only missed calls are marked"
    );
}

#[test]
fn the_first_answered_call_counts_and_until_then_the_latest_attempt() {
    let mut log = vec![missed(1, "102"), missed(2, "102")];
    log.push(dialled(3, "102", BUSY));
    log.push(dialled(4, "102", CANCELLED));
    assert_eq!(follow_up(log.clone(), 1), Some((FollowUp::NoAnswer, 4)));
    log.push(dialled(5, "102", ANSWERED));
    log.push(dialled(6, "102", ANSWERED));
    log.push(dialled(7, "102", BUSY));
    for missed_at in [1, 2] {
        let first = Some((FollowUp::CalledBack, 5));
        assert_eq!(follow_up(log.clone(), missed_at), first);
    }
}

#[test]
fn a_caller_who_got_through_later_needs_no_callback() {
    let log = vec![
        missed(1, "102"),
        call(2, CallDirection::Incoming, "102", ANSWERED),
        missed(3, "102"),
    ];
    assert_eq!(follow_up(log.clone(), 1), Some((FollowUp::CalledAgain, 2)));
    assert_eq!(follow_up(log, 3), None, "missed again since");
}

#[test]
fn a_phone_number_is_the_same_in_every_way_of_writing_it() {
    for written in [
        "+37060000001",
        "0 600 00001",
        "0037060000001",
        "(8-600) 00001",
    ] {
        let log = vec![
            missed(1, "+37060000001@sip.example"),
            dialled(2, written, ANSWERED),
        ];
        assert!(follow_up(log, 1).is_some(), "{written}");
    }
}

#[test]
fn an_extension_of_another_pbx_and_a_withheld_number_are_nobody_we_know() {
    let mut elsewhere = dialled(2, "102", ANSWERED);
    elsewhere.sip_server = String::from("other");
    assert_eq!(follow_up(vec![missed(1, "102"), elsewhere], 1), None);
    let log = vec![
        missed(1, "anonymous@anonymous.invalid"),
        call(2, CallDirection::Incoming, "Anonymous", ANSWERED),
    ];
    assert_eq!(follow_up(log, 1), None);
}

#[test]
fn the_filter_keeps_only_the_calls_still_to_be_returned() {
    let mut state = AppState::new();
    state.apply(AppAction::HistoryLoaded(vec![
        dialled(6, "104", BUSY),
        dialled(5, "102", ANSWERED),
        missed(4, "104"),
        missed(3, "103"),
        missed(2, "102"),
    ]));
    let ids = |filter| -> Vec<u64> {
        let found = state.history_matching(filter);
        found.iter().map(|(entry, _)| entry.id).collect()
    };
    assert_eq!(ids(HistoryFilter::Unreturned), [4, 3]);
    assert_eq!(
        ids(HistoryFilter::Missed),
        [4, 3, 2],
        "a returned call stays missed"
    );
}
