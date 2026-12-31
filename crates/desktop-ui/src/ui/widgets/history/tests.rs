use super::*;
use app_core::Language;

fn entry(code: u16, direction: CallDirection) -> CallLogEntry {
    CallLogEntry {
        id: 1,
        name_or_number: String::from("1001"),
        number: String::from("1001"),
        direction,
        duration_secs: 0,
        created_epoch: 0,
        line_id: None,
        line_label: String::new(),
        sip_server: String::new(),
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
        call_id: None,
        note: None,
    }
}

#[test]
fn every_outcome_has_a_word_in_both_languages() {
    let en = i18n::strings(Language::En);
    let lt = i18n::strings(Language::Lt);
    let cases = [
        (200, CallDirection::Outgoing, "Answered", Outcome::Good),
        (486, CallDirection::Outgoing, "Busy", Outcome::Bad),
        (
            480,
            CallDirection::Missed,
            "Do not disturb",
            Outcome::Neutral,
        ),
        (603, CallDirection::Missed, "Declined", Outcome::Bad),
        (487, CallDirection::Missed, "Missed", Outcome::Bad),
        (
            487,
            CallDirection::Incoming,
            "Answered elsewhere",
            Outcome::Neutral,
        ),
        (487, CallDirection::Outgoing, "Cancelled", Outcome::Neutral),
        (500, CallDirection::Incoming, "Failed", Outcome::Bad),
    ];
    for (code, direction, word, outcome) in cases {
        let log = entry(code, direction);
        assert_eq!(call_status(&log, en), (word, outcome), "{code}");
        assert_ne!(call_status(&log, lt).0, word);
    }
}

#[test]
fn the_call_start_is_the_end_minus_the_talk_time() {
    let mut log = entry(200, CallDirection::Outgoing);
    log.created_epoch = 1_700_000_000;
    let ended = call_started(&log);
    log.duration_secs = 3600;
    assert_ne!(call_started(&log), ended);
    assert_eq!(call_started(&log).len(), "2023-11-14 22:13".len());
}

#[test]
fn a_callback_tells_its_time_and_the_date_only_on_another_day() {
    let mut log = entry(487, CallDirection::Missed);
    log.created_epoch = 1_700_000_000;
    let callback = |follow_up, at| Callback { follow_up, at };
    for language in [Language::En, Language::Lt] {
        let s = i18n::strings(language);
        let soon = callback_text(&log, callback(FollowUp::CalledBack, log.created_epoch), s);
        assert!(soon.contains(s.called_back));
        assert!(!soon.contains("2023"), "{soon}");
        let next_week = log.created_epoch + 7 * 24 * 60 * 60;
        let later = callback_text(&log, callback(FollowUp::NoAnswer, next_week), s);
        assert!(later.contains(s.called_back_no_answer));
        assert!(later.contains("2023-11-2"), "{later}");
    }
}
