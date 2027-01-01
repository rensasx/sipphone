//! What the fake far end answers to each request of the engine.

use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex};

use tokio::net::UdpSocket;

use super::{
    Answer, EARLY_MEDIA_FOR, FAILING_TARGET, LONGER_SESSION, REDIRECT_TARGET, RINGING_FOR,
    SILENT_TARGET, Uas, V4, V6, answer_sdp_at, far_ice, method_of, respond,
};
use crate::media::rtp::socket::hear;
use crate::media::sdp::AudioSdp;
use crate::media::sdp::certificate::Fingerprint;
use crate::media::sdp::keys::{Crypto, Suite};
use crate::sip::tests::{AUTH_ID, NONCE, PASSWORD, REALM, header, md5_hex, quoted_param, reply};

/// The answer to an INVITE that offers SRTP: ours, with a new key under the offered tag.
fn encrypted_answer_sdp(invite: &str, rtp: SocketAddr) -> String {
    let body = invite.split_once("\r\n\r\n").map_or("", |(_, body)| body);
    let offer = AudioSdp::parse(body).expect("the INVITE carries SDP");
    let line = offer.cryptos.first().expect("the INVITE offers a key");
    keyed_answer_sdp(line.tag, line.suite, rtp)
}

fn keyed_answer_sdp(tag: u32, suite: Suite, rtp: SocketAddr) -> String {
    let ours = Crypto::generate(tag, suite).expect("key");
    answer_sdp_at(rtp).replace("a=ptime", &format!("a={}\r\na=ptime", ours.attribute()))
}

/// A WebRTC-like answer: the keys are made on the media port, and we open the handshake.
fn dtls_answer_sdp(fingerprint: Fingerprint, rtp: SocketAddr) -> String {
    let lines = format!("a=fingerprint:{fingerprint}\r\na=setup:active\r\na=rtcp-mux\r\na=ptime");
    answer_sdp_at(rtp)
        .replace("RTP/AVP", "UDP/TLS/RTP/SAVPF")
        .replace("a=ptime", &lines)
}

fn ice_answer_sdp(rtp: SocketAddr) -> String {
    let lines = format!("{}a=rtcp-mux\r\na=ptime", far_ice(rtp).attributes());
    answer_sdp_at(rtp).replace("a=ptime", &lines)
}

/// An answer of a far end that does not know telephone-event.
fn without_events(sdp: &str) -> String {
    let lines = sdp.replace(" 101\r\n", "\r\n");
    let rest = lines.split_inclusive("\r\n");
    rest.filter(|line| !line.contains(":101 ")).collect()
}

/// Whether the INVITE answers our challenge with the right password.
fn is_authorized(authorization: &str) -> bool {
    let uri = quoted_param(authorization, "uri").unwrap_or_default();
    let ha1 = md5_hex(&format!("{AUTH_ID}:{REALM}:{PASSWORD}"));
    let ha2 = md5_hex(&format!("INVITE:{uri}"));
    let expected = md5_hex(&format!("{ha1}:{NONCE}:{ha2}"));
    quoted_param(authorization, "response").as_deref() == Some(expected.as_str())
}

/// The session timer the request asks for, to be accepted as it was asked.
fn same_timer(request: &str) -> String {
    header(request, "Session-Expires")
        .map(|v| format!("Session-Expires: {v}\r\n"))
        .unwrap_or_default()
}

fn is_redirected(invite: &str) -> bool {
    invite.starts_with(&format!("INVITE sip:{REDIRECT_TARGET}@"))
}

fn asked_interval(request: &str) -> Option<u32> {
    let value = header(request, "Session-Expires")?;
    value.split(';').next()?.trim().parse().ok()
}

pub(super) struct Server {
    answer: Answer,
    sip: Arc<UdpSocket>,
    /// Where we are reached, as we know ourselves.
    contact: SocketAddr,
    /// It has IPv4 and IPv6.
    dual: bool,
    rtp: SocketAddr,
    seen: Arc<Mutex<Vec<String>>>,
    engine: Arc<Mutex<Option<SocketAddr>>>,
    public: Arc<Mutex<Option<&'static str>>>,
    grants: Arc<Mutex<Option<u32>>>,
    reject_reinvite: Arc<Mutex<Option<(u16, &'static str)>>>,
    /// The INVITE that rings and waits to be cancelled.
    pending_invite: Option<String>,
}

impl Server {
    pub(super) fn new(uas: &Uas, answer: Answer) -> Self {
        Self {
            answer,
            sip: Arc::clone(&uas.sip),
            rtp: uas.described,
            contact: uas.contact,
            dual: uas.contact.ip().is_unspecified(),
            seen: Arc::clone(&uas.seen),
            engine: Arc::clone(&uas.engine),
            public: Arc::clone(&uas.public),
            grants: Arc::clone(&uas.grants),
            reject_reinvite: Arc::clone(&uas.reject_reinvite),
            pending_invite: None,
        }
    }

    pub(super) async fn run(mut self) {
        let mut buf = vec![0u8; 4096];
        while let Ok((n, from)) = hear(&self.sip, &mut buf).await {
            // The media of another test may stray here; it must not pass for the engine.
            if !buf[..n].first().is_some_and(u8::is_ascii_uppercase) {
                continue;
            }
            let message = String::from_utf8_lossy(&buf[..n]).into_owned();
            self.seen.lock().expect("seen").push(message.clone());
            if !message.starts_with("SIP/2.0") {
                *self.engine.lock().expect("engine") = Some(from);
                self.serve(&message, from).await;
            }
        }
    }

    async fn send(&self, text: String, to: SocketAddr) {
        self.sip.send_to(text.as_bytes(), to).await.expect("send");
    }

    fn contact(&self) -> String {
        format!("Contact: <sip:200@{}>\r\n", self.contact)
    }

    async fn serve(&mut self, message: &str, from: SocketAddr) {
        if self.dual {
            // It answers everybody in their own kind of IP.
            let ip = match from.ip().to_canonical() {
                IpAddr::V4(_) => V4,
                IpAddr::V6(_) => V6,
            };
            self.contact.set_ip(ip);
            self.rtp.set_ip(ip);
        }
        let plain = |code, reason, tag| respond(message, code, reason, tag, "", "");
        match method_of(message) {
            "REGISTER" => self.register(message, from).await,
            "UPDATE" => {
                let timer = same_timer(message);
                let ok = respond(message, 200, "OK", Some("uas1"), &timer, "");
                self.send(ok, from).await;
            }
            "INVITE" if header(message, "To").is_some_and(|to| to.contains("tag=")) => {
                self.reinvite(message, from).await;
            }
            "INVITE" => self.invite(message, from).await,
            "CANCEL" => {
                self.send(plain(200, "OK", None), from).await;
                if let Some(invite) = self.pending_invite.take() {
                    let ended = respond(&invite, 487, "Request Terminated", Some("uas1"), "", "");
                    self.send(ended, from).await;
                }
            }
            "BYE" => self.send(plain(200, "OK", None), from).await,
            "INFO" => {
                let status = match self.answer {
                    Answer::AcceptWithoutEvents { info } => info.unwrap_or(405),
                    _ => 200,
                };
                self.send(plain(status, "INFO", None), from).await;
            }
            "OPTIONS" => {
                let ok = self.stamped(&plain(200, "OK", Some("uas1")), from);
                self.send(ok, from).await;
            }
            "SUBSCRIBE" => {
                let expires = header(message, "Expires").unwrap_or("120");
                let extra = format!("Expires: {expires}\r\n");
                let ok = respond(message, 200, "OK", Some("sub1"), &extra, "");
                self.send(ok, from).await;
            }
            "REFER" => self.refer(message, from).await,
            _ => {}
        }
    }

    async fn register(&self, message: &str, from: SocketAddr) {
        if let Some(mut answer) = reply(message, PASSWORD) {
            let asked = header(message, "Expires").unwrap_or_default();
            if let Some(granted) = *self.grants.lock().expect("grants")
                && asked != "0"
            {
                let granted = format!(";expires={granted}\r\n");
                answer = answer.replacen(&format!(";expires={asked}\r\n"), &granted, 1);
            }
            self.send(self.stamped(&answer, from), from).await;
        }
    }

    /// Writes into the `Via` where the PBX has seen the engine.
    fn stamped(&self, answer: &str, from: SocketAddr) -> String {
        let Some(ip) = *self.public.lock().expect("public") else {
            return answer.to_owned();
        };
        let seen_at = format!(";rport={};received={ip}", from.port());
        answer.replacen(";rport", &seen_at, 1)
    }

    /// A re-INVITE inside the call (hold, session refresh) is accepted unless rejected.
    async fn reinvite(&self, message: &str, from: SocketAddr) {
        let rejected = self.reject_reinvite.lock().expect("reject_reinvite").take();
        let answer = match rejected {
            Some((code, reason)) => {
                let extra = match code {
                    422 => format!("Min-SE: {LONGER_SESSION}\r\n"),
                    _ => String::new(),
                };
                respond(message, code, reason, Some("uas1"), &extra, "")
            }
            None => {
                let sdp = match self.answer {
                    Answer::AcceptDtls(ours) => dtls_answer_sdp(ours, self.rtp),
                    Answer::AcceptEncrypted => encrypted_answer_sdp(message, self.rtp),
                    Answer::AcceptIce => ice_answer_sdp(self.rtp),
                    _ => answer_sdp_at(self.rtp),
                };
                respond(message, 200, "OK", Some("uas1"), &self.contact(), &sdp)
            }
        };
        self.send(answer, from).await;
    }

    async fn invite(&mut self, message: &str, from: SocketAddr) {
        let plain = |code, reason| respond(message, code, reason, Some("uas1"), "", "");
        let Some(auth) = header(message, "Authorization") else {
            let challenge = format!(
                "WWW-Authenticate: Digest realm=\"{REALM}\", nonce=\"{NONCE}\", algorithm=MD5\r\n"
            );
            let answer = respond(message, 401, "Unauthorized", Some("uas1"), &challenge, "");
            self.send(answer, from).await;
            return;
        };
        if !is_authorized(auth) {
            self.send(plain(403, "Forbidden"), from).await;
            return;
        }
        if let Answer::AcceptLongSessions(least) = self.answer
            && asked_interval(message).is_some_and(|secs| secs < least)
        {
            let extra = format!("Min-SE: {least}\r\n");
            let short = "Session Interval Too Small";
            let answer = respond(message, 422, short, Some("uas1"), &extra, "");
            self.send(answer, from).await;
            return;
        }
        self.send(plain(180, "Ringing"), from).await;
        match self.answer {
            Answer::Busy => self.send(plain(486, "Busy Here"), from).await,
            Answer::RedirectAfterEarlyMedia if !is_redirected(message) => {
                self.play_early_media(message, "", from).await;
                let addr = self.sip.local_addr().expect("addr");
                let there = format!("Contact: <sip:{REDIRECT_TARGET}@{addr}>\r\n");
                let moved = respond(message, 302, "Moved", Some("uas1"), &there, "");
                self.send(moved, from).await;
            }
            Answer::RingForever => self.pending_invite = Some(message.to_owned()),
            _ => self.accept(message, from).await,
        }
    }

    /// Goes through what comes before the answer, then answers.
    async fn accept(&self, message: &str, from: SocketAddr) {
        match self.answer {
            Answer::AcceptAfterRinging => tokio::time::sleep(RINGING_FOR).await,
            Answer::AcceptReliable183 => {
                self.play_early_media(message, "Require: 100rel\r\nRSeq: 1\r\n", from)
                    .await;
            }
            Answer::AcceptAfterEarlyMedia => self.play_early_media(message, "", from).await,
            _ => {}
        }
        let allow = match self.answer {
            Answer::AcceptAllowUpdate => {
                "Allow: INVITE, ACK, BYE, UPDATE\r\nServer: fake PBX 1.0\r\n"
            }
            Answer::AcceptWithoutEvents { info: Some(_) } => "Allow: INVITE, ACK, BYE, INFO\r\n",
            Answer::AcceptWithoutEvents { info: None } => "Allow: INVITE, ACK, BYE\r\n",
            _ => "Server: fake PBX 1.0\r\n",
        };
        let extra = format!("{}{}{allow}", self.contact(), same_timer(message));
        let sdp = match self.answer {
            Answer::AcceptEncrypted => encrypted_answer_sdp(message, self.rtp),
            Answer::AcceptEncryptedAsTagOne(suite) => keyed_answer_sdp(1, suite, self.rtp),
            Answer::AcceptDtls(ours) => dtls_answer_sdp(ours, self.rtp),
            Answer::AcceptIce => ice_answer_sdp(self.rtp),
            Answer::AcceptUnusable => answer_sdp_at(self.rtp).replace("m=audio", "m=image"),
            Answer::AcceptWithoutEvents { .. } => without_events(&answer_sdp_at(self.rtp)),
            _ => answer_sdp_at(self.rtp),
        };
        let branches: &[&str] = if self.answer == Answer::AcceptForked {
            &["uas1", "uas2"]
        } else {
            &["uas1"]
        };
        for tag in branches {
            let ok = respond(message, 200, "OK", Some(tag), &extra, &sdp);
            self.send(ok, from).await;
        }
    }

    async fn play_early_media(&self, message: &str, extra: &str, from: SocketAddr) {
        let headers = format!("{}{extra}", self.contact());
        let sdp = answer_sdp_at(self.rtp);
        let progress = respond(
            message,
            183,
            "Session Progress",
            Some("uas1"),
            &headers,
            &sdp,
        );
        self.send(progress, from).await;
        tokio::time::sleep(EARLY_MEDIA_FOR).await;
    }

    /// Accepts a transfer and reports how it went (RFC 3515).
    async fn refer(&self, message: &str, from: SocketAddr) {
        let refer_to = header(message, "Refer-To").unwrap_or_default();
        // The number alone: the random Call-ID in `Replaces` may hold the same digits.
        let is_to = |number: &str| refer_to.contains(&format!("sip:{number}@"));
        if is_to(SILENT_TARGET) {
            return;
        }
        self.send(respond(message, 202, "Accepted", None, "", ""), from)
            .await;
        let frag = if is_to(FAILING_TARGET) {
            "SIP/2.0 503 Service Unavailable"
        } else {
            "SIP/2.0 200 OK"
        };
        let contact = header(message, "Contact").expect("contact");
        let uri = contact
            .trim_start_matches('<')
            .split('>')
            .next()
            .expect("uri");
        let notify = format!(
            "NOTIFY {uri} SIP/2.0\r\nVia: SIP/2.0/UDP {};branch=z9hG4bKuasnotify\r\nFrom: {}\r\nTo: {}\r\nCall-ID: {}\r\nCSeq: 20 NOTIFY\r\nMax-Forwards: 70\r\nEvent: refer\r\nSubscription-State: terminated;reason=noresource\r\nContent-Type: message/sipfrag;version=2.0\r\nContent-Length: {}\r\n\r\n{frag}",
            self.sip.local_addr().expect("addr"),
            header(message, "To").expect("to"),
            header(message, "From").expect("from"),
            header(message, "Call-ID").expect("call-id"),
            frag.len(),
        );
        self.send(notify, from).await;
    }
}
