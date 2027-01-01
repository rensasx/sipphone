//! Our side against servers on real sockets.

use std::sync::Arc;

use tokio::net::UdpSocket;

use super::*;
use crate::media::nat::fake_turn::{ALLOCATE, Front, RunningTurn, account};
use crate::media::nat::route::Route;
use crate::media::nat::socket::{Arrival, AudioSocket};
use crate::media::rtp::socket::hear;

fn target(address: SocketAddr, way: Way) -> Target {
    Target { address, way }
}

fn server(targets: Vec<Target>) -> TurnServer {
    TurnServer {
        targets,
        account: account(),
    }
}

async fn open(targets: Vec<Target>, rests: &Rests) -> Result<Lease, End> {
    Lease::open(server(targets), rests).await
}

fn why(lease: Result<Lease, End>) -> End {
    lease.err().expect("no address")
}

/// Audio goes to the far end and back over the lease.
async fn talks(turn: &RunningTurn, lease: Lease) {
    let far = UdpSocket::bind("127.0.0.1:0").await.expect("a socket");
    let far_address = far.local_addr().expect("an address");
    let audio = UdpSocket::bind("127.0.0.1:0").await.expect("a socket");
    let mut audio = AudioSocket::from(audio);
    let relayed = lease.addresses()[0];
    assert_eq!(relayed, turn.get().relayed);
    audio.set_lease(Some(lease));
    let route = Route::relayed(far_address);
    // An odd length: over a connection it has to be filled up.
    audio.send(b"hello", route).await.expect("sent");
    let mut buf = [0u8; 100];
    let mut far_buf = [0u8; 100];
    let talk = async {
        loop {
            tokio::select! {
                Ok((len, from)) = hear(&far, &mut far_buf) => {
                    assert_eq!((&far_buf[..len], from), (&b"hello"[..], relayed));
                    far.send_to(b"you too", from).await.expect("sent");
                }
                Ok((len, arrival)) = audio.receive(&mut buf) => {
                    if let Some((data, from)) = audio.unwrap(&buf[..len], &arrival) {
                        assert_eq!((data, from), (&b"you too"[..], route));
                        return;
                    }
                    audio.advance().await;
                }
            }
        }
    };
    tokio::time::timeout(LEASE_WAIT, talk)
        .await
        .expect("both hear");
}

#[tokio::test]
async fn audio_goes_over_udp_and_over_tcp() {
    for way in [Way::Udp, Way::Tcp] {
        let turn = RunningTurn::start().await;
        let is_tcp = matches!(way, Way::Tcp);
        let lease = open(vec![target(turn.address, way)], &Rests::default()).await;
        assert_eq!(turn.connections(), usize::from(is_tcp));
        talks(&turn, lease.expect("an address")).await;
    }
}

#[tokio::test]
async fn over_tls_only_the_server_that_the_line_names_is_believed() {
    let (front, config) = Front::tls("turn.example");
    let turn = RunningTurn::behind(front).await;
    let tls = |name: &str| {
        let way = Way::Tls(Arc::clone(&config), name.to_owned());
        vec![target(turn.address, way)]
    };
    let lease = open(tls("turn.example"), &Rests::default()).await;
    talks(&turn, lease.expect("an address")).await;
    let other = open(tls("other.example"), &Rests::default()).await;
    assert!(other.is_err(), "somebody else answers");
}

/// A firewall that lets no UDP out: the first call finds that out, the next one knows.
#[tokio::test]
async fn where_udp_is_blocked_tcp_is_taken_and_the_next_call_does_not_wait() {
    let turn = RunningTurn::behind(Front::TcpOnly).await;
    let both = || {
        vec![
            target(turn.address, Way::Udp),
            target(turn.address, Way::Tcp),
        ]
    };
    let rests = Rests::default();
    let begun = Instant::now();
    drop(open(both(), &rests).await.expect("an address"));
    assert!(begun.elapsed() >= FIRST_SIGN);
    let begun = Instant::now();
    drop(open(both(), &rests).await.expect("an address"));
    assert!(begun.elapsed() < FIRST_SIGN / 2);
}

/// The first call may have found no way at all; the next one then knows which are closed.
#[tokio::test]
async fn a_way_that_stays_silent_beside_one_that_works_is_closed_for_longer() {
    let turn = RunningTurn::behind(Front::TcpOnly).await;
    let rests = Rests::default();
    let by_udp = target(turn.address, Way::Udp);
    let asked = by_udp.asked(&account());
    rests.begin(asked.clone(), Reason::Silent, SILENCE);
    assert!(rests.was_silent_once(&asked));
    let both = vec![by_udp, target(turn.address, Way::Tcp)];
    drop(open(both, &rests).await.expect("an address"));
    assert!(rests.has(&asked) && !rests.was_silent_once(&asked));
}

#[tokio::test]
async fn a_silent_server_is_waited_for_once() {
    let silent = UdpSocket::bind("127.0.0.1:0").await.expect("a socket");
    let silent = silent.local_addr().expect("an address");
    let rests = Rests::default();
    let begun = Instant::now();
    let first = open(vec![target(silent, Way::Udp)], &rests).await;
    assert_eq!(why(first), End::Silent);
    assert!(begun.elapsed() < FIRST_SIGN * 2);
    let begun = Instant::now();
    let second = open(vec![target(silent, Way::Udp)], &rests).await;
    assert_eq!(why(second), End::Resting);
    assert!(begun.elapsed() < FIRST_SIGN / 2);
    rests.forget_silence();
    let third = open(vec![target(silent, Way::Udp)], &rests).await;
    assert_eq!(why(third), End::Silent);
}

#[tokio::test]
async fn a_port_that_is_taken_for_somebody_else_is_changed_twice() {
    for (times, helps) in [(2, true), (3, false)] {
        let turn = RunningTurn::start().await;
        turn.get().refusals.extend(vec![[4, 37]; times]);
        let rests = Rests::default();
        let lease = open(vec![target(turn.address, Way::Udp)], &rests).await;
        assert_eq!(lease.is_ok(), helps);
        if !helps {
            assert_eq!(why(lease), End::InUse);
            let again = open(vec![target(turn.address, Way::Udp)], &rests).await;
            assert_eq!(why(again), End::Resting, "for two minutes");
        }
    }
}

#[tokio::test]
async fn we_go_where_a_server_sends_us_but_not_in_circles() {
    let (first, second) = (RunningTurn::start().await, RunningTurn::start().await);
    first.get().alternate = Some((second.address, None));
    let to_first = || vec![target(first.address, Way::Udp)];
    let lease = open(to_first(), &Rests::default())
        .await
        .expect("an address");
    assert_eq!(lease.addresses(), [second.get().relayed]);
    drop(lease);
    second.get().alternate = Some((first.address, None));
    let lost = open(to_first(), &Rests::default()).await;
    assert!(matches!(why(lost), End::Redirected { .. }));
}

/// RFC 8489 section 10: the certificate has to bear the name that came with the redirect.
#[tokio::test]
async fn where_a_server_sends_us_the_name_it_gives_is_checked() {
    let (front, config) = Front::tls("turn.example");
    let first = RunningTurn::behind(front.clone()).await;
    let second = RunningTurn::behind(front).await;
    for (name, is_believed) in [
        (None, true),
        (Some("turn.example"), true),
        (Some("other.example"), false),
    ] {
        first.get().alternate = Some((second.address, name));
        let way = Way::Tls(Arc::clone(&config), "turn.example".to_owned());
        let lease = open(vec![target(first.address, way)], &Rests::default()).await;
        assert_eq!(lease.is_ok(), is_believed, "{name:?}");
    }
}

#[tokio::test]
async fn a_full_server_is_left_alone_and_the_next_one_asked() {
    let (full, free) = (RunningTurn::start().await, RunningTurn::start().await);
    full.get().refusals.push_back([4, 86]);
    let targets = || {
        let addresses = [full.address, free.address];
        addresses.map(|address| target(address, Way::Udp)).to_vec()
    };
    let rests = Rests::default();
    for _ in 0..2 {
        let lease = open(targets(), &rests).await.expect("an address");
        assert_eq!(lease.addresses(), [free.get().relayed]);
    }
    assert_eq!(full.get().count(ALLOCATE), 0);
}

#[tokio::test]
async fn an_ipv6_address_that_there_is_not_is_not_asked_for_again() {
    let turn = RunningTurn::start().await;
    let rests = Rests::default();
    let one = target(turn.address, Way::Udp);
    drop(open(vec![one.clone()], &rests).await.expect("an address"));
    assert!(rests.has_no_ipv6(&one.asked(&account())));
    let lease = open(vec![one], &rests).await.expect("an address");
    assert_eq!(lease.relay.no_ipv6(), None);
}

/// The server restarts, or the way to it breaks.
#[tokio::test]
async fn a_connection_that_ends_loses_the_address() {
    let turn = RunningTurn::start().await;
    let lease = open(vec![target(turn.address, Way::Tcp)], &Rests::default()).await;
    let audio = UdpSocket::bind("127.0.0.1:0").await.expect("a socket");
    let mut audio = AudioSocket::from(audio);
    audio.set_lease(Some(lease.expect("an address")));
    turn.restart();
    let mut buf = [0u8; 100];
    let (len, arrival) = audio.receive(&mut buf).await.expect("the news");
    assert!(matches!(arrival, Arrival::Cut(_)));
    assert!(!audio.has_lost_relay());
    assert_eq!(audio.unwrap(&buf[..len], &arrival), None);
    assert!(audio.has_lost_relay());
    assert!(audio.relayed().is_empty() && audio.due().is_none());
    // From here on only the socket itself is listened to.
    let next = audio.receive(&mut buf);
    assert!(
        tokio::time::timeout(Duration::from_millis(50), next)
            .await
            .is_err()
    );
}

/// The far end takes its time to answer: what it was told of us has to stay true.
#[tokio::test(start_paused = true)]
async fn while_the_call_rings_the_ways_are_kept_and_early_datagrams_wait() {
    let stun = UdpSocket::bind("127.0.0.1:0").await.expect("a socket");
    let stun_address = stun.local_addr().expect("an address");
    let audio = UdpSocket::bind("127.0.0.1:0").await.expect("a socket");
    let mut audio = AudioSocket::from(audio);
    let ours = audio.local_addr().expect("an address");
    let mut buf = [0u8; 100];
    let asked = async {
        stun.send_to(b"check", ours).await.expect("sent");
        let mut buf = [0u8; 100];
        for _ in 0..3 {
            hear(&stun, &mut buf).await.expect("asked");
            stun.send_to(b"answer", ours).await.expect("sent");
        }
    };
    let begun = Instant::now();
    tokio::select! {
        never = audio.keep(Some(stun_address)) => match never {},
        () = asked => {}
    }
    assert!(begun.elapsed() >= Duration::from_secs(45));
    let other = UdpSocket::bind("127.0.0.1:0").await.expect("a socket");
    other.send_to(b"check", ours).await.expect("sent");
    tokio::select! {
        never = audio.keep(Some(stun_address)) => match never {},
        () = tokio::time::sleep(Duration::from_secs(1)) => {}
    }
    let (len, _) = audio.receive(&mut buf).await.expect("kept");
    assert_eq!(&buf[..len], b"check");
}
