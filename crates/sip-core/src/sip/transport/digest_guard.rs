//! Where the digest of the password may go. `rsipstack` answers a challenge of anybody, so a caller
//! who has our BYE sent to a host of its own could ask for a digest and guess the password from it.
//! Every request passes here on its way out and loses its digest unless it is for a server of the
//! line: it goes to an address that the settings of the line lead to, for a realm that this server
//! has asked for at a REGISTER, and inside a call it is for the server itself, not passed on by it
//! to somebody else.
//!
//! This is stricter than the RFCs: RFC 3261 section 22 lets a client answer the challenge of any
//! server it has a password for.

use std::collections::{HashMap, HashSet};
use std::net::IpAddr;
use std::sync::{Mutex, PoisonError};

use rsipstack::sip::prelude::{HeadersExt, ToTypedHeader};
use rsipstack::sip::{Header, Host, Method, Param, Request, Uri, typed};

use super::TrustedPeers;

/// What a server is known by from the REGISTERs sent to it.
#[derive(Default)]
struct Server {
    /// The realms it has asked the password for.
    realms: HashSet<String>,
    /// The host names it is addressed by, in lower case.
    names: HashSet<String>,
}

pub(super) struct DigestGuard {
    servers: Mutex<HashMap<IpAddr, Server>>,
    trusted_peers: TrustedPeers,
}

impl DigestGuard {
    pub fn new(trusted_peers: TrustedPeers) -> Self {
        Self {
            servers: Mutex::default(),
            trusted_peers,
        }
    }

    /// A REGISTER goes to the server of the line and nowhere else: what it carries is true.
    fn learn(&self, register: &Request, server: IpAddr) {
        let mut servers = self.servers.lock().unwrap_or_else(PoisonError::into_inner);
        let known = servers.entry(server).or_default();
        if let Host::Domain(name) = &register.uri.host_with_port.host {
            known.names.insert(name.to_string().to_ascii_lowercase());
        }
        known
            .realms
            .extend(register.headers.iter().filter_map(realm_of));
    }

    fn may_carry_digest(&self, request: &Request, to: IpAddr) -> bool {
        let addresses = self.trusted_peers.servers_beside(to);
        if addresses.is_empty() {
            return false;
        }
        let servers = self.servers.lock().unwrap_or_else(PoisonError::into_inner);
        let known: Vec<&Server> = addresses.iter().filter_map(|ip| servers.get(ip)).collect();
        // A server that has never asked at a REGISTER may still ask at a call.
        let asked_before = known.iter().any(|server| !server.realms.is_empty());
        let realm_is_known = |header: &Header| {
            realm_of(header).is_some_and(|realm| known.iter().any(|s| s.realms.contains(&realm)))
        };
        let mut digests = request.headers.iter().filter(|header| is_digest(header));
        if asked_before && !digests.all(realm_is_known) {
            return false;
        }
        if !is_inside_call(request) {
            return true;
        }
        let is_server = |uri: &Uri| {
            // `maddr` sends the request to another host than the URI names.
            !uri.params.iter().any(|p| matches!(p, Param::Maddr(_)))
                && match &uri.host_with_port.host {
                    Host::IpAddr(ip) => addresses.contains(ip),
                    Host::Domain(name) => {
                        let name = name.to_string().to_ascii_lowercase();
                        known.iter().any(|server| server.names.contains(&name))
                    }
                }
        };
        is_server(&request.uri)
            && request.headers.iter().all(|header| match header {
                Header::Route(route) => {
                    // Several routes in one header are not told apart: better no digest.
                    !route.value().contains(',')
                        && route.typed().is_ok_and(|route| is_server(&route.uri))
                }
                _ => true,
            })
    }

    /// Takes the digest out of a request that is not for the server of the line.
    pub fn check(&self, mut request: Request, to: Option<IpAddr>) -> Request {
        if request.method == Method::Register {
            if let Some(server) = to {
                self.learn(&request, server);
            }
            return request;
        }
        if !request.headers.iter().any(is_digest)
            || to.is_some_and(|to| self.may_carry_digest(&request, to))
        {
            return request;
        }
        tracing::warn!(method = %request.method, ?to, "a stranger asked for the password; not answered");
        request.headers.retain(|header| !is_digest(header));
        request
    }
}

/// A subscription is always to the server of the line; its dialog may name another host of it.
fn is_inside_call(request: &Request) -> bool {
    let to_tag = request.to_header().ok().and_then(|to| to.tag().ok()?);
    to_tag.is_some() && request.method != Method::Subscribe
}

fn is_digest(header: &Header) -> bool {
    matches!(
        header,
        Header::Authorization(_) | Header::ProxyAuthorization(_)
    )
}

fn realm_of(header: &Header) -> Option<String> {
    match header {
        Header::Authorization(value) => {
            Some(typed::Authorization::parse(value.value()).ok()?.realm)
        }
        Header::ProxyAuthorization(value) => {
            Some(typed::ProxyAuthorization::parse(value.value()).ok()?.realm)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;
