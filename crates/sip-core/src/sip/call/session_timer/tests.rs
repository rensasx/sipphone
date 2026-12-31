use super::*;

fn headers(session_expires: &str) -> Vec<Header> {
    vec![Header::SessionExpires(session_expires.to_owned().into())]
}

#[test]
fn session_expires_is_read_with_its_refresher() {
    assert_eq!(
        parse(&headers("1800;refresher=uas")),
        Some(Offer {
            secs: 1800,
            refresher_is_uac: Some(false)
        })
    );
    assert_eq!(
        parse(&headers("900")).map(|o| o.refresher_is_uac),
        Some(None)
    );
    assert_eq!(parse(&[]), None);
    let odd = parse(&headers("900; Refresher = UAS")).unwrap();
    assert_eq!(odd.refresher_is_uac, Some(false));
}

#[test]
fn a_call_we_placed_refreshes_unless_the_answer_names_the_far_end() {
    let timer = |value: &str| from_answer(&headers(value)).expect("timer");
    assert!(timer("1800;refresher=uac").we_refresh);
    assert!(!timer("1800;refresher=uas").we_refresh);
    assert!(timer("1800").we_refresh);
    assert_eq!(from_answer(&[]), None);
}

fn with_support(session_expires: &str) -> Vec<Header> {
    let mut headers = headers(session_expires);
    headers.push(Header::Supported("100rel, timer".into()));
    headers
}

fn agreed(verdict: Verdict) -> (String, SessionTimer) {
    let Verdict::Agreed(headers, timer) = verdict else {
        panic!("{verdict:?}");
    };
    let headers: Vec<_> = headers.iter().map(ToString::to_string).collect();
    (headers.join("|"), timer)
}

/// RFC 4028 section 9, table 2.
#[test]
fn a_caller_that_knows_timers_chooses_and_another_one_never_refreshes() {
    let (out, timer) = agreed(answer(&with_support("3600;refresher=uac"), 1800, None));
    assert_eq!(timer.interval, Duration::from_secs(1800));
    assert!(!timer.we_refresh);
    assert!(out.contains("Session-Expires: 1800;refresher=uac"), "{out}");
    assert!(out.contains("Require: timer"), "{out}");

    let (_, timer) = agreed(answer(&with_support("1800;refresher=uas"), 1800, None));
    assert!(timer.we_refresh);
    let (_, timer) = agreed(answer(&with_support("1800"), 1800, None));
    assert!(!timer.we_refresh, "left to us, the caller does it");

    let (out, timer) = agreed(answer(&headers("1800"), 1800, None));
    assert!(timer.we_refresh);
    assert!(
        out.contains("refresher=uas") && !out.contains("Require"),
        "{out}"
    );

    assert_eq!(answer(&headers("1800"), 0, None), Verdict::NoTimer);
    assert_eq!(answer(&[], 1800, None), Verdict::NoTimer);
}

#[test]
fn the_interval_is_never_longer_than_asked_and_never_shorter_than_allowed() {
    let interval = |asked: &str, own| agreed(answer(&with_support(asked), own, None)).1.interval;
    assert_eq!(interval("100", 1800), Duration::from_secs(100));
    assert_eq!(interval("1800", 30), Duration::from_secs(90));

    let mut wishes = with_support("1800");
    wishes.push(Header::MinSE("600".into()));
    let (_, timer) = agreed(answer(&wishes, 300, None));
    assert_eq!(timer.interval, Duration::from_secs(600));
    assert_eq!(timer.min_se, Some(600), "our own refreshes repeat it");

    let Verdict::TooShort(why) = answer(&with_support("60"), 1800, None) else {
        panic!("RFC 4028 section 6: refused");
    };
    assert_eq!(why[0].to_string(), "Min-SE: 90");
    assert_eq!(answer(&headers("60"), 1800, None), Verdict::NoTimer);
}

#[test]
fn a_refresh_that_names_nobody_leaves_the_roles_as_they_are() {
    let running = |we_refresh| SessionTimer {
        interval: Duration::from_secs(600),
        we_refresh,
        use_update: true,
        min_se: None,
    };
    for we_refresh in [true, false] {
        let (out, timer) = agreed(answer(
            &with_support("600"),
            1800,
            Some(running(we_refresh)),
        ));
        assert_eq!((timer.we_refresh, timer.use_update), (we_refresh, true));
        let refresher = if we_refresh {
            "refresher=uas"
        } else {
            "refresher=uac"
        };
        assert!(out.contains(refresher), "{out}");
    }
    let only_support = [Header::Supported("timer".into())];
    let (_, timer) = agreed(answer(&only_support, 1800, Some(running(false))));
    assert_eq!(timer, running(false), "no interval: the old one goes on");
    let (_, timer) = agreed(answer(&[], 1800, Some(running(true))));
    assert_eq!(timer, running(true));
    assert_eq!(answer(&[], 1800, Some(running(false))), Verdict::NoTimer);
}

#[test]
fn our_refreshes_keep_the_roles_and_follow_what_the_far_end_wants() {
    let timer = SessionTimer {
        interval: Duration::from_secs(300),
        we_refresh: false,
        use_update: true,
        min_se: None,
    };
    let text = |timer: SessionTimer| {
        let headers = timer.refresh_headers();
        let headers: Vec<_> = headers.iter().map(ToString::to_string).collect();
        headers.join("|")
    };
    assert_eq!(text(timer), "Session-Expires: 300;refresher=uas");
    let longer = timer.stretched(600).expect("longer");
    assert_eq!(
        text(longer),
        "Session-Expires: 600;refresher=uas|Min-SE: 600"
    );
    assert_eq!(longer.stretched(600), None, "it asks for nothing new");

    let now = longer
        .refreshed(&headers("900;refresher=uac"))
        .expect("a timer");
    assert_eq!(now.interval, Duration::from_secs(900));
    assert!(now.we_refresh && now.use_update);
    assert_eq!(now.min_se, Some(600));
    assert_eq!(now.refreshed(&[]), Some(now), "we go on");
    assert_eq!(timer.refreshed(&[]), None, "nobody waits for a refresh");
}

#[test]
fn the_refresher_acts_at_half_and_the_other_side_waits_almost_the_whole_interval() {
    let mine = SessionTimer {
        interval: Duration::from_secs(1800),
        we_refresh: true,
        use_update: false,
        min_se: None,
    };
    assert_eq!(mine.next_due(), Duration::from_secs(900));
    let theirs = SessionTimer {
        we_refresh: false,
        ..mine
    };
    assert_eq!(theirs.next_due(), Duration::from_secs(1800 - 32));
    let short = SessionTimer {
        interval: Duration::from_secs(90),
        we_refresh: false,
        use_update: false,
        min_se: None,
    };
    assert_eq!(short.next_due(), Duration::from_secs(60));
}

/// RFC 4028 section 7.4.
#[test]
fn the_longest_wish_of_all_servers_on_the_way_counts() {
    let mut headers = request_headers(100, None);
    for (wanted, least) in [(300, 300), (200, 300), (400, 400)] {
        ask_for_longer(&mut headers, 100, wanted);
        assert_eq!(min_se(&headers), Some(least));
        assert_eq!(parse(&headers).map(|offer| offer.secs), Some(least));
        assert_eq!(headers.len(), 3, "{headers:?}");
    }
}

/// RFC 4028 section 7.1.
#[test]
fn an_interval_below_its_own_minimum_is_refused() {
    let mut request = with_support("100");
    request.push(Header::MinSE("200".into()));
    let Verdict::TooShort(why) = answer(&request, 1800, None) else {
        panic!("it contradicts itself");
    };
    assert_eq!(min_se(&why), Some(200));
}
