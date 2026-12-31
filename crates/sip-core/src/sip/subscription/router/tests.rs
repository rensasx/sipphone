//! The router with a package that nobody has.

use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use super::*;
use crate::sip::subscription::package::Unsupported;
use crate::sip::transport::Peers;

const LINE: LineId = LineId::from_u128(1);

/// Notes what it is given; a body `gap` is one that others are missing before.
#[derive(Default)]
struct Notes(Mutex<Vec<String>>);

impl EventPackage for Notes {
    fn target(&self) -> &str {
        "101@pbx"
    }

    fn event(&self) -> &'static str {
        "dialog"
    }

    fn accepts(&self) -> &'static [&'static str] {
        &["text/notes", "text/more"]
    }

    fn heard(&self, notify: &NotifyBody) -> Result<Vec<Signal>, Unsupported> {
        let body = notify.of_type("text/notes")?.unwrap_or("nothing");
        let pending = if notify.is_pending { " pending" } else { "" };
        let mut notes = self.0.lock().expect("notes");
        // How many came in this dialog.
        let version = if notify.is_first { 0 } else { notes.len() };
        notes.push(format!("{version}: {body}{pending}"));
        Ok(if body == "gap" {
            vec![Signal::Known, Signal::Incomplete]
        } else {
            vec![Signal::Known]
        })
    }
}

struct Bench {
    router: Router,
    package: Arc<Notes>,
    signals: UnboundedReceiver<Signal>,
}

/// A router with one subscription: Call-ID `c`, our tag `us`.
fn bench() -> Bench {
    let (events, _) = unbounded_channel();
    let router = Router::new(LineTable::new(
        Peers::default(),
        events,
        crate::NetworkBackend::System,
    ));
    let package = Arc::new(Notes::default());
    let (sender, signals) = unbounded_channel();
    let about = Arc::clone(&package) as Arc<dyn EventPackage>;
    router.open("c", Watch::new(LINE, String::from("us"), about, sender));
    Bench {
        router,
        package,
        signals,
    }
}

/// The parts of a NOTIFY that decide where it goes.
struct Sent<'a> {
    call_id: &'a str,
    to_tag: &'a str,
    from_tag: &'a str,
    cseq: u32,
    event: &'a str,
    state: &'a str,
    content_type: &'a str,
    body: &'a str,
}

const FIRST: Sent<'static> = Sent {
    call_id: "c",
    to_tag: "us",
    from_tag: "pbx",
    cseq: 1,
    event: "dialog",
    state: "Subscription-State: active;expires=60\r\n",
    content_type: "text/notes",
    body: "one",
};

impl Bench {
    fn notify(&self, sent: &Sent<'_>) -> (u16, String) {
        let text = format!(
            "NOTIFY sip:us@192.0.2.9 SIP/2.0\r\nVia: SIP/2.0/UDP 192.0.2.1;branch=z9hG4bK1\r\nFrom: <sip:101@pbx>;tag={}\r\nTo: <sip:us@pbx>;tag={}\r\nCall-ID: {}\r\nCSeq: {} NOTIFY\r\nEvent: {}\r\n{}Content-Type: {}\r\nContent-Length: {}\r\n\r\n{}",
            sent.from_tag,
            sent.to_tag,
            sent.call_id,
            sent.cseq,
            sent.event,
            sent.state,
            sent.content_type,
            sent.body.len(),
            sent.body,
        );
        let request = Request::try_from(text.as_str()).expect("a request");
        let (status, headers) = self.router.answer(&request);
        let headers = headers.iter().map(ToString::to_string).collect();
        (status.code(), headers)
    }

    fn notes(&self) -> Vec<String> {
        self.package.0.lock().expect("notes").clone()
    }

    fn signals(&mut self) -> Vec<Signal> {
        std::iter::from_fn(|| self.signals.try_recv().ok()).collect()
    }
}

const OK: (u16, String) = (200, String::new());

#[tokio::test]
async fn a_notify_goes_to_the_package_and_what_it_means_to_the_task() {
    let mut bench = bench();
    assert_eq!(bench.notify(&FIRST), OK);
    let gap = Sent {
        cseq: 2,
        state: "Subscription-State: pending\r\n",
        body: "gap",
        ..FIRST
    };
    assert_eq!(bench.notify(&gap), OK);
    assert_eq!(bench.notes(), ["0: one", "1: gap pending"]);
    let signals = [
        Signal::Expires(60),
        Signal::Known,
        Signal::Known,
        Signal::Incomplete,
    ];
    assert_eq!(bench.signals(), signals);
}

#[tokio::test]
async fn an_unknown_event_gets_489_with_what_we_know() {
    let mut bench = bench();
    let (status, headers) = bench.notify(&Sent {
        event: "conference",
        ..FIRST
    });
    assert_eq!(status, 489);
    assert_eq!(headers, format!("Allow-Events: {ALLOWED_EVENTS}"));
    assert!(bench.notes().is_empty() && bench.signals().is_empty());
}

#[tokio::test]
async fn a_body_the_package_does_not_read_gets_415_with_what_it_does() {
    let mut bench = bench();
    let (status, headers) = bench.notify(&Sent {
        content_type: "text/html",
        ..FIRST
    });
    assert_eq!(status, 415);
    assert_eq!(headers, "Accept: text/notes, text/more");
    assert!(bench.signals().is_empty(), "it does not prolong anything");
}

#[tokio::test]
async fn only_the_dialog_of_the_subscription_is_heard() {
    let mut bench = bench();
    let state = "";
    assert_eq!(bench.notify(&Sent { state, ..FIRST }).0, 400);
    let call_id = "d";
    assert_eq!(bench.notify(&Sent { call_id, ..FIRST }).0, 481);
    let to_tag = "them";
    assert_eq!(bench.notify(&Sent { to_tag, ..FIRST }).0, 481);
    assert!(bench.notes().is_empty() && bench.signals().is_empty());

    // The first NOTIFY names the other end, also when it is faster than the 200.
    assert_eq!(bench.notify(&FIRST), OK);
    let from_tag = "stranger";
    let forked = Sent {
        from_tag,
        cseq: 2,
        ..FIRST
    };
    assert_eq!(bench.notify(&forked).0, 481);
    assert_eq!(bench.notes(), ["0: one"]);
}

#[tokio::test]
async fn the_200_names_the_other_end_too() {
    let bench = bench();
    bench.router.established("c", Some(&String::from("other")));
    assert_eq!(bench.notify(&FIRST).0, 481);
    let from_tag = "other";
    assert_eq!(bench.notify(&Sent { from_tag, ..FIRST }), OK);
}

#[tokio::test]
async fn an_old_notify_is_answered_and_not_read() {
    let bench = bench();
    for (cseq, body) in [(5, "five"), (5, "again"), (4, "late"), (6, "six")] {
        assert_eq!(
            bench.notify(&Sent {
                cseq,
                body,
                ..FIRST
            }),
            OK
        );
    }
    assert_eq!(bench.notes(), ["0: five", "1: six"]);
}

#[tokio::test]
async fn the_end_is_for_the_task_and_not_for_the_package() {
    let mut bench = bench();
    let state = "Subscription-State: terminated;reason=noresource\r\n";
    assert_eq!(bench.notify(&Sent { state, ..FIRST }), OK);
    assert!(bench.notes().is_empty());
    let ended = Signal::Ended {
        reason: Some(String::from("noresource")),
        resubscribe: crate::sip::message::subscription_state::Resubscribe::Never,
    };
    assert_eq!(bench.signals(), [ended]);
}

#[tokio::test]
async fn a_closed_subscription_takes_the_final_notify_without_reading_it() {
    let mut bench = bench();
    bench.router.close(String::from("c"));
    let state = "Subscription-State: terminated;reason=timeout\r\n";
    assert_eq!(bench.notify(&Sent { state, ..FIRST }), OK);
    assert!(bench.notes().is_empty() && bench.signals().is_empty());
    bench.router.forget("c");
    assert_eq!(bench.notify(&FIRST).0, 481);
}
