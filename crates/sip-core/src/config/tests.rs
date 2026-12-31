use super::*;

#[test]
fn request_timeout_defaults_to_five_seconds_and_is_clamped() {
    assert_eq!(
        EngineConfig::default().request_timeout,
        Duration::from_secs(5)
    );
    let secs = |n| {
        EngineConfig::default()
            .with_request_timeout_secs(n)
            .request_timeout
    };
    assert_eq!(secs(8), Duration::from_secs(8));
    assert_eq!(secs(0), Duration::from_secs(1));
    assert_eq!(secs(10_000), Duration::from_secs(64));
}

#[test]
fn max_calls_defaults_to_eight_and_is_clamped() {
    assert_eq!(EngineConfig::default().max_calls, 8);
    let calls = |n| EngineConfig::default().with_max_calls(n).max_calls;
    assert_eq!(calls(3), 3);
    assert_eq!(calls(0), 1);
    assert_eq!(calls(1_000), 32);
}

#[test]
fn the_statistics_interval_is_clamped() {
    let millis = |n| clamp_statistics_interval(Duration::from_millis(n)).as_millis();
    assert_eq!(
        [millis(0), millis(100), millis(500), millis(90_000)],
        [100, 100, 500, 60_000]
    );
}

#[test]
fn media_timeout_defaults_to_fifteen_seconds_and_is_clamped() {
    assert_eq!(
        EngineConfig::default().media_timeout,
        Duration::from_secs(15)
    );
    let secs = |n| {
        EngineConfig::default()
            .with_media_timeout_secs(n)
            .media_timeout
    };
    assert_eq!(secs(30), Duration::from_secs(30));
    assert_eq!(secs(0), Duration::from_secs(5));
    assert_eq!(secs(100_000), Duration::from_secs(300));
}

#[test]
fn a_conference_joins_three_calls_by_default_and_never_fewer_than_two() {
    assert_eq!(EngineConfig::default().max_conference_calls, 3);
    let calls = |n| {
        EngineConfig::default()
            .with_max_conference_calls(n)
            .max_conference_calls
    };
    assert_eq!(calls(5), 5);
    assert_eq!(calls(0), 2);
    assert_eq!(calls(1_000), 32);
}

#[test]
fn the_server_is_asked_every_ten_seconds_at_most() {
    let every = |secs| {
        EngineConfig::default()
            .with_server_check_secs(secs)
            .server_check_interval
    };
    assert_eq!(every(1), Duration::from_secs(10));
    assert_eq!(every(25), Duration::from_secs(25));
    assert_eq!(every(100_000), Duration::from_secs(300));
}

/// RFC 4028 section 4.
#[test]
fn a_session_is_never_shorter_than_the_rfc_allows() {
    let clamped = [0, 1, 89, 90, 1800].map(clamp_session_timer_secs);
    assert_eq!(clamped, [0, 90, 90, 90, 1800]);
}

#[test]
fn the_private_key_is_not_in_the_debug_text() {
    let config = EngineConfig {
        tls_client_identity: Some((b"CERT".to_vec(), b"KEY".to_vec())),
        ..EngineConfig::default()
    };
    let text = format!("{config:?}");
    assert!(text.contains("redacted"), "{text}");
    let key = format!("{:?}", b"KEY");
    assert!(!text.contains(&key) && !text.contains("KEY"), "{text}");
}
