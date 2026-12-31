//! The requests of the fake far end: its calls, and what it sends inside a call.

use super::{Uas, answer_sdp, answer_sdp_at};
use crate::sip::tests::header;

impl Uas {
    /// Sends a request inside the call, from the far end to the engine.
    pub(crate) async fn send_in_dialog(&self, method: &str, invite: &str, we_are_uas: bool) {
        self.send_in_dialog_with(method, invite, we_are_uas, 21, "")
            .await;
    }

    /// The same with its own CSeq and extra header lines (each ending in CRLF).
    pub(crate) async fn send_in_dialog_with(
        &self,
        method: &str,
        invite: &str,
        we_are_uas: bool,
        cseq: u32,
        extra: &str,
    ) {
        let engine = self.engine.lock().expect("engine").expect("engine address");
        let call_id = header(invite, "Call-ID").expect("call-id");
        let (from, to) = (
            header(invite, "From").expect("from"),
            header(invite, "To").expect("to"),
        );
        let (ours, theirs) = if we_are_uas { (to, from) } else { (from, to) };
        let target = if we_are_uas {
            // The engine's Contact in the INVITE.
            let contact = header(invite, "Contact").expect("contact");
            contact
                .trim_start_matches('<')
                .split('>')
                .next()
                .expect("uri")
                .to_owned()
        } else {
            format!("sip:alice@{engine}")
        };
        let message = format!(
            "{method} {target} SIP/2.0\r\nVia: SIP/2.0/UDP {}\r\nFrom: {ours}\r\nTo: {theirs}\r\nCall-ID: {call_id}\r\nCSeq: {cseq} {method}\r\nMax-Forwards: 70\r\n{extra}Content-Length: 0\r\n\r\n",
            format_args!("{};branch=z9hG4bKuas{method}{cseq}", self.contact)
        );
        self.sip
            .send_to(message.as_bytes(), engine)
            .await
            .expect("send");
    }

    /// An INVITE from the far end to the engine's registered line.
    pub(crate) async fn invite_engine(&self, call_id: &str) -> String {
        self.invite_engine_with(call_id, "").await
    }

    /// An INVITE with extra header lines (each ending in CRLF).
    pub(crate) async fn invite_engine_with(&self, call_id: &str, extra: &str) -> String {
        let sdp = answer_sdp_at(self.described);
        self.invite_engine_sdp(call_id, extra, &sdp).await
    }

    /// Gives up the ringing INVITE, with extra header lines (each ending in CRLF).
    pub(crate) async fn cancel(&self, invite: &str, extra: &str) {
        let engine = self.engine.lock().expect("engine").expect("engine address");
        let head = invite
            .replace("INVITE", "CANCEL")
            .replace("Content-Type: application/sdp\r\n", "");
        let head = head.split("Content-Length").next().expect("head");
        let cancel = format!("{head}{extra}Content-Length: 0\r\n\r\n");
        self.sip
            .send_to(cancel.as_bytes(), engine)
            .await
            .expect("send");
    }

    /// A later INVITE of the far end inside the call that it began with `invite`.
    pub(crate) async fn reinvite_engine(&self, invite: &str, ok: &str, cseq: u32, sdp: &str) {
        self.request_with_body(
            ("INVITE", cseq),
            (invite, ok),
            "Content-Type: application/sdp\r\n",
            sdp,
        )
        .await;
    }

    /// Any request with a body inside that call. `extra` are header lines, each ending in CRLF.
    pub(crate) async fn request_with_body(
        &self,
        (method, cseq): (&str, u32),
        (invite, ok): (&str, &str),
        extra: &str,
        body: &str,
    ) {
        let engine = self.engine.lock().expect("engine").expect("engine address");
        let request = format!(
            "{method} sip:alice@{engine} SIP/2.0\r\nVia: SIP/2.0/UDP {a};branch=z9hG4bK{method}{cseq}\r\nFrom: {}\r\nTo: {}\r\nCall-ID: {}\r\nCSeq: {cseq} {method}\r\nContact: <sip:300@{a}>\r\nMax-Forwards: 70\r\n{extra}Content-Length: {}\r\n\r\n{body}",
            header(invite, "From").expect("from"),
            header(ok, "To").expect("to"),
            header(invite, "Call-ID").expect("call-id"),
            body.len(),
            a = self.contact,
        );
        self.sip
            .send_to(request.as_bytes(), engine)
            .await
            .expect("send");
    }

    /// The final answer of the engine to the request with this CSeq.
    pub(crate) async fn answer_to(&self, method: &str, cseq: u32) -> String {
        let of = format!("{cseq} {method}");
        let is_it =
            |r: &String| header(r, "CSeq") == Some(of.as_str()) && !r.starts_with("SIP/2.0 1");
        self.until(&format!("an answer to {of}"), |u| {
            u.responses().iter().any(is_it)
        })
        .await;
        self.responses()
            .into_iter()
            .find(is_it)
            .expect("the answer")
    }

    /// Confirms a 200 of the engine to `invite` or to a later INVITE with this CSeq; `sdp` may be empty.
    pub(crate) async fn acknowledge(&self, invite: &str, ok: &str, cseq: u32, sdp: &str) {
        let engine = self.engine.lock().expect("engine").expect("engine address");
        let content = if sdp.is_empty() {
            ""
        } else {
            "Content-Type: application/sdp\r\n"
        };
        let ack = format!(
            "ACK sip:alice@{engine} SIP/2.0\r\nVia: SIP/2.0/UDP {};branch=z9hG4bKack{cseq}\r\nFrom: {}\r\nTo: {}\r\nCall-ID: {}\r\nCSeq: {cseq} ACK\r\nMax-Forwards: 70\r\n{content}Content-Length: {}\r\n\r\n{sdp}",
            self.contact,
            header(invite, "From").expect("from"),
            header(ok, "To").expect("to"),
            header(invite, "Call-ID").expect("call-id"),
            sdp.len(),
        );
        self.sip
            .send_to(ack.as_bytes(), engine)
            .await
            .expect("send");
    }

    /// The 200 with SDP the engine sent to the INVITE with this CSeq.
    pub(crate) async fn accepted(&self, cseq: u32) -> String {
        let of = format!("{cseq} INVITE");
        let is_it = |r: &String| {
            r.starts_with("SIP/2.0 200")
                && header(r, "CSeq") == Some(of.as_str())
                && r.contains("m=audio")
        };
        self.until("a 200 with SDP", |u| u.responses().iter().any(is_it))
            .await;
        self.responses().into_iter().find(is_it).expect("the 200")
    }

    /// An INVITE carrying exactly this SDP.
    pub(crate) async fn invite_engine_sdp(&self, call_id: &str, extra: &str, sdp: &str) -> String {
        self.invite_user(&self.contact_user(), (call_id, extra), sdp)
            .await
    }

    /// The user part of the Contact that the line has registered.
    pub(crate) fn contact_user(&self) -> String {
        let register = self.requests("REGISTER").pop().expect("a registered line");
        let contact = header(&register, "Contact").expect("contact");
        let user = contact.trim_start_matches("<sip:").split('@').next();
        user.expect("user").to_owned()
    }

    /// An INVITE to `user` instead of the registered Contact.
    pub(crate) async fn invite_engine_as(&self, user: &str, call_id: &str) -> String {
        self.invite_user(user, (call_id, ""), &answer_sdp(self.rtp_port()))
            .await
    }

    async fn invite_user(&self, user: &str, (call_id, extra): (&str, &str), sdp: &str) -> String {
        let engine = self.engine.lock().expect("engine").expect("engine address");
        let message = format!(
            "INVITE sip:{user}@{engine} SIP/2.0\r\nVia: SIP/2.0/UDP {a};branch=z9hG4bKin{call_id}\r\nFrom: \"Bob\" <sip:300@{a}>;tag=bob{call_id}\r\nTo: <sip:alice@{engine}>\r\nCall-ID: {call_id}\r\nCSeq: 1 INVITE\r\nContact: <sip:300@{a}>\r\n{extra}Max-Forwards: 70\r\nContent-Type: application/sdp\r\nContent-Length: {}\r\n\r\n{sdp}",
            sdp.len(),
            a = self.contact
        );
        self.sip
            .send_to(message.as_bytes(), engine)
            .await
            .expect("send");
        message
    }
}
