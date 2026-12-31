//! The SIP and SDP texts of the fake far end.

use std::net::{Ipv4Addr, SocketAddr};

use crate::media::sdp::candidates::IceDescription;

pub(crate) fn method_of(message: &str) -> &str {
    message.split_whitespace().next().unwrap_or_default()
}

pub(crate) fn answer_sdp(rtp_port: u16) -> String {
    answer_sdp_at((Ipv4Addr::LOCALHOST, rtp_port).into())
}

pub(crate) fn answer_sdp_at(rtp: SocketAddr) -> String {
    let (ip, rtp_port) = (rtp.ip(), rtp.port());
    let family = if ip.is_ipv4() { "IP4" } else { "IP6" };
    format!(
        "v=0\r\no=- 1 1 IN {family} {ip}\r\ns=uas\r\nc=IN {family} {ip}\r\nt=0 0\r\nm=audio {rtp_port} RTP/AVP 8 101\r\na=rtpmap:8 PCMA/8000\r\na=rtpmap:101 telephone-event/8000\r\na=fmtp:101 0-16\r\na=ptime:20\r\na=sendrecv\r\n"
    )
}

/// A response that mirrors the request's routing headers.
pub(crate) fn respond(
    request: &str,
    code: u16,
    reason: &str,
    to_tag: Option<&str>,
    extra: &str,
    body: &str,
) -> String {
    let mut out = format!("SIP/2.0 {code} {reason}\r\n");
    for line in request.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        if ["via", "from", "call-id", "cseq"]
            .iter()
            .any(|k| key.eq_ignore_ascii_case(k))
        {
            out.push_str(&format!("{key}:{value}\r\n"));
        } else if key.eq_ignore_ascii_case("to") {
            match to_tag {
                Some(tag) if !value.contains("tag=") => {
                    out.push_str(&format!("To:{value};tag={tag}\r\n"))
                }
                _ => out.push_str(&format!("To:{value}\r\n")),
            }
        }
    }
    out.push_str(extra);
    if !body.is_empty() {
        out.push_str("Content-Type: application/sdp\r\n");
    }
    out.push_str(&format!("Content-Length: {}\r\n\r\n{body}", body.len()));
    out
}

/// How the fake far end describes itself for ICE: one address, and the same words in every call.
pub(crate) fn far_ice(rtp: SocketAddr) -> IceDescription {
    IceDescription {
        ufrag: String::from("farend"),
        password: String::from("the-password-of-the-far-end"),
        ..IceDescription::ours(rtp, None, &[]).expect("an address")
    }
}
