use rsipstack::sip::SipMessage;

use super::*;
use crate::sip::tests::robustness::fuzz_text;

const ANSWER: &str = r#"Digest username="algorithm=SHA256", realm="a\", algorithm=SHA256", response="r", algorithm=SHA256-sess, qop=auth"#;

fn message(first: &str, headers: &[(&str, &str)]) -> SipMessage {
    let lines: String = headers
        .iter()
        .map(|(name, value)| format!("{name}: {value}\r\n"))
        .collect();
    let text = format!(
        "{first}\r\nVia: SIP/2.0/UDP 10.0.0.1;branch=z9hG4bKx\r\nFrom: <sip:a@pbx.test>;tag=a\r\nTo: <sip:a@pbx.test>\r\nCall-ID: c\r\nCSeq: 2 REGISTER\r\n{lines}Content-Length: 0\r\n\r\n"
    );
    SipMessage::try_from(text.as_bytes()).unwrap()
}

#[test]
fn the_hash_has_the_name_of_the_challenge_and_quoted_text_stays() {
    let right = ANSWER.replace("SHA256-sess", "SHA-256-sess");
    assert_eq!(corrected(ANSWER), Some(right.clone()));
    assert_eq!(corrected(&right), None);
    assert_eq!(corrected("Digest response=\"r\", algorithm=MD5"), None);
    assert_eq!(corrected("Digest algorithm="), None);
    assert_eq!(corrected("Digest username=\"\\"), None);

    for name in ["Authorization", "Proxy-Authorization"] {
        let SipMessage::Request(request) = message(
            "REGISTER sip:pbx.test SIP/2.0",
            &[(name, ANSWER), ("Expires", "60")],
        ) else {
            panic!("a request");
        };
        let count = request.headers.iter().count();
        let text = name_correctly(request);
        assert_eq!(text.headers.iter().count(), count);
        let text = text.to_string();
        assert!(text.contains(&format!("{name}: {right}\r\n")), "{text}");
    }
}

fn answerable(challenges: &[&str]) -> Vec<String> {
    let headers: Vec<_> = challenges
        .iter()
        .map(|hash| {
            format!("Digest realm=\"pbx.test\", nonce=\"n\", algorithm={hash}, qop=\"auth\"")
        })
        .collect();
    let headers: Vec<_> = headers
        .iter()
        .map(|value| ("WWW-Authenticate", value.as_str()))
        .collect();
    let SipMessage::Response(response) = message("SIP/2.0 401 Unauthorized", &headers) else {
        panic!("a response");
    };
    keep_answerable(response)
        .headers
        .iter()
        .filter(|header| matches!(header, Header::WwwAuthenticate(_)))
        .map(ToString::to_string)
        .collect()
}

/// RFC 8760 section 2.4.
#[test]
fn a_challenge_with_an_unknown_hash_gives_way_to_the_next_one() {
    let left = answerable(&["SHA-512-256", "SHA-256", "MD5"]);
    assert_eq!(left.len(), 2, "{left:?}");
    assert!(left[0].contains("algorithm=SHA-256"), "the order stays");
    assert_eq!(answerable(&["SHA-512-256"]).len(), 1, "nothing better");
}

/// The challenges that are left of these, told by their nonce.
fn left_of(challenges: &[(&str, &str)]) -> Vec<String> {
    let SipMessage::Response(response) = message("SIP/2.0 401 Unauthorized", challenges) else {
        panic!("a response");
    };
    let left = keep_answerable(response);
    let nonces = left.headers.iter().filter_map(|header| {
        let text = header.to_string();
        let (_, nonce) = text.split_once("nonce=\"")?;
        nonce.split('"').next().map(str::to_owned)
    });
    nonces.collect()
}

#[test]
fn another_scheme_or_a_digest_over_the_body_gives_way() {
    let bearer = ("WWW-Authenticate", r#"Bearer realm="r", nonce="bearer""#);
    let whole = (
        "WWW-Authenticate",
        r#"Digest realm="r", nonce="whole", algorithm=MD5, qop="auth-int""#,
    );
    let plain = (
        "WWW-Authenticate",
        r#"Digest realm="r", nonce="plain", algorithm=MD5, qop="auth""#,
    );
    let old = ("Proxy-Authenticate", r#"Digest realm="r", nonce="old""#);
    assert_eq!(left_of(&[bearer, whole, plain, old]), ["plain", "old"]);
    assert_eq!(left_of(&[bearer, whole]), ["whole"]);
    assert_eq!(left_of(&[bearer]), ["bearer"]);
}

#[test]
fn mutated_challenges_and_answers_do_no_harm() {
    fuzz_text(&[ANSWER], |value| {
        std::hint::black_box(corrected(value));
    });
    let challenge = r#"Digest realm="pbx.test", nonce="n", algorithm=SHA-256, qop="auth,auth-int""#;
    fuzz_text(&[challenge], |value| {
        // A line break would begin another header.
        let value = value.replace(['\r', '\n'], " ");
        let header = Header::WwwAuthenticate(value.into());
        std::hint::black_box(fit_of(&header));
    });
}
