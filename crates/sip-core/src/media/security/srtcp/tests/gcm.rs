use super::super::*;
use crate::media::sdp::keys::MasterKey;

fn hex(text: &str) -> Vec<u8> {
    text.as_bytes()
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

fn counting_key(suite: Suite) -> Crypto {
    let bytes: Vec<u8> = (1..=(suite.key_len() + suite.salt_len()) as u8).collect();
    Crypto {
        tag: 1,
        suite,
        key: MasterKey::from_bytes(suite, &bytes).unwrap(),
    }
}

fn report() -> Vec<u8> {
    hex("81c9000711223344aabbccdd00000000000001000000000a0000000000000000")
}

// Made by libsrtp (through pylibsrtp): the first two SRTCP packets of each suite.
const GCM_128: [&str; 2] = [
    "81c900071122334496e7e3c1674a9714765ee55324b5a84c35b8d51b64671082c0e105860c02af78a4ff205db724d5d380000001",
    "81c90007112233448abe0a7181e82a56098d8482d9cc27894406cc31b4f40258671b93717bb5d56a77f83ba7f298fe7280000002",
];
const GCM_256: [&str; 2] = [
    "81c900071122334424aa7e4d8472f977eecef1109b9263f1d739a1644ac41ebfdb4e4cf049dd1a4b88ac851e024a727980000001",
    "81c9000711223344b02ad8d90bacfe1fd6d0d96bf15b27a0bda1ec700c5a0c06d2d3b4e7680ece6c6ba76a86276e672380000002",
];

#[test]
fn gcm_reports_are_byte_for_byte_what_libsrtp_makes_and_open_again() {
    for (suite, expected) in [(Suite::Aead128Gcm, GCM_128), (Suite::Aead256Gcm, GCM_256)] {
        let mut sender = Srtcp::new(&counting_key(suite));
        let mut receiver = Srtcp::new(&counting_key(suite));
        for wire in expected {
            assert_eq!(sender.protect(&report()).unwrap(), hex(wire), "{suite:?}");
            assert_eq!(receiver.unprotect(&hex(wire)).unwrap(), report());
        }
    }
}

#[test]
fn gcm_reports_refuse_damage_replays_and_other_keys() {
    let suite = Suite::Aead128Gcm;
    let wire = hex(GCM_128[0]);
    let mut receiver = Srtcp::new(&counting_key(suite));
    // The header and the index word are authenticated data.
    for position in [0, 5, 12, wire.len() - 5, wire.len() - 1] {
        let mut bad = wire.clone();
        bad[position] ^= 0x01;
        assert!(receiver.unprotect(&bad).is_none(), "byte {position}");
    }
    assert!(receiver.unprotect(&wire[..wire.len() - 1]).is_none());
    let other = Crypto {
        tag: 1,
        suite,
        key: MasterKey::from_bytes(suite, &[7; 28]).unwrap(),
    };
    assert!(Srtcp::new(&other).unprotect(&wire).is_none());
    assert!(receiver.unprotect(&wire).is_some());
    assert!(receiver.unprotect(&wire).is_none(), "a replay");
}
