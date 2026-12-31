use super::*;
use crate::Codec;
use crate::media::sdp::Origin;

fn base() -> AudioSdp {
    AudioSdp::offer("192.0.2.1".parse().unwrap(), 4000, &Codec::ALL)
}

fn rules(mode: SrtpMode) -> SrtpRules {
    SrtpRules {
        mode,
        check_tag: false,
    }
}

fn offered(mode: SrtpMode) -> AudioSdp {
    let mut sdp = base();
    offer(&mut sdp, mode).unwrap();
    sdp
}

/// What a peer with SRTP switched on answers with: our first line, under its own key.
fn peer_answer(offer: &AudioSdp) -> AudioSdp {
    let line = &offer.cryptos[0];
    let mut sdp = base();
    sdp.profile = offer.profile;
    sdp.cryptos = vec![Crypto::generate(line.tag, line.suite).unwrap()];
    sdp
}

#[test]
fn the_offer_follows_the_line_setting() {
    let off = offered(SrtpMode::Disabled);
    assert!(off.cryptos.is_empty() && !off.profile.is_secure());
    let optional = offered(SrtpMode::Optional);
    assert_eq!(optional.cryptos.len(), Suite::ALL.len());
    assert!(!optional.profile.is_secure(), "optimistic: keys on RTP/AVP");
    let mandatory = offered(SrtpMode::Mandatory);
    assert!(
        mandatory.profile.is_secure()
            && mandatory
                .render(Origin::new(1, mandatory.addr), 1)
                .contains("RTP/SAVP")
    );
    assert_ne!(
        mandatory.cryptos[0].attribute(),
        mandatory.cryptos[1].attribute()
    );
}

#[test]
fn an_offer_with_keys_survives_render_and_parse() {
    let sdp = offered(SrtpMode::Mandatory);
    let parsed = AudioSdp::parse(&sdp.render(Origin::new(1, sdp.addr), 1)).unwrap();
    assert_eq!(parsed, sdp);
}

#[test]
fn the_answers_key_line_makes_an_encrypted_call() {
    let off = offered(SrtpMode::Optional);
    let ans = peer_answer(&off);
    let keys = read_answer(&off, &ans, rules(SrtpMode::Optional))
        .unwrap()
        .unwrap();
    assert_eq!(keys.local, off.cryptos[0]);
    assert_eq!(keys.remote, ans.cryptos[0]);
}

#[test]
fn an_answer_without_keys_is_plain_rtp_unless_the_line_requires_srtp() {
    let off = offered(SrtpMode::Optional);
    assert_eq!(
        read_answer(&off, &base(), rules(SrtpMode::Optional)).unwrap(),
        None
    );
    let off = offered(SrtpMode::Mandatory);
    assert!(read_answer(&off, &base(), rules(SrtpMode::Mandatory)).is_err());
    let mut secure = base();
    secure.profile = Profile::Savp;
    let off = offered(SrtpMode::Optional);
    assert!(read_answer(&off, &secure, rules(SrtpMode::Optional)).is_err());
}

#[test]
fn an_answer_with_a_suite_we_never_offered_is_refused_whatever_its_tag() {
    let mut off = offered(SrtpMode::Optional);
    off.cryptos.retain(|c| c.suite != Suite::Aes128Sha1_32);
    for tag in [off.cryptos[0].tag, 4, 9] {
        let mut ans = peer_answer(&off);
        ans.cryptos = vec![Crypto::generate(tag, Suite::Aes128Sha1_32).unwrap()];
        for mode in [SrtpMode::Optional, SrtpMode::Mandatory] {
            assert!(read_answer(&off, &ans, rules(mode)).is_err(), "tag {tag}");
        }
    }
}

/// Asterisk 11.0 writes tag 1 into every answer, whichever line it took.
#[test]
fn an_answer_under_the_wrong_tag_gets_our_key_of_its_suite() {
    let off = offered(SrtpMode::Mandatory);
    for line in &off.cryptos {
        let mut ans = peer_answer(&off);
        ans.cryptos = vec![Crypto::generate(1, line.suite).unwrap()];
        let keys = read_answer(&off, &ans, rules(SrtpMode::Mandatory))
            .unwrap()
            .unwrap();
        assert_eq!(&keys.local, line);
        assert_eq!(keys.remote, ans.cryptos[0]);
    }
}

#[test]
fn a_line_that_checks_the_tag_takes_only_the_right_one() {
    let off = offered(SrtpMode::Mandatory);
    let strict = SrtpRules {
        check_tag: true,
        ..rules(SrtpMode::Mandatory)
    };
    for line in &off.cryptos {
        let mut ans = peer_answer(&off);
        for (tag, right) in [(line.tag, true), (line.tag % 4 + 1, false)] {
            ans.cryptos = vec![Crypto::generate(tag, line.suite).unwrap()];
            assert_eq!(read_answer(&off, &ans, strict).is_ok(), right, "{tag}");
        }
    }
}

#[test]
fn every_suite_is_offered_once() {
    let off = offered(SrtpMode::Optional);
    for suite in Suite::ALL {
        let lines = off.cryptos.iter().filter(|c| c.suite == suite).count();
        assert_eq!(lines, 1, "the suite alone has to name our key");
    }
}

#[test]
fn a_disabled_line_ignores_keys_in_the_answer() {
    let off = offered(SrtpMode::Disabled);
    let mut ans = base();
    ans.cryptos = vec![Crypto::generate(1, Suite::Aes128Sha1_80).unwrap()];
    assert_eq!(
        read_answer(&off, &ans, rules(SrtpMode::Disabled)).unwrap(),
        None
    );
}

#[test]
fn we_answer_an_offer_with_our_own_key_under_the_same_tag() {
    let off = offered(SrtpMode::Optional);
    let keys = answer(&off, SrtpMode::Optional).unwrap().unwrap();
    assert_eq!(keys.remote, off.cryptos[0]);
    assert_eq!(keys.local.tag, off.cryptos[0].tag);
    assert_eq!(keys.local.suite, off.cryptos[0].suite);
    assert_ne!(keys.local, keys.remote, "never reuse the offerer's key");
}

#[test]
fn answering_follows_the_policy_table() {
    let plain = base();
    let keyed = offered(SrtpMode::Optional);
    let secure = offered(SrtpMode::Mandatory);
    let mut secure_without_keys = base();
    secure_without_keys.profile = Profile::Savp;

    assert_eq!(answer(&plain, SrtpMode::Disabled).unwrap(), None);
    assert_eq!(answer(&plain, SrtpMode::Optional).unwrap(), None);
    assert!(answer(&plain, SrtpMode::Mandatory).is_err());

    assert_eq!(answer(&keyed, SrtpMode::Disabled).unwrap(), None);
    assert!(answer(&keyed, SrtpMode::Optional).unwrap().is_some());
    assert!(answer(&keyed, SrtpMode::Mandatory).unwrap().is_some());

    assert!(answer(&secure, SrtpMode::Disabled).is_err());
    assert!(answer(&secure, SrtpMode::Optional).unwrap().is_some());

    assert!(answer(&secure_without_keys, SrtpMode::Optional).is_err());
    assert!(answer(&secure_without_keys, SrtpMode::Disabled).is_err());
}

#[test]
fn a_re_invite_may_change_the_peers_key_but_not_the_suite() {
    let off = offered(SrtpMode::Optional);
    let current = answer(&off, SrtpMode::Optional).unwrap().unwrap();

    let same = renegotiate(&current, &off).unwrap();
    assert!(same.remote.has_key_of(&current.remote));
    assert!(same.local.has_key_of(&current.local));

    let mut rekeyed = off.clone();
    rekeyed.cryptos = vec![Crypto::generate(5, current.remote.suite).unwrap()];
    let next = renegotiate(&current, &rekeyed).unwrap();
    assert!(!next.remote.has_key_of(&current.remote));
    assert_eq!(next.local.tag, 5);
    assert!(next.local.has_key_of(&current.local));

    assert_eq!(
        renegotiate(&current, &base()).unwrap(),
        current,
        "no lines: unchanged"
    );
    let mut other_suite = off.clone();
    other_suite.cryptos = vec![Crypto::generate(1, Suite::Aes128Sha1_32).unwrap()];
    assert!(renegotiate(&current, &other_suite).is_err());
}
