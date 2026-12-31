//! The SIP dialog of one subscription: identifiers, remote target and route set (RFC 3261 §12, RFC 6665 §4.1).

use rsipstack::sip::prelude::HeadersExt;
use rsipstack::sip::{Header, Response, Uri, typed};
use rsipstack::transaction::endpoint::EndpointInnerRef;
use rsipstack::transaction::{make_call_id, make_tag};

pub(super) struct Dialog {
    pub call_id: rsipstack::sip::headers::CallId,
    pub local_tag: String,
    pub remote_tag: Option<String>,
    pub seq: u32,
    /// The notifier's Contact from the 2xx; later requests are addressed to it.
    remote_target: Option<Uri>,
    /// Record-Route values of the 2xx in reverse order, as the UAC must use them.
    route_set: Vec<typed::Route>,
}

/// Where an in-dialog request goes (RFC 3261 §12.2.1.1).
pub(super) struct Target {
    pub request_uri: Option<Uri>,
    pub routes: Vec<Header>,
    /// First hop when the dialog has a route set; `None` means the destination of the first request.
    pub next_hop: Option<Uri>,
}

impl Dialog {
    pub fn new(endpoint: &EndpointInnerRef) -> Self {
        Self {
            call_id: make_call_id(
                endpoint.option.callid_suffix.as_deref(),
                endpoint.option.callid_format,
            ),
            local_tag: make_tag().to_string(),
            remote_tag: None,
            seq: 0,
            remote_target: None,
            route_set: Vec::new(),
        }
    }

    pub fn is_established(&self) -> bool {
        self.remote_tag.is_some()
    }

    /// Learns the remote tag, target and route set from the 2xx that creates the dialog (and refreshes the target on later 2xx).
    pub fn learn_from_2xx(&mut self, resp: &Response) {
        if let Some(tag) = resp.to_header().ok().and_then(|h| h.tag().ok().flatten()) {
            self.remote_tag = Some(tag.to_string());
        }
        if let Some(contact) = resp
            .typed_contact_headers()
            .ok()
            .and_then(|c| c.into_iter().next())
        {
            self.remote_target = Some(contact.uri);
        }
        if !self.is_established_routes() {
            let mut routes: Vec<typed::Route> = resp
                .record_route_headers()
                .into_iter()
                .filter_map(|rr| typed::RecordRoute::parse_header_list(rr.value()).ok())
                .flatten()
                .map(|rr| typed::Route::from(rr.uri))
                .collect();
            routes.reverse();
            self.route_set = routes;
        }
    }

    /// The route set is fixed by the first 2xx (RFC 3261 §12.1.2).
    fn is_established_routes(&self) -> bool {
        !self.route_set.is_empty()
    }

    /// Request-URI and Route headers for an in-dialog request. Before the dialog exists, the caller's default applies.
    pub fn target(&self) -> Target {
        let Some(remote) = self.remote_target.clone() else {
            return Target {
                request_uri: None,
                routes: Vec::new(),
                next_hop: None,
            };
        };
        let next_hop = self.route_set.first().map(|r| r.uri.clone());
        match self.route_set.first() {
            // Loose routing (or no route set): the target stays the Request-URI.
            None => Target {
                request_uri: Some(remote),
                routes: Vec::new(),
                next_hop,
            },
            Some(first) if first.has_lr() => Target {
                request_uri: Some(remote),
                routes: self
                    .route_set
                    .iter()
                    .cloned()
                    .map(|r| Header::Route(r.into()))
                    .collect(),
                next_hop,
            },
            // Strict routing: the first route becomes the Request-URI and the target goes last.
            Some(first) => {
                let mut uri = first.uri.clone();
                uri.headers.clear();
                let mut routes: Vec<typed::Route> = self.route_set[1..].to_vec();
                routes.push(typed::Route::from(remote));
                Target {
                    request_uri: Some(uri),
                    routes: routes
                        .into_iter()
                        .map(|r| Header::Route(r.into()))
                        .collect(),
                    next_hop,
                }
            }
        }
    }
}
