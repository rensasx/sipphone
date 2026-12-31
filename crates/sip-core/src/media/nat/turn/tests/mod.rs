//! Our side against a server in memory; the clock is moved on by hand.

use super::login::{NONCE, REALM};
use super::*;
use crate::media::nat::fake_turn::{self as fake, FakeTurn, Out, account, indication};
use crate::media::nat::message::push_address;
use crate::media::nat::message::{Id, Proof, sign};
use crate::media::nat::stun::ERROR_CODE;

/// The kind of the first request.
const ALLOCATE: u16 = fake::ALLOCATE;

fn at(address: &str) -> SocketAddr {
    address.parse().unwrap()
}

fn ours() -> SocketAddr {
    at("203.0.113.7:61000")
}

fn lent() -> SocketAddr {
    at("192.0.2.200:50000")
}

fn asking(account: Account, now: Instant) -> Relay {
    Relay::new(account, false, true, now).unwrap()
}

fn why(relay: &Relay) -> String {
    relay.end().expect("no address").to_string()
}

fn far() -> SocketAddr {
    at("198.51.100.2:5000")
}

mod answers;

struct Pair {
    relay: Relay,
    server: FakeTurn,
    now: Instant,
    /// What came out of the relay for the far end.
    at_far: Vec<Vec<u8>>,
}

impl Pair {
    fn new(account: Account) -> Self {
        let now = Instant::now();
        Self {
            relay: asking(account, now),
            server: FakeTurn::new(lent()),
            now,
            at_far: Vec::new(),
        }
    }

    fn open() -> Self {
        let mut pair = Self::new(account());
        pair.talk();
        assert_eq!(pair.relay.addresses(), [lent()]);
        pair
    }

    /// Carries over whatever the two have to say to each other now.
    fn talk(&mut self) {
        for _ in 0..10 {
            for data in self.relay.advance(self.now).unwrap() {
                match self.server.client_sent(&data, ours(), self.now) {
                    Some(Out::Client(answer)) => {
                        let read = self.relay.receive(&answer, self.now).unwrap();
                        assert_eq!(read, None);
                    }
                    Some(Out::Peer(data, _)) => {
                        self.at_far.push(data);
                    }
                    None => {}
                }
            }
        }
    }

    fn send(&mut self, data: &[u8]) {
        self.relay.send(data, far(), self.now).unwrap();
        self.talk();
    }

    /// Lets time go by as the session does: to whatever is due next.
    fn pass(&mut self, time: Duration, mut meanwhile: impl FnMut(&mut Self)) {
        let until = self.now + time;
        let mut steps = 0;
        while let Some(due) = self.relay.due().filter(|due| *due < until) {
            steps += 1;
            assert!(steps < 10_000, "something stays due and is never done");
            self.now = self.now.max(due);
            meanwhile(self);
            self.talk();
        }
        self.now = until;
    }

    /// What we get of something that the far end sends to our address on the server.
    fn hear(&mut self, data: &[u8], from: SocketAddr) -> Option<(SocketAddr, Vec<u8>)> {
        let passed_on = self.server.peer_sent(data, from, self.now)?;
        let heard = self.relay.receive(&passed_on, self.now).unwrap();
        heard.map(|(from, data)| (from, data.to_vec()))
    }
}

#[test]
fn the_server_lends_an_address_to_a_user_it_knows() {
    let pair = Pair::open();
    assert_eq!(pair.server.granted, [fake::ALLOCATE]);
}

/// RFC 8489 section 9.2.2 has this key as its example.
#[test]
fn the_key_is_the_one_of_the_rfc() {
    let mut refusal = message(ALLOCATE | REFUSAL, [1; 12]);
    push_attribute(&mut refusal, REALM, b"realm");
    push_attribute(&mut refusal, NONCE, b"nonce");
    let account = Account::new("user", "pass").unwrap();
    let login = Login::new(&account, &Message::read(&refusal).unwrap(), None).unwrap();
    let key = 0x8493_fbc5_3ba5_82fb_4c04_4c45_6bdc_40eb_u128.to_be_bytes();
    let mut signed = message(1, [2; 12]);
    login.sign(&mut signed).unwrap();
    assert!(Message::read_signed(&signed, &key, Proof::Sha1).is_some());
}

#[test]
fn a_wrong_password_is_said_and_not_tried_again() {
    let mut pair = Pair::new(Account::new(fake::USER, "wrong").unwrap());
    pair.talk();
    assert!(why(&pair.relay).contains("password"));
    assert_eq!(pair.relay.due(), None);
    assert!(
        pair.relay.release().is_none(),
        "there is nothing to give back"
    );
}

#[test]
fn neither_name_nor_password_reach_a_log_and_an_odd_name_is_refused() {
    assert!(!format!("{:?}", account()).contains(fake::PASSWORD));
    assert!(Account::new("", "x").is_err());
    assert!(Account::new(&"x".repeat(509), "x").is_err());
}

#[test]
fn a_silent_server_is_asked_seven_times() {
    let now = Instant::now();
    let mut relay = asking(account(), now);
    let mut asked = 0;
    while let Some(due) = relay.due() {
        asked += relay.advance(due.max(now)).unwrap().len();
    }
    assert_eq!(asked, 7);
    assert_eq!(relay.end(), Some(&End::Silent));
}

#[test]
fn data_waits_for_the_channel_and_then_goes_through_it_both_ways() {
    let mut pair = Pair::open();
    pair.relay.send(b"one", far(), pair.now).unwrap();
    pair.relay.send(b"two", far(), pair.now).unwrap();
    pair.talk();
    assert_eq!(pair.at_far, [b"one", b"two"]);
    assert_eq!(pair.server.count(fake::CHANNEL_BIND), 1);
    pair.send(b"three");
    assert_eq!(pair.at_far.len(), 3);

    assert_eq!(pair.hear(b"hello", far()), Some((far(), b"hello".to_vec())));
    // The same device behind another port of its NAT: the server says so in full.
    let other_port = at("198.51.100.2:5999");
    let heard = pair.hear(b"hello", other_port);
    assert_eq!(heard, Some((other_port, b"hello".to_vec())));
}

#[test]
fn nobody_we_did_not_ask_for_gets_through() {
    let mut pair = Pair::open();
    pair.send(b"one");
    let stranger = at("198.51.100.66:5000");
    assert_eq!(pair.hear(b"x", stranger), None);
    // Not even when somebody speaks in the name of the server.
    let forged = indication([3; 12], stranger, b"x");
    let read = pair.relay.receive(&forged, pair.now).unwrap();
    assert_eq!(read, None);
    let unknown_channel = [0x40, 0x07, 0, 1, b'x'];
    let read = pair.relay.receive(&unknown_channel, pair.now).unwrap();
    assert_eq!(read, None);
    let cut = [0x40, 0x00, 0, 9, b'x'];
    let read = pair.relay.receive(&cut, pair.now).unwrap();
    assert_eq!(read, None);
}

#[test]
fn an_address_the_server_does_not_relay_to_is_given_up() {
    let mut pair = Pair::open();
    pair.server.forbidden = Some(far().ip());
    pair.send(b"one");
    pair.send(b"two");
    assert!(pair.at_far.is_empty());
    assert!(pair.relay.end().is_none(), "the rest goes on");
    assert_eq!(pair.relay.requests.len(), 0);
}

#[test]
fn everything_is_renewed_in_time_for_an_hour() {
    for lifetime in [600, 90] {
        let mut pair = Pair::open();
        pair.server.lifetime = lifetime;
        pair.send(b"first");
        for second in 0..3600_u32 {
            pair.pass(Duration::from_secs(1), |_| {});
            if second % 600 == 300 {
                pair.server.change_nonce();
            }
            let before = pair.at_far.len();
            pair.send(b"audio");
            assert_eq!(pair.at_far.len(), before + 1, "second {second}");
            assert!(pair.hear(b"audio", far()).is_some(), "second {second}");
        }
        let renewals = pair.server.count(fake::REFRESH);
        assert!((6..=3600 / 40).contains(&renewals), "{renewals}");
        assert!(pair.server.count(fake::CHANNEL_BIND) <= 20);
    }
}

#[test]
fn a_channel_that_nobody_uses_lapses_and_opens_again_when_needed() {
    let mut pair = Pair::open();
    pair.send(b"one");
    pair.pass(Duration::from_secs(1200), |_| {});
    // Once: what had waited for the channel went through it.
    assert_eq!(pair.server.count(fake::CHANNEL_BIND), 2);
    assert_eq!(pair.hear(b"x", far()), None);
    pair.send(b"two");
    assert_eq!(pair.at_far, [b"one", b"two"]);
    assert!(pair.hear(b"x", far()).is_some());
}

#[test]
fn the_nat_is_kept_open_towards_the_server_while_nothing_else_goes_there() {
    let mut pair = Pair::open();
    let start = pair.now;
    let mut last = start;
    while pair.now < start + Duration::from_secs(120) {
        pair.now = pair.relay.due().unwrap();
        let sent = pair.relay.advance(pair.now).unwrap();
        assert!(!sent.is_empty());
        assert!(pair.now - last <= KEEP_ALIVE);
        last = pair.now;
    }
}

#[test]
fn a_server_that_changes_its_nonce_every_time_is_not_asked_for_ever() {
    let mut pair = Pair::open();
    pair.now += Duration::from_secs(541);
    for _ in 0..20 {
        for data in pair.relay.advance(pair.now).unwrap() {
            pair.server.change_nonce();
            if let Some(Out::Client(answer)) = pair.server.client_sent(&data, ours(), pair.now) {
                pair.relay.receive(&answer, pair.now).unwrap();
            }
        }
    }
    assert!(why(&pair.relay).contains("nonce"));
}

#[test]
fn an_answer_counts_only_with_the_signature_of_the_server() {
    let now = Instant::now();
    let mut relay = asking(account(), now);
    let mut server = FakeTurn::new(lent());
    for step in 0..2 {
        let request = relay.advance(now).unwrap().remove(0);
        let id: Id = request[8..20].try_into().unwrap();
        if step == 1 {
            let mut forged = message(ALLOCATE | SUCCESS, id);
            push_address(&mut forged, XOR_RELAYED_ADDRESS, id, at("192.0.2.66:1"));
            relay.receive(&forged, now).unwrap();
            assert_eq!(relay.addresses(), [], "without a signature");
            sign(&mut forged, b"another key", Proof::Sha1).unwrap();
            relay.receive(&forged, now).unwrap();
            assert_eq!(relay.addresses(), [], "with a wrong one");
            let mut refusal = message(ALLOCATE | REFUSAL, id);
            push_attribute(&mut refusal, ERROR_CODE, &[0, 0, 4, 86]);
            relay.receive(&refusal, now).unwrap();
            assert_eq!(relay.end(), None, "nor does a refusal count");
        }
        let Some(Out::Client(answer)) = server.client_sent(&request, ours(), now) else {
            panic!("no answer");
        };
        relay.receive(&answer, now).unwrap();
        // A second copy of the answer changes nothing.
        assert_eq!(relay.receive(&answer, now).unwrap(), None);
    }
    assert_eq!(relay.addresses(), [lent()]);
}

#[test]
fn a_server_that_has_lost_our_address_ends_it() {
    let mut pair = Pair::open();
    pair.now += Duration::from_secs(601);
    pair.talk();
    assert!(why(&pair.relay).contains("437"));
    assert_eq!(pair.relay.due(), None);
    pair.send(b"x");
    assert!(pair.at_far.is_empty());
}

#[test]
fn the_address_is_given_back() {
    let mut pair = Pair::open();
    let goodbye = pair.relay.release().unwrap();
    pair.server.client_sent(&goodbye, ours(), pair.now);
    assert!(!pair.server.is_allocated(pair.now));
}

#[test]
fn a_far_end_with_many_addresses_does_not_fill_the_server() {
    let mut pair = Pair::open();
    for port in 1..=200 {
        let to = at(&format!("198.51.100.2:{port}"));
        pair.relay.send(b"x", to, pair.now).unwrap();
        for _ in 0..50 {
            pair.relay.send(b"x", to, pair.now).unwrap();
        }
    }
    for data in pair.relay.advance(pair.now).unwrap() {
        if let Some(Out::Client(answer)) = pair.server.client_sent(&data, ours(), pair.now) {
            pair.relay.receive(&answer, pair.now).unwrap();
        }
    }
    assert_eq!(pair.server.count(fake::CHANNEL_BIND), 32);
    assert_eq!(pair.relay.advance(pair.now).unwrap().len(), 32 * 8);
}
