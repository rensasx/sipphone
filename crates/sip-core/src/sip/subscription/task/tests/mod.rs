//! What follows from everything that can go wrong.

use rsipstack::EndpointBuilder;
use rsipstack::sip::Response;
use tokio::sync::mpsc::UnboundedReceiver;

use super::*;
use crate::contract::EventSender;
use crate::sip::blf::{Lamps, PickupTargets};
use crate::sip::line::LineTable;
use crate::sip::lists::Lists;
use crate::sip::message::capabilities::ALLOWED_EVENTS;
use crate::sip::message::subscription_state::SubscriptionState;
use crate::sip::mwi::Mailboxes;
use crate::sip::subscription::Router;
use crate::sip::subscription::subscribe::refused;
use crate::sip::transport::Peers;
use crate::{Inbound, LineId, ListUpdate, PbxList, SipEvent, SipLine};

/// Long after everything a subscription decides by itself.
const PLANNED: Duration = Duration::from_secs(100_000);

const LINE: LineId = LineId::from_u128(1);

/// Every kind of subscription, and how its rows begin.
const KINDS: [(&str, Kind); 9] = [
    ("lamp", Kind::Lamp),
    ("reachability", Kind::Reachability),
    ("mailbox", Kind::Mailbox),
    ("own extension", Kind::OwnExtension),
    ("parking list", Kind::Parking),
    ("parking list over TCP", Kind::ParkingOverTcp),
    ("parking list of a TCP line", Kind::ParkingOfTcpLine),
    ("list of who can be reached", Kind::Presence),
    ("the same under its other name", Kind::PresenceSecondName),
];

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Lamp,
    Reachability,
    Mailbox,
    OwnExtension,
    Parking,
    ParkingOverTcp,
    ParkingOfTcpLine,
    Presence,
    PresenceSecondName,
}

/// How far the subscription is when it happens.
#[derive(Clone, Copy)]
struct Phase {
    name: &'static str,
    established: bool,
    /// The time that the PBX granted is not over.
    valid: bool,
    /// The PBX has sent the state (a list is told so).
    heard: bool,
}

const PHASES: [Phase; 3] = [
    Phase {
        name: "new",
        established: false,
        valid: false,
        heard: false,
    },
    Phase {
        name: "running",
        established: true,
        valid: true,
        heard: true,
    },
    Phase {
        name: "lapsed",
        established: true,
        valid: false,
        heard: false,
    },
];

struct Bench {
    subscription: Subscription,
    events: UnboundedReceiver<SipEvent>,
    lines: LineTable,
}

fn params(transport: Transport) -> Arc<LineParams> {
    let mut line = SipLine::new_template(LINE, 1);
    line.domain = String::from("pbx");
    line.username = String::from("alice");
    line.password = String::from("secret");
    line.has_password = true;
    line.transport = transport;
    Arc::new(LineParams::from_line(&line).expect("valid"))
}

impl Bench {
    fn new(kind: Kind, phase: Phase) -> Self {
        let (events, received) = unbounded_channel();
        let lines = LineTable::new(
            Peers::default(),
            events.clone(),
            crate::NetworkBackend::System,
        );
        let mut subscription = subscription_to(kind, &lines, events);
        if phase.established {
            subscription.dialog.remote_tag = Some(String::from("pbx"));
        }
        let now = Instant::now();
        subscription.valid_until = phase.valid.then(|| now + Duration::from_secs(60));
        if phase.heard && is_list(kind) {
            subscription.heard(Signal::Known);
        }
        lines.check_way_back(LINE);
        let mut bench = Self {
            subscription,
            events: received,
            lines,
        };
        bench.told();
        bench
    }

    /// What the application was told since the last time.
    fn told(&mut self) -> Vec<String> {
        let mut told = Vec::new();
        while let Ok(event) = self.events.try_recv() {
            told.push(match event {
                SipEvent::Blf {
                    target,
                    presence,
                    note,
                    ..
                } => format!("{target} {presence:?} ({})", note.unwrap_or_default()),
                SipEvent::List { list, update, .. } => match update {
                    ListUpdate::Unavailable => format!("{list:?} unavailable"),
                    ListUpdate::WithoutPresence => format!("{list:?} without presence"),
                    ListUpdate::Members { .. } => format!("{list:?} members"),
                },
                SipEvent::Inbound { inbound, .. } => format!("line {inbound:?}"),
                other => format!("{other:?}"),
            });
        }
        told
    }

    /// What `happens` leads to: when it asks again, in which dialog, for what, and what it told.
    fn after(&mut self, happens: impl FnOnce(&mut Subscription)) -> String {
        let before = self.subscription.dialog.call_id.value().to_owned();
        let planned = Instant::now() + PLANNED;
        self.subscription.due = Some(planned);
        happens(&mut self.subscription);
        let subscription = &self.subscription;
        let when = match subscription.due {
            None => String::from("never again"),
            Some(due) if due == planned => String::from("as planned"),
            Some(due) => {
                let pause = due.saturating_duration_since(Instant::now());
                format!("again in {:.0} s", pause.as_secs_f32())
            }
        };
        let is_same = subscription.dialog.call_id.value() == before;
        let dialog = if is_same { "same dialog" } else { "new dialog" };
        let asks = asks_for(subscription);
        let told = self.told();
        let told = if told.is_empty() {
            String::from("tells nothing")
        } else {
            format!("tells {}", told.join(", "))
        };
        format!("{when}, {dialog}, {asks}; {told}")
    }
}

fn subscription_to(kind: Kind, lines: &LineTable, events: EventSender) -> Subscription {
    let transport = if kind == Kind::ParkingOfTcpLine {
        Transport::Tcp
    } else {
        Transport::Udp
    };
    let params = params(transport);
    let ctx = SubscriptionContext {
        endpoint: EndpointBuilder::new().build().inner,
        router: Router::new(lines.clone()),
        lines: lines.clone(),
        stop_timeout: Duration::from_secs(1),
        notify_wait: Duration::from_secs(1),
    };
    let package = package_of(kind, &params, &ctx, events);
    let (signals, _) = unbounded_channel();
    let mut subscription = Subscription::new(params, package, ctx, signals);
    match kind {
        Kind::OwnExtension | Kind::PresenceSecondName => subscription.failed(refusal(404)),
        Kind::ParkingOverTcp => {
            subscription.expected = Some(expected(true));
            subscription.check_notify();
        }
        _ => {}
    }
    subscription
}

/// The package as the engine makes it.
fn package_of(
    kind: Kind,
    params: &LineParams,
    ctx: &SubscriptionContext,
    events: EventSender,
) -> Arc<dyn EventPackage> {
    let (ctx, pickups) = (ctx.clone(), PickupTargets::default());
    let mut packages = match kind {
        Kind::Mailbox | Kind::OwnExtension => {
            vec![Mailboxes::new(ctx, events).package(params)]
        }
        Kind::Lamp | Kind::Reachability => {
            let lamps = Lamps {
                ctx,
                events,
                pickups,
            };
            lamps.packages(params, "101@pbx")
        }
        _ => {
            let lists = Lists {
                ctx,
                events,
                pickups,
            };
            match kind {
                Kind::Presence | Kind::PresenceSecondName => {
                    lists.packages(params, PbxList::Extensions, "blf")
                }
                _ => lists.packages(params, PbxList::Parking, "parking"),
            }
        }
    };
    // Whether somebody can be reached comes after what they are doing.
    packages.pop_if(|_| kind == Kind::Lamp);
    packages.pop().expect("a package")
}

/// What the next SUBSCRIBE asks for, and how.
fn asks_for(subscription: &Subscription) -> String {
    let package = &subscription.package;
    let is_list = package.option_tags().contains(&"eventlist");
    let list = if is_list { "list " } else { "" };
    let transport = subscription.params.transport.label();
    let (event, target) = (package.event(), package.target());
    format!("{event} of {list}{target} over {transport}")
}

/// As the answer with this status is read.
fn refusal(status: u16) -> Failure {
    let answer = format!("SIP/2.0 {status} No\r\nContent-Length: 0\r\n\r\n");
    let answer = Response::try_from(answer.as_str()).expect("a response");
    Failure {
        reason: status.to_string(),
        ..refused(&answer)
    }
}

fn expected(is_new: bool) -> Expected {
    let now = Instant::now();
    Expected {
        since: now,
        until: now,
        is_new,
    }
}

type Case = (String, Box<dyn Fn(&mut Bench) -> String>);

fn trouble(name: impl Into<String>, happens: impl Fn(&mut Subscription) + 'static) -> Case {
    (
        name.into(),
        Box::new(move |bench| bench.after(|subscription| happens(subscription))),
    )
}

fn troubles() -> Vec<Case> {
    let mut all = vec![
        trouble("no answer", |s| {
            s.failed(Failure {
                reason: String::from("no answer"),
                ..Failure::default()
            });
        }),
        trouble("423, wants an hour", |s| {
            s.requested = 60;
            let min_expires = Some(3600);
            s.failed(Failure {
                min_expires,
                ..refusal(423)
            });
            assert_eq!(s.requested, 3600);
        }),
        trouble("503, retry after 7 s", |s| {
            let retry_after = Some(7);
            s.failed(Failure {
                retry_after,
                ..refusal(503)
            });
        }),
        trouble("no time granted", |s| s.in_trouble(&Trouble::NoTime)),
    ];
    for status in [
        403, 404, 405, 408, 415, 423, 480, 481, 489, 500, 501, 503, 603, 604,
    ] {
        all.push(trouble(status.to_string(), move |s| {
            s.failed(refusal(status));
        }));
    }
    for ending in [
        "terminated",
        "terminated;reason=deactivated",
        "terminated;reason=timeout",
        "terminated;reason=rejected",
        "terminated;reason=noresource",
        "terminated;reason=giveup;retry-after=7",
    ] {
        all.push(trouble(ending, move |s| {
            let state = SubscriptionState::parse(ending).expect("a state");
            s.heard(Signal::Ended {
                resubscribe: state.resubscribe(RETRY_DELAY),
                reason: state.reason,
            });
        }));
    }
    all.extend(missing_notifies());
    all
}

/// The NOTIFY did not come in time, with what else is known of the way back.
fn missing_notifies() -> Vec<Case> {
    let mut all = Vec::new();
    for (asked, is_new) in [("a first SUBSCRIBE", true), ("a refresh", false)] {
        for known in [Inbound::Checking, Inbound::Confirmed, Inbound::Silent] {
            let name = format!("no NOTIFY after {asked}, line {known:?}");
            let happens = move |bench: &mut Bench| {
                bench.subscription.expected = Some(expected(is_new));
                match known {
                    Inbound::Confirmed => bench.lines.heard(LINE),
                    Inbound::Silent => bench.lines.missed(LINE),
                    _ => {}
                }
                bench.told();
                bench.after(Subscription::check_notify)
            };
            all.push((name, Box::new(happens) as Box<dyn Fn(&mut Bench) -> String>));
        }
    }
    all
}

/// One row for each kind, trouble and outcome, with the phases that lead to it.
fn table() -> String {
    let mut table = String::new();
    for (of, kind) in KINDS {
        table.push_str(&format!("\n{of}\n"));
        let mut all = troubles();
        if is_list(kind) {
            all.push(trouble("no list in the answer", |s| {
                s.heard(Signal::Unreadable);
            }));
        }
        for (name, happens) in all {
            let mut outcomes: Vec<(String, Vec<&str>)> = Vec::new();
            for phase in PHASES {
                let outcome = happens(&mut Bench::new(kind, phase));
                match outcomes.iter_mut().find(|(seen, _)| *seen == outcome) {
                    Some((_, phases)) => phases.push(phase.name),
                    None => outcomes.push((outcome, vec![phase.name])),
                }
            }
            for (outcome, phases) in outcomes {
                let phases = if phases.len() == PHASES.len() {
                    String::new()
                } else {
                    format!(" [{}]", phases.join(", "))
                };
                table.push_str(&format!("  {name}{phases}: {outcome}\n"));
            }
        }
    }
    table
}

fn is_list(kind: Kind) -> bool {
    !matches!(
        kind,
        Kind::Lamp | Kind::Reachability | Kind::Mailbox | Kind::OwnExtension
    )
}

/// The PBX is told of every package that we ask for (RFC 6665 section 4.4.4), and its NOTIFYs are read.
#[tokio::test]
async fn every_package_is_announced() {
    for (of, kind) in KINDS {
        let bench = Bench::new(kind, PHASES[0]);
        let event = bench.subscription.package.event();
        let mut announced = ALLOWED_EVENTS.split(", ");
        assert!(announced.any(|name| name == event), "{of}: {event}");
    }
}

/// Another list, or the same one later, may again be too long for UDP.
#[tokio::test]
async fn a_list_asked_for_anew_is_not_known_yet() {
    let running = PHASES[1];
    let mut bench = Bench::new(Kind::Parking, running);
    assert!(bench.subscription.so_far().is_known);
    bench.subscription.failed(refusal(489));
    bench.subscription.expected = Some(expected(true));
    bench.subscription.check_notify();
    let asks = asks_for(&bench.subscription);
    assert_eq!(asks, "dialog of list parking@pbx over TCP");
}

/// Only one question goes over TCP; the next one is sent as the line is set.
#[tokio::test]
async fn after_a_useless_try_over_tcp_the_line_asks_as_before() {
    let mut bench = Bench::new(Kind::ParkingOverTcp, PHASES[0]);
    assert!(bench.subscription.over_tcp);
    bench.subscription.failed(refusal(489));
    assert!(!bench.subscription.over_tcp);
    let asks = asks_for(&bench.subscription);
    assert_eq!(asks, "dialog of list parking@pbx over UDP");
}

/// The whole behaviour, row by row. A change of a row is a change of what the phone does.
#[tokio::test]
async fn trouble_is_answered_as_before() {
    let (now, before) = (table(), include_str!("trouble.txt"));
    if now == before {
        return;
    }
    let path = std::env::temp_dir().join("sipphone-trouble.txt");
    std::fs::write(&path, &now).expect("a new file");
    let differs = now
        .lines()
        .zip(before.lines())
        .find(|(now, was)| now != was);
    panic!("not as before: {differs:#?}\nall of it: {}", path.display());
}
