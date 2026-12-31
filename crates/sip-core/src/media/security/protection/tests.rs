use super::*;
use crate::Codec;
use crate::DtlsCertificate;
use crate::media::sdp::Origin;

const RULES: SrtpRules = SrtpRules {
    mode: SrtpMode::Dtls,
    check_tag: false,
};

fn plain() -> AudioSdp {
    AudioSdp::offer("192.0.2.1".parse().unwrap(), 4000, &[Codec::Pcma])
}

fn dtls_offer() -> (AudioSdp, Identity) {
    let identity = Identity::generate(DtlsCertificate::Ecdsa).unwrap();
    let mut sdp = plain();
    offer(&mut sdp, SrtpMode::Dtls, Some(&identity)).unwrap();
    (sdp, identity)
}

fn sdes_offer() -> AudioSdp {
    let mut sdp = plain();
    offer(&mut sdp, SrtpMode::Mandatory, None).unwrap();
    sdp
}

#[test]
fn a_dtls_line_offers_what_webrtc_does_and_no_keys() {
    let (sdp, identity) = dtls_offer();
    let text = sdp.render(Origin::new(1, sdp.addr), 1);
    assert!(text.contains("UDP/TLS/RTP/SAVPF 8"), "{text}");
    assert!(text.contains(&format!("a=fingerprint:{}", identity.fingerprint())));
    assert!(text.contains("a=setup:actpass") && text.contains("a=rtcp-mux"));
    assert!(!text.contains("a=crypto"));
}

#[test]
fn an_answer_mirrors_the_profile_and_both_sides_agree_on_the_roles() {
    let (offered, identity) = dtls_offer();
    for mode in [SrtpMode::Optional, SrtpMode::Mandatory, SrtpMode::Dtls] {
        let chosen = answer(&offered, mode).unwrap();
        let ours = Identity::generate(DtlsCertificate::Ecdsa)
            .unwrap()
            .fingerprint();
        let mut reply = AudioSdp::answer(&offered, offered.addr, 5000).unwrap();
        chosen.describe(&mut reply, Some(ours));
        assert_eq!(reply.profile, Profile::DtlsSavpf);
        assert_eq!(
            chosen,
            Protection::Dtls {
                role: Role::Client,
                theirs: identity.fingerprint()
            }
        );
        let seen = read_answer(&offered, &reply, RULES).unwrap();
        assert_eq!(
            seen,
            Protection::Dtls {
                role: Role::Server,
                theirs: ours
            }
        );
    }
}

#[test]
fn a_dtls_line_takes_nothing_less() {
    for offered in [plain(), sdes_offer()] {
        let err = answer(&offered, SrtpMode::Dtls).unwrap_err().to_string();
        assert!(err.contains("DTLS") && err.contains("488"), "{err}");
    }
    let (offered, _) = dtls_offer();
    assert!(read_answer(&offered, &plain(), RULES).is_err());
}

#[test]
fn a_line_without_encryption_refuses_dtls() {
    let (offered, _) = dtls_offer();
    assert!(answer(&offered, SrtpMode::Disabled).is_err());
}

#[test]
fn keys_in_the_sdp_go_first_when_the_offer_has_both() {
    let mut both = sdes_offer();
    both.dtls = dtls_offer().0.dtls;
    let chosen = answer(&both, SrtpMode::Optional).unwrap();
    assert!(matches!(chosen, Protection::Sdes(_)));
    assert!(answer(&both, SrtpMode::Dtls).unwrap().is_dtls());
}

#[test]
fn a_running_call_keeps_its_protection() {
    let (offered, _) = dtls_offer();
    let current = answer(&offered, SrtpMode::Dtls).unwrap();
    assert_eq!(renegotiate(&current, &offered).unwrap(), current);
    let (another, _) = dtls_offer();
    assert!(
        renegotiate(&current, &another).is_err(),
        "another certificate"
    );
    assert!(renegotiate(&Protection::Plain, &offered).is_err());
    assert_eq!(
        renegotiate(&Protection::Plain, &plain()).unwrap(),
        Protection::Plain
    );
}

#[test]
fn a_protection_tells_where_its_keys_come_from_and_who_makes_them() {
    let ours = Fingerprint::of(b"ours");
    let (offered, identity) = dtls_offer();
    let dtls = answer(&offered, SrtpMode::Dtls).unwrap();
    assert_eq!(dtls.key_exchange(), Some(KeyExchange::Dtls));
    let parties = dtls.parties(Some(ours)).unwrap();
    assert!(parties.we_open);
    assert_eq!(parties.our_fingerprint, ours.to_string());
    assert_eq!(
        parties.their_fingerprint,
        identity.fingerprint().to_string()
    );
    let waiting = Protection::Dtls {
        role: Role::Server,
        theirs: ours,
    };
    assert!(!waiting.parties(Some(ours)).unwrap().we_open);

    let sdes = answer(&sdes_offer(), SrtpMode::Optional).unwrap();
    assert_eq!(sdes.key_exchange(), Some(KeyExchange::Sdes));
    for protection in [sdes, Protection::Plain] {
        assert_eq!(protection.parties(Some(ours)), None);
    }
    assert_eq!(Protection::Plain.key_exchange(), None);
}
