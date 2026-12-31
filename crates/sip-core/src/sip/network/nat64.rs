//! IPv4 in a network that has only IPv6, as mobile operators build them. Its NAT64 stands for every
//! IPv4 address with an IPv6 one: a prefix of the network with the address inside (RFC 6052). Names
//! are translated by its DNS; an address that comes as a number, such as the one in an SDP, is not.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use super::IpVersion;
use crate::config::NetworkBackend;

/// The name that only has IPv4 addresses, these two. An IPv6 one comes from the network and shows its
/// prefix (RFC 7050 section 8).
const IPV4_ONLY_NAME: &str = "ipv4only.arpa:0";
const IPV4_ONLY: [Ipv4Addr; 2] = [Ipv4Addr::new(192, 0, 0, 170), Ipv4Addr::new(192, 0, 0, 171)];

/// A call does not wait longer for a DNS that is silent.
const ASK_WAIT: Duration = Duration::from_secs(2);

/// The lengths a prefix may have, in bytes, the usual one first (RFC 6052 section 2.2).
const LENGTHS: [usize; 6] = [12, 8, 7, 6, 5, 4];
/// Always zero, whatever the length.
const RESERVED: usize = 8;

/// The IPv6 addresses that stand for IPv4 ones in this network.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::sip) struct Prefix {
    network: [u8; 16],
    length: usize,
}

/// Where the four bytes of an IPv4 address are after a prefix of `length`.
fn places(length: usize) -> impl Iterator<Item = usize> {
    (length..16).filter(|place| *place != RESERVED).take(4)
}

impl Prefix {
    /// Reads the prefix from an address of the name that only has IPv4.
    pub fn found_in(answer: Ipv6Addr) -> Option<Self> {
        let bytes = answer.octets();
        let shows = |length: &usize| {
            let inside = || places(*length).map(|place| bytes[place]);
            IPV4_ONLY.iter().any(|known| inside().eq(known.octets()))
        };
        let length = LENGTHS.into_iter().find(shows)?;
        let mut network = [0; 16];
        network[..length].copy_from_slice(&bytes[..length]);
        Some(Self { network, length })
    }

    fn stands_for(self, address: Ipv4Addr) -> Ipv6Addr {
        let mut bytes = self.network;
        for (place, byte) in places(self.length).zip(address.octets()) {
            bytes[place] = byte;
        }
        bytes.into()
    }

    /// The same far end, reached through the NAT64 of the network.
    pub fn translate(self, address: SocketAddr) -> SocketAddr {
        match address {
            SocketAddr::V4(v4) => (self.stands_for(*v4.ip()), v4.port()).into(),
            v6 @ SocketAddr::V6(_) => v6,
        }
    }
}

/// Asks the network for its prefix. `None`: it has no NAT64. Without IPv6 nobody is asked.
pub(in crate::sip) async fn prefix(network: &NetworkBackend) -> Option<Prefix> {
    network.way_out_over(IpVersion::V6)?;
    match network {
        NetworkBackend::System => prefix_behind(IPV4_ONLY_NAME).await,
        #[cfg(test)]
        NetworkBackend::Simulated(network) => Prefix::found_in(network.nat64_answer()?),
    }
}

async fn prefix_behind(name: &str) -> Option<Prefix> {
    let asked = tokio::time::timeout(ASK_WAIT, tokio::net::lookup_host(name)).await;
    let answers = asked.ok()?.ok()?;
    let mut answers = answers.map(|answer| answer.ip());
    let found = answers.find_map(|answer| match answer {
        IpAddr::V6(answer) => Prefix::found_in(answer),
        IpAddr::V4(_) => None,
    });
    tracing::debug!(?found, "asked the network for its NAT64");
    found
}

/// How a call reaches an IPv4 address of the far end.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(in crate::sip) enum ToIpv4 {
    /// As it is: the call has an IPv4 socket, or there is no other way.
    #[default]
    Direct,
    /// The device has IPv4 too, and an IPv6 socket reaches it under this form of the address (RFC
    /// 4291 section 2.5.5.2). Not on Windows, where such a socket is for IPv6 alone.
    Mapped,
    Nat64(Prefix),
}

impl ToIpv4 {
    /// For a call whose socket is at `local`.
    pub async fn from(local: IpAddr, network: &NetworkBackend) -> Self {
        if local.is_ipv4() {
            return Self::Direct;
        }
        if network.way_out_over(IpVersion::V4).is_some() {
            return Self::Mapped;
        }
        prefix(network).await.map_or(Self::Direct, Self::Nat64)
    }

    /// The address to send to. `0.0.0.0` is none: it means a call on hold.
    pub fn reach(self, address: IpAddr) -> IpAddr {
        match (self, address) {
            (Self::Mapped, IpAddr::V4(v4)) if !v4.is_unspecified() => v4.to_ipv6_mapped().into(),
            (Self::Nat64(prefix), IpAddr::V4(v4)) if !v4.is_unspecified() => {
                prefix.stands_for(v4).into()
            }
            _ => address,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::simulated_network::{Kind, SimulatedNetwork};

    fn v6(text: &str) -> Ipv6Addr {
        text.parse().expect("an IPv6 address")
    }

    fn ip(text: &str) -> IpAddr {
        text.parse().expect("an IP address")
    }

    /// The table of RFC 6052 section 2.4, every length there is.
    #[test]
    fn an_ipv4_address_goes_into_a_prefix_of_every_length() {
        let address = SocketAddr::from(([192, 0, 2, 33], 4000));
        for (length, prefix, expected) in [
            (4, "2001:db8::", "2001:db8:c000:221::"),
            (5, "2001:db8:100::", "2001:db8:1c0:2:21::"),
            (6, "2001:db8:122::", "2001:db8:122:c000:2:2100::"),
            (7, "2001:db8:122:300::", "2001:db8:122:3c0:0:221::"),
            (8, "2001:db8:122:344::", "2001:db8:122:344:c0:2:2100::"),
            (12, "2001:db8:122:344::", "2001:db8:122:344::c000:221"),
            (12, "64:ff9b::", "64:ff9b::c000:221"),
        ] {
            let network = v6(prefix).octets();
            let prefix = Prefix { network, length };
            let expected = SocketAddr::from((v6(expected), 4000));
            assert_eq!(prefix.translate(address), expected);
            assert_eq!(prefix.translate(expected), expected, "IPv6 stays");
            for known in IPV4_ONLY {
                let answer = prefix.stands_for(known);
                assert_eq!(Prefix::found_in(answer), Some(prefix), "{answer}");
            }
        }
        assert_eq!(Prefix::found_in(v6("2001:db8::1")), None);
    }

    #[tokio::test]
    async fn the_network_is_asked_with_the_resolver_of_the_system() {
        let found = prefix_behind("[64:ff9b::c000:aa]:0").await;
        assert_eq!(found, Prefix::found_in(v6("64:ff9b::192.0.0.170")));
        assert!(found.is_some());
        assert_eq!(prefix_behind("192.0.0.170:0").await, None, "no NAT64");
        assert_eq!(prefix_behind("[::1]:0").await, None, "not such an answer");
    }

    #[tokio::test]
    async fn only_a_call_over_ipv6_reaches_ipv4_in_another_way() {
        let over = async |local, kind| {
            let network = NetworkBackend::Simulated(SimulatedNetwork::new(kind));
            ToIpv4::from(ip(local), &network).await
        };
        let translating = Kind::Nat64(v6("64:ff9b::192.0.0.171"));
        assert_eq!(over("192.0.2.1", translating).await, ToIpv4::Direct);
        assert_eq!(over("2001:db8::1", Kind::Both).await, ToIpv4::Mapped);
        let neither = over("2001:db8::1", Kind::Ipv6).await;
        assert_eq!(neither, ToIpv4::Direct, "there is no way to IPv4");
        let nat64 = over("2001:db8::1", translating).await;
        let (theirs, six, hold) = (ip("192.0.2.33"), ip("2001:db8::2"), ip("0.0.0.0"));
        assert_eq!(nat64.reach(theirs), ip("64:ff9b::192.0.2.33"));
        assert_eq!(ToIpv4::Mapped.reach(theirs), ip("::ffff:192.0.2.33"));
        assert_eq!(ToIpv4::Direct.reach(theirs), theirs);
        for way in [nat64, ToIpv4::Mapped, ToIpv4::Direct] {
            assert_eq!(way.reach(six), six);
            assert_eq!(way.reach(hold), hold, "a call on hold names no address");
        }
    }
}
