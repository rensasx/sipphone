//! A NOTIFY that is faster than the answer to its SUBSCRIBE.

use super::*;

/// RFC 6665 section 4.1.2.4: the NOTIFY may overtake the answer to its SUBSCRIBE.
#[tokio::test]
async fn a_notify_before_the_200_reaches_its_package() {
    let pbx = FakePbx::start(PASSWORD).await;
    pbx.knobs.lock().expect("knobs").notify_first = Some("early");
    let (_engine, mut events) = started(&pbx, line(&pbx, PASSWORD)).await;
    assert_eq!(next_blf(&mut events).await, (Presence::Ringing, None));
    assert!(pbx.wait_answer(1).await[0].starts_with("SIP/2.0 200"));
    // The 200 that comes later belongs to the same dialog.
    pbx.notify(Some("confirmed"), None).await;
    assert_eq!(next_blf(&mut events).await, (Presence::Busy, None));
}
