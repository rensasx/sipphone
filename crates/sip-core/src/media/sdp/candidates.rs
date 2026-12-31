//! Where one side may be reached (ICE, RFC 8839): writing it; `transport` reads it. The checks are in
//! `media/nat/`.

use std::fmt;
use std::net::{IpAddr, SocketAddr};

use is::Candidate;

/// What one side says about itself in its SDP (RFC 8839). The password is what the checks are
/// authenticated with, so `Debug` does not show it.
#[derive(Clone, PartialEq, Eq)]
pub struct IceDescription {
    pub ufrag: String,
    pub password: String,
    pub candidates: Vec<Candidate>,
    /// A server that only answers checks (`a=ice-lite`).
    pub lite: bool,
    /// The address of the other side that the checks have chosen (`a=remote-candidates`), said only
    /// by the side that chooses, and only in a later offer.
    pub chosen: Option<SocketAddr>,
}

impl fmt::Debug for IceDescription {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IceDescription")
            .field("ufrag", &self.ufrag)
            .field("password", &"<redacted>")
            .field("candidates", &self.candidates)
            .field("lite", &self.lite)
            .field("chosen", &self.chosen)
            .finish()
    }
}

impl IceDescription {
    /// The SDP lines, each ending in CRLF.
    pub fn attributes(&self) -> String {
        let mut out = format!(
            "a=ice-options:ice2\r\na=ice-ufrag:{}\r\na=ice-pwd:{}\r\n",
            self.ufrag, self.password
        );
        for candidate in &self.candidates {
            out.push_str(&format!("a={}\r\n", candidate.to_sdp_string()));
        }
        out.push_str("a=end-of-candidates\r\n");
        if let Some(chosen) = self.chosen {
            let (ip, port) = (chosen.ip(), chosen.port());
            out.push_str(&format!("a=remote-candidates:1 {ip} {port}\r\n"));
        }
        out
    }

    /// Names every candidate by the address that `reach` makes of its own. The old one stays, too: our
    /// address on a TURN server may well reach what our socket does not.
    pub fn move_to(&mut self, reach: impl Fn(IpAddr) -> IpAddr) {
        let mut left = Vec::new();
        for candidate in &mut self.candidates {
            let ip = reach(candidate.addr().ip());
            if ip != candidate.addr().ip() {
                match with_ip(candidate, ip) {
                    Ok(moved) => left.push(std::mem::replace(candidate, moved)),
                    Err(err) => tracing::debug!(%err, "an ICE candidate stays where it was"),
                }
            }
        }
        self.candidates.append(&mut left);
    }

    /// Whether the far end still has the credentials it had. New ones mean that it has started anew, so
    /// that the checks have to as well (RFC 8445 section 9).
    pub fn is_same_session(&self, other: &Self) -> bool {
        self.ufrag == other.ufrag && self.password == other.password
    }
}

/// The same candidate at another IP. Its text has the address in the fifth place (RFC 8839 section
/// 5.1), and nothing but the text can be changed.
fn with_ip(candidate: &Candidate, ip: IpAddr) -> Result<Candidate, is::IceError> {
    let text = candidate.to_sdp_string();
    let mut fields: Vec<&str> = text.split_whitespace().collect();
    let ip = ip.to_string();
    if let Some(address) = fields.get_mut(4) {
        *address = &ip;
    }
    Candidate::from_sdp_string(&fields.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn description() -> IceDescription {
        let local = "10.0.0.5:4000".parse().expect("an address");
        IceDescription {
            ufrag: String::from("abcd"),
            password: String::from("a-long-secret-password"),
            candidates: vec![Candidate::host(local, "udp").expect("a candidate")],
            lite: false,
            chosen: None,
        }
    }

    #[test]
    fn only_the_address_that_was_chosen_is_named_as_chosen() {
        let mut ours = description();
        let lines = ours.attributes();
        assert!(lines.contains("a=ice-ufrag:abcd\r\na=ice-pwd:a-long-secret-password\r\n"));
        assert!(!lines.contains("remote-candidates"), "{lines}");
        ours.chosen = Some("192.0.2.7:5000".parse().expect("an address"));
        let lines = ours.attributes();
        assert!(
            lines.ends_with("a=remote-candidates:1 192.0.2.7 5000\r\n"),
            "{lines}"
        );
    }

    #[test]
    fn new_credentials_are_a_new_session_and_new_addresses_are_not() {
        let ours = description();
        let mut other = description();
        other.candidates.clear();
        assert!(ours.is_same_session(&other));
        other.password = String::from("another");
        assert!(!ours.is_same_session(&other));
    }

    #[test]
    fn a_candidate_moves_to_another_ip_and_stays_the_same_otherwise() {
        let mut theirs = description();
        let seen =
            "candidate:7 1 udp 1694498815 198.51.100.2 5000 typ srflx raddr 10.0.0.5 rport 4000";
        let seen = Candidate::from_sdp_string(seen).expect("a candidate");
        theirs.candidates.push(seen.clone());
        theirs.move_to(|ip| match ip.to_string().as_str() {
            "198.51.100.2" => "64:ff9b::198.51.100.2".parse().expect("an address"),
            _ => ip,
        });
        let [host, moved, old] = theirs.candidates.as_slice() else {
            panic!("{theirs:?}");
        };
        assert_eq!(host, &description().candidates[0]);
        assert_eq!(old, &seen, "a relay may reach it as it is");
        let address = "[64:ff9b::198.51.100.2]:5000".parse().expect("an address");
        assert_eq!(moved.addr(), address);
        assert_eq!((moved.kind(), moved.prio()), (seen.kind(), seen.prio()));
    }
}
