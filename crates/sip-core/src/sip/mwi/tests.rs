//! Which registrations get a mailbox subscription. That it runs and ends on the wire is in
//! `src/sip/tests/mailbox.rs` and `src/sip/tests/gaps.rs`.

use std::time::Duration;

use rsipstack::EndpointBuilder;
use tokio::sync::mpsc::unbounded_channel;

use super::*;
use crate::sip::line::LineTable;
use crate::sip::subscription::Router;
use crate::sip::transport::Peers;
use crate::{SipLine, Transport};

const LINE: LineId = LineId::from_u128(1);

fn params(username: &str) -> Arc<LineParams> {
    let mut line = SipLine::new_template(LINE, 1);
    line.domain = String::from("192.0.2.1");
    line.username = String::from(username);
    line.password = String::from("secret");
    line.has_password = true;
    // Without a socket such a request fails at once; TCP or TLS would dial.
    line.transport = Transport::Udp;
    Arc::new(LineParams::from_line(&line).expect("valid"))
}

/// Mailboxes on an endpoint without a socket: they ask, and nothing leaves the device.
fn mailboxes() -> Mailboxes {
    let (events, _) = unbounded_channel();
    let lines = LineTable::new(
        Peers::default(),
        events.clone(),
        crate::NetworkBackend::System,
    );
    let ctx = SubscriptionContext {
        endpoint: EndpointBuilder::new().build().inner,
        router: Router::new(lines.clone()),
        lines,
        stop_timeout: Duration::from_secs(1),
        notify_wait: Duration::from_secs(1),
    };
    Mailboxes::new(ctx, events)
}

const LIMIT: Duration = Duration::from_secs(5);
/// Every task that was started has had its turn.
const SETTLED: Duration = Duration::from_millis(50);
/// The task of one subscription and the one that waits for it.
const TASKS_OF_ONE: usize = 2;

/// The runtime of a test runs nothing but the subscriptions.
fn running() -> usize {
    let metrics = tokio::runtime::Handle::current().metrics();
    metrics.num_alive_tasks()
}

/// Waits until this many mailboxes are asked for, and sees that it stays so.
async fn runs(subscriptions: usize) {
    let expected = subscriptions * TASKS_OF_ONE;
    let reached = async {
        while running() != expected {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let in_time = tokio::time::timeout(LIMIT, reached).await;
    assert!(in_time.is_ok(), "{} tasks, not {expected}", running());
    tokio::time::sleep(SETTLED).await;
    assert_eq!(running(), expected);
}

#[tokio::test]
async fn a_registration_that_is_refreshed_keeps_its_one_subscription() {
    let mut mailboxes = mailboxes();
    let registration = CancellationToken::new();
    mailboxes.start(&params("alice"), &registration);
    mailboxes.start(&params("alice"), &registration);
    runs(1).await;
}

#[tokio::test]
async fn late_news_of_an_ended_registration_starts_nothing() {
    let mut mailboxes = mailboxes();
    let old = CancellationToken::new();
    old.cancel();
    mailboxes.start(&params("alice"), &old);
    // Even a task that ends at once may have sent its SUBSCRIBE first.
    assert!(!mailboxes.lines.is_running(LINE));

    mailboxes.start(&params("bob"), &CancellationToken::new());
    mailboxes.start(&params("alice"), &old);
    runs(1).await;
}

#[tokio::test]
async fn the_next_registration_of_a_line_asks_anew() {
    let mut mailboxes = mailboxes();
    let first = CancellationToken::new();
    mailboxes.start(&params("alice"), &first);
    runs(1).await;

    // The subscription ends with its registration, nobody has to say so here.
    first.cancel();
    runs(0).await;
    mailboxes.start(&params("bob"), &CancellationToken::new());
    runs(1).await;
}

#[tokio::test]
async fn a_line_that_stops_asks_no_more() {
    let mut mailboxes = mailboxes();
    mailboxes.start(&params("alice"), &CancellationToken::new());
    runs(1).await;
    mailboxes.stop(LINE);
    runs(0).await;
}
