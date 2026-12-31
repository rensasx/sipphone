//! Where a service of a domain runs: the SRV records of its name (RFC 2782), asked for when the user
//! gives a name without a port, and the NAPTR records that say which services there are (RFC 3403).

use std::cmp::Reverse;
use std::time::Duration;

use hickory_resolver::TokioResolver;
use hickory_resolver::proto::rr::rdata::NAPTR;
use hickory_resolver::proto::rr::{RData, RecordType};

use crate::config::NetworkBackend;

/// How long the DNS may take. A server without such records is found by its name alone.
const LOOKUP_WAIT: Duration = Duration::from_secs(1);

#[derive(Debug, Clone, PartialEq, Eq)]
struct Record {
    priority: u16,
    weight: u16,
    port: u16,
    host: String,
}

/// A service that a domain says it has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::sip) struct Offer {
    /// Such as `SIPS+D2T`, in capitals.
    pub service: String,
    /// The name of its SRV records.
    pub name: String,
}

/// The hosts and ports of the SRV records of `name` (such as `_turn._udp.example.com`), the first one
/// to ask first. `None`: the domain says nothing about it; an empty list: it does not offer it.
pub(in crate::sip) async fn hosts(
    network: &NetworkBackend,
    name: &str,
) -> Option<Vec<(String, u16)>> {
    let answer = ask(network, name, RecordType::SRV).await;
    let records = answer.into_iter().filter_map(|data| {
        let RData::SRV(srv) = data else {
            return None;
        };
        Some(Record {
            priority: srv.priority,
            weight: srv.weight,
            port: srv.port,
            host: without_root(&srv.target.to_string()),
        })
    });
    let records: Vec<Record> = records.collect();
    (!records.is_empty()).then(|| ordered(records, random))
}

/// The services of `domain`, the ones it prefers first.
pub(in crate::sip) async fn offers(network: &NetworkBackend, domain: &str) -> Vec<Offer> {
    let answer = ask(network, domain, RecordType::NAPTR).await;
    let records = answer.into_iter().filter_map(|data| match data {
        RData::NAPTR(naptr) => Some(naptr),
        _ => None,
    });
    let mut records: Vec<NAPTR> = records.collect();
    records.sort_by_key(|record| (record.order, record.preference));
    records.iter().filter_map(offer).collect()
}

/// What the record offers; `None` when it does not lead to SRV records (RFC 3263 section 4.1: the flag
/// `s`, no regular expression).
fn offer(record: &NAPTR) -> Option<Offer> {
    let name = without_root(&record.replacement.to_string());
    let leads_to_srv = record.flags.eq_ignore_ascii_case(b"s") && record.regexp.is_empty();
    (leads_to_srv && !name.is_empty()).then(|| Offer {
        service: String::from_utf8_lossy(&record.services).to_ascii_uppercase(),
        name,
    })
}

fn without_root(name: &str) -> String {
    name.trim_end_matches('.').to_owned()
}

/// Asks the DNS of the device. The resolver is made anew each time, because another network has other
/// DNS servers.
async fn ask(network: &NetworkBackend, name: &str, kind: RecordType) -> Vec<RData> {
    match network {
        NetworkBackend::System => {}
        #[cfg(test)]
        NetworkBackend::Simulated(network) => return network.dns_answer(name, kind),
    }
    let Some(resolver) = new_resolver() else {
        return Vec::new();
    };
    // The dot at the end keeps the search domains of the device out.
    let asked = resolver.lookup(format!("{}.", without_root(name)), kind);
    let Ok(Ok(answer)) = tokio::time::timeout(LOOKUP_WAIT, asked).await else {
        return Vec::new();
    };
    let records = answer.answers().iter();
    records.map(|record| record.data.clone()).collect()
}

fn new_resolver() -> Option<TokioResolver> {
    let resolver = TokioResolver::builder_tokio().and_then(|builder| builder.build());
    resolver
        .inspect_err(|err| tracing::warn!(%err, "the DNS cannot be asked where a service runs"))
        .ok()
}

/// A number from 0 to `most`.
fn random(most: u32) -> u32 {
    getrandom::u32().unwrap_or_default() % most.saturating_add(1)
}

/// RFC 2782: the lowest priority first; within one, by chance, but the heavier the likelier.
fn ordered(mut records: Vec<Record>, random: impl Fn(u32) -> u32) -> Vec<(String, u16)> {
    // A single root as the host: there is decidedly no such service.
    records.retain(|record| !record.host.is_empty());
    // Those without a weight go first into the draw, which hardly ever takes them.
    records.sort_by_key(|record| (record.priority, Reverse(record.weight == 0)));
    let mut hosts = Vec::new();
    while let Some(priority) = records.first().map(|record| record.priority) {
        let same = records.iter().take_while(|r| r.priority == priority);
        let weights: Vec<u32> = same.map(|record| record.weight.into()).collect();
        let drawn = random(weights.iter().sum());
        let mut sum = 0;
        let at = weights.iter().position(|weight| {
            sum += weight;
            sum >= drawn
        });
        let chosen = records.remove(at.unwrap_or_default());
        hosts.push((chosen.host, chosen.port));
    }
    hosts
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(priority: u16, weight: u16, host: &str) -> Record {
        Record {
            priority,
            weight,
            port: 3478,
            host: host.to_owned(),
        }
    }

    fn names(records: Vec<Record>, random: impl Fn(u32) -> u32) -> Vec<String> {
        let hosts = ordered(records, random);
        hosts.into_iter().map(|(host, _)| host).collect()
    }

    #[test]
    fn the_lowest_priority_goes_first_and_weight_decides_within_it() {
        let all = || {
            vec![
                record(20, 100, "backup"),
                record(10, 10, "small"),
                record(10, 90, "big"),
                record(10, 0, "last"),
            ]
        };
        assert_eq!(names(all(), |_| 0), ["last", "small", "big", "backup"]);
        assert_eq!(
            names(all(), |most| most),
            ["big", "small", "last", "backup"]
        );
        assert_eq!(names(all(), |most| most.min(50))[0], "big");
        assert_eq!(names(all(), random)[3], "backup");
    }

    #[test]
    fn a_domain_can_say_that_it_has_no_such_service() {
        assert!(ordered(vec![record(0, 0, "")], random).is_empty());
    }

    #[test]
    fn only_a_record_that_leads_to_srv_records_is_an_offer() {
        let record = |flags: &str, regexp: &str, replacement: &str| {
            let bytes = |text: &str| text.as_bytes().into();
            let name = replacement.parse().expect("name");
            offer(&NAPTR::new(
                1,
                1,
                bytes(flags),
                bytes("sips+d2t"),
                bytes(regexp),
                name,
            ))
        };
        let sips = Offer {
            service: String::from("SIPS+D2T"),
            name: String::from("_sips._tcp.example.com"),
        };
        assert_eq!(record("S", "", "_sips._tcp.example.com."), Some(sips));
        assert_eq!(record("s", "", "."), None);
        assert_eq!(record("u", "", "_sips._tcp.example.com."), None);
        assert_eq!(record("s", "!^.*$!sip:x!", "_sips._tcp.example.com."), None);
    }
}
