use super::*;

fn hex(text: &str) -> Vec<u8> {
    let digits: Vec<u8> = text.bytes().filter(u8::is_ascii_hexdigit).collect();
    digits
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

fn rfc_master() -> MasterKey {
    let mut bytes = hex("E1F97A0D3E018BE0D64FA32C06DE4139");
    bytes.extend(hex("0EC675AD498AFEEBB6960B3AABE6"));
    MasterKey::from_bytes(Suite::Aes128Sha1_80, &bytes).unwrap()
}

fn crypto(suite: Suite, fill: u8) -> Crypto {
    let bytes = vec![fill; suite.key_len() + suite.salt_len()];
    Crypto {
        tag: 1,
        suite,
        key: MasterKey::from_bytes(suite, &bytes).unwrap(),
    }
}

fn rtp(seq: u16, ssrc: u32, payload: &[u8]) -> Vec<u8> {
    let mut packet = vec![0x80, 0x08];
    packet.extend(seq.to_be_bytes());
    packet.extend(0x1234_5678u32.to_be_bytes());
    packet.extend(ssrc.to_be_bytes());
    packet.extend(payload);
    packet
}

#[test]
fn aes_counter_mode_matches_the_nist_vector() {
    // NIST SP 800-38A F.5.1, first block.
    let key: [u8; 16] = hex("2b7e151628aed2a6abf7158809cf4f3c").try_into().unwrap();
    let iv: [u8; 16] = hex("f0f1f2f3f4f5f6f7f8f9fafbfcfdfeff").try_into().unwrap();
    let mut data = hex("6bc1bee22e409f96e93d7e117393172a");
    apply_keystream(&key, &iv, &mut data);
    assert_eq!(data, hex("874d6191b620e3261bef6864990db6ce"));
}

#[test]
fn key_derivation_matches_rfc_3711_appendix_b3() {
    let master = rfc_master();
    let mut key = [0u8; 16];
    let mut auth = [0u8; 20];
    let mut salt = [0u8; 14];
    derive(&master, LABEL_ENCRYPTION, &mut key);
    derive(&master, LABEL_AUTHENTICATION, &mut auth);
    derive(&master, LABEL_SALT, &mut salt);
    assert_eq!(key.to_vec(), hex("C61E7A93744F39EE10734AFE3FF7A087"));
    assert_eq!(salt.to_vec(), hex("30CBBC08863D8C85D49DB34A9AE1"));
    assert_eq!(
        auth.to_vec(),
        hex("CEBE321F6FF7716B6FD4AB49AF256A156D38BAA4")
    );
}

#[test]
fn the_iv_follows_rfc_3711_equation_4_1() {
    let srtp = Srtp::new(&Crypto {
        tag: 1,
        suite: Suite::Aes128Sha1_80,
        key: rfc_master(),
    });
    let (ssrc, index) = (0xCAFE_BABE_u32, 0x0001_2345_6789_u64);
    let salt = u128::from_be_bytes([srtp.keys.salt(), &[0, 0]].concat().try_into().unwrap());
    let expected = salt ^ (u128::from(ssrc) << 64) ^ (u128::from(index) << 16);
    assert_eq!(srtp.iv(ssrc, index), expected.to_be_bytes());
}

#[test]
fn a_packet_survives_protect_and_unprotect_with_either_tag_length() {
    for (suite, tag) in [(Suite::Aes128Sha1_80, 10), (Suite::Aes128Sha1_32, 4)] {
        let key = crypto(suite, 7);
        let (mut tx, mut rx) = (Srtp::new(&key), Srtp::new(&key));
        let packet = rtp(100, 9, b"hello audio");
        let sealed = tx.protect(&packet).unwrap();
        assert_eq!(sealed.len(), packet.len() + tag);
        assert_eq!(sealed[..12], packet[..12], "the header stays readable");
        assert_ne!(&sealed[12..packet.len()], b"hello audio");
        assert_eq!(rx.unprotect(&sealed).unwrap(), packet);
    }
}

#[test]
fn a_damaged_or_forged_packet_is_refused() {
    let key = crypto(Suite::Aes128Sha1_80, 3);
    let (mut tx, mut rx) = (Srtp::new(&key), Srtp::new(&key));
    let sealed = tx.protect(&rtp(1, 9, b"abcdefgh")).unwrap();
    for position in [0usize, 5, 13, sealed.len() - 1] {
        let mut bad = sealed.clone();
        bad[position] ^= 0x01;
        assert!(rx.unprotect(&bad).is_none(), "byte {position} changed");
    }
    let mut other = Srtp::new(&crypto(Suite::Aes128Sha1_80, 4));
    assert!(other.unprotect(&sealed).is_none(), "another key");
    assert!(rx.unprotect(&sealed[..8]).is_none(), "too short");
    assert!(
        rx.unprotect(&sealed).is_some(),
        "the original is still fine"
    );
}

#[test]
fn a_replayed_packet_is_refused_but_a_reordered_one_is_not() {
    let key = crypto(Suite::Aes128Sha1_80, 5);
    let (mut tx, mut rx) = (Srtp::new(&key), Srtp::new(&key));
    let sealed: Vec<Vec<u8>> = (10..14)
        .map(|n| tx.protect(&rtp(n, 9, b"x")).unwrap())
        .collect();
    assert!(rx.unprotect(&sealed[0]).is_some());
    assert!(rx.unprotect(&sealed[3]).is_some());
    assert!(rx.unprotect(&sealed[1]).is_some(), "late but new");
    assert!(rx.unprotect(&sealed[3]).is_none(), "replay of the newest");
    assert!(rx.unprotect(&sealed[1]).is_none(), "replay of a late one");
    assert!(rx.unprotect(&sealed[0]).is_none(), "replay of the first");
    assert!(rx.unprotect(&sealed[2]).is_some(), "the gap is still open");
}

#[test]
fn packets_older_than_the_window_are_refused() {
    let key = crypto(Suite::Aes128Sha1_80, 6);
    let (mut tx, mut rx) = (Srtp::new(&key), Srtp::new(&key));
    let old = tx.protect(&rtp(1, 9, b"x")).unwrap();
    let newer = tx.protect(&rtp(200, 9, b"x")).unwrap();
    assert!(rx.unprotect(&newer).is_some());
    assert!(rx.unprotect(&old).is_none());
}

#[test]
fn the_sequence_number_can_wrap_and_both_sides_follow_the_rollover_counter() {
    let key = crypto(Suite::Aes128Sha1_80, 8);
    let (mut tx, mut rx) = (Srtp::new(&key), Srtp::new(&key));
    let sequence = [65534u16, 65535, 0, 1, 2];
    for (n, seq) in sequence.into_iter().enumerate() {
        let packet = rtp(seq, 9, &[n as u8; 5]);
        let sealed = tx.protect(&packet).unwrap();
        assert_eq!(rx.unprotect(&sealed).unwrap(), packet, "seq {seq}");
    }
    assert_eq!(tx.send.roc, 1);
    assert_eq!(rx.receive.state(9).roc, 1);
}

#[test]
fn a_late_packet_from_before_the_wrap_still_decrypts() {
    let key = crypto(Suite::Aes128Sha1_80, 2);
    let (mut tx, mut rx) = (Srtp::new(&key), Srtp::new(&key));
    let start = tx.protect(&rtp(65534, 9, b"a")).unwrap();
    let before = tx.protect(&rtp(65535, 9, b"b")).unwrap();
    let after = tx.protect(&rtp(0, 9, b"c")).unwrap();
    assert!(rx.unprotect(&start).is_some());
    assert!(rx.unprotect(&after).is_some());
    assert!(
        rx.unprotect(&before).is_some(),
        "late, from before the wrap"
    );
}

#[test]
fn a_new_stream_starts_with_the_first_authentic_packet_of_its_ssrc() {
    let key = crypto(Suite::Aes128Sha1_80, 1);
    let (mut tx, mut rx) = (Srtp::new(&key), Srtp::new(&key));
    let first = tx.protect(&rtp(500, 1, b"a")).unwrap();
    assert!(rx.unprotect(&first).is_some());
    let mut tx2 = Srtp::new(&key);
    let second = tx2.protect(&rtp(5, 2, b"b")).unwrap();
    assert!(rx.unprotect(&second).is_some());
    assert!(rx.unprotect(&first).is_none(), "heard before");
    let next = tx.protect(&rtp(501, 1, b"c")).unwrap();
    assert!(rx.unprotect(&next).is_some(), "the old stream may go on");
}

// RFC 7714 AES-GCM, with packets made by libsrtp (through pylibsrtp). The master key is the bytes
// 1, 2, 3, ... (key, then the 12-byte salt); the payload is `hello gcm payload`.
const GCM_128_RTP: [&str; 2] = [
    "8008000112345678cafebabe88e64d78a3ad9cbce36dab1a4802115c79adb6c1440bfa4ee09aeed9dc404d6528",
    "8008000212345678cafebabeb40a1126fac0d172caa14a661d9ddce12733f5a00d31aff2f05414975f7ffd4d34",
];
const GCM_256_RTP: [&str; 2] = [
    "8008000112345678cafebabe5ef8c0bbb9909a6a85f4228f3c096bd8456dc157ad23a4581defd59ea8efb91f47",
    "8008000212345678cafebabede5a6d482e24ba5e6510a3d07d1ec5a2e4253b0784933157fca02dad78a69f857c",
];

fn counting_key(suite: Suite) -> Crypto {
    let bytes: Vec<u8> = (1..=(suite.key_len() + suite.salt_len()) as u8).collect();
    Crypto {
        tag: 1,
        suite,
        key: MasterKey::from_bytes(suite, &bytes).unwrap(),
    }
}

#[test]
fn gcm_packets_are_byte_for_byte_what_libsrtp_makes() {
    for (suite, expected) in [
        (Suite::Aead128Gcm, GCM_128_RTP),
        (Suite::Aead256Gcm, GCM_256_RTP),
    ] {
        let mut sender = Srtp::new(&counting_key(suite));
        for (seq, wire) in (1..).zip(expected) {
            let plain = rtp(seq, 0xCAFE_BABE, b"hello gcm payload");
            assert_eq!(
                sender.protect(&plain).unwrap(),
                hex(wire),
                "{suite:?} {seq}"
            );
        }
        // And libsrtp's packets open here.
        let mut receiver = Srtp::new(&counting_key(suite));
        for (seq, wire) in (1..).zip(expected) {
            let plain = receiver.unprotect(&hex(wire)).unwrap();
            assert_eq!(plain, rtp(seq, 0xCAFE_BABE, b"hello gcm payload"));
        }
    }
}

#[test]
fn gcm_refuses_damaged_replayed_and_foreign_packets() {
    let suite = Suite::Aead128Gcm;
    let wire = hex(GCM_128_RTP[0]);
    let mut receiver = Srtp::new(&counting_key(suite));
    // The header is authenticated although it is not encrypted.
    for position in [0, 3, 9, 14, wire.len() - 1] {
        let mut bad = wire.clone();
        bad[position] ^= 0x01;
        assert!(receiver.unprotect(&bad).is_none(), "byte {position}");
    }
    assert!(Srtp::new(&crypto(suite, 7)).unprotect(&wire).is_none());
    assert!(receiver.unprotect(&wire[..wire.len() - 1]).is_none());
    assert!(receiver.unprotect(&wire).is_some());
    assert!(receiver.unprotect(&wire).is_none(), "a replay");
}

#[test]
fn gcm_survives_the_sequence_number_rolling_over() {
    for suite in [Suite::Aead128Gcm, Suite::Aead256Gcm] {
        let key = crypto(suite, 5);
        let (mut sender, mut receiver) = (Srtp::new(&key), Srtp::new(&key));
        for seq in [65534u16, 65535, 0, 1] {
            let plain = rtp(seq, 0xCAFE_BABE, b"payload");
            let wire = sender.protect(&plain).unwrap();
            assert_eq!(wire.len(), plain.len() + 16);
            assert_eq!(receiver.unprotect(&wire).unwrap(), plain, "{suite:?} {seq}");
        }
    }
}

#[test]
fn packets_of_a_stream_that_was_replaced_cannot_be_replayed() {
    for suite in Suite::ALL {
        let key = crypto(suite, 7);
        let mut receiver = Srtp::new(&key);
        let packets: Vec<_> = (1..=3)
            .map(|ssrc| Srtp::new(&key).protect(&rtp(1, ssrc, b"voice")).unwrap())
            .collect();
        for packet in &packets {
            assert!(receiver.unprotect(packet).is_some());
        }
        for packet in &packets {
            assert!(receiver.unprotect(packet).is_none(), "{suite:?}");
        }
    }
}
