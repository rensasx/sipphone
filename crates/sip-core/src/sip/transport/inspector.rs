//! Every SIP message passes here on its way in and out.

use std::net::SocketAddr;
use std::sync::Arc;

use rsipstack::sip::{Header, Method, Request, SipMessage};
use rsipstack::transaction::endpoint::MessageInspector;
use rsipstack::transport::SipAddr;

use super::TrustedPeers;
use super::digest_algorithm::{keep_answerable, name_correctly};
use super::digest_guard::DigestGuard;
use super::our_address::OurAddress;
use crate::sip::message::capabilities::{SessionTimerSecs, TIMER_TAG, has_tag, is_on};

pub(super) struct Inspector {
    guard: DigestGuard,
    our_address: Arc<OurAddress>,
    session_timer: SessionTimerSecs,
}

impl Inspector {
    pub fn new(
        trusted_peers: TrustedPeers,
        our_address: Arc<OurAddress>,
        session_timer: SessionTimerSecs,
    ) -> Self {
        Self {
            guard: DigestGuard::new(trusted_peers),
            our_address,
            session_timer,
        }
    }
}

/// Says in every request but the ACK that we know session timers (RFC 4028 section 7.1).
fn announce_timer(mut request: Request) -> Request {
    let announced = request.headers.iter().any(
        |header| matches!(header, Header::Supported(tags) if has_tag(tags.value(), TIMER_TAG)),
    );
    if request.method != Method::Ack && !announced {
        request.headers.push(Header::Supported(TIMER_TAG.into()));
    }
    request
}

impl MessageInspector for Inspector {
    fn before_send(&self, msg: SipMessage, dest: Option<&SipAddr>) -> SipMessage {
        let SipMessage::Request(request) = msg else {
            return msg;
        };
        let to = dest.and_then(|dest| SocketAddr::try_from(dest.addr.clone()).ok());
        let request = self.our_address.correct(request, dest);
        let mut request = name_correctly(self.guard.check(request, to.map(|to| to.ip())));
        if is_on(&self.session_timer) {
            request = announce_timer(request);
        }
        SipMessage::Request(request)
    }

    fn after_received(&self, msg: SipMessage, _from: Option<&SipAddr>) -> SipMessage {
        match msg {
            SipMessage::Response(response) => SipMessage::Response(keep_answerable(response)),
            request => request,
        }
    }
}
