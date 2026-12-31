mod gcm;

use super::*;
use crate::media::sdp::keys::{MasterKey, Suite};

fn hex(text: &str) -> Vec<u8> {
    text.as_bytes()
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

fn crypto(suite: Suite) -> Crypto {
    // The RFC 3711 appendix B.3 master key and salt.
    let bytes = hex("E1F97A0D3E018BE0D64FA32C06DE41390EC675AD498AFEEBB6960B3AABE6");
    Crypto {
        tag: 1,
        suite,
        key: MasterKey::from_bytes(suite, &bytes).unwrap(),
    }
}

/// A receiver report: one block about SSRC 0xaabbccdd.
fn report() -> Vec<u8> {
    hex("81c9000711223344aabbccdd00000000000001000000000a0000000000000000")
}

// Produced by libsrtp (through pylibsrtp) from `report()` with the key above: its first and
// second packets. Both suites give the same bytes, since SRTCP always uses an 80-bit tag.
const LIBSRTP_FIRST: &str =
    "81c900071122334425d769607d7b1c4c46dc1a91b9beaf110b6c608805f96a6680000001c99f71516eeca6240188";
const LIBSRTP_SECOND: &str =
    "81c90007112233447f8d60a2bb2bcac378c00375f3602df1b7de2858a8eec13680000002efef60424a25d05721dd";

#[test]
fn our_packets_are_byte_for_byte_what_libsrtp_makes() {
    for suite in [Suite::Aes128Sha1_80, Suite::Aes128Sha1_32] {
        let mut srtcp = Srtcp::new(&crypto(suite));
        assert_eq!(srtcp.protect(&report()).unwrap(), hex(LIBSRTP_FIRST));
        assert_eq!(srtcp.protect(&report()).unwrap(), hex(LIBSRTP_SECOND));
    }
}

#[test]
fn packets_from_libsrtp_open_and_replays_do_not() {
    let mut srtcp = Srtcp::new(&crypto(Suite::Aes128Sha1_80));
    assert_eq!(srtcp.unprotect(&hex(LIBSRTP_SECOND)).unwrap(), report());
    // An older one still inside the window is fine once, a repeat never.
    assert_eq!(srtcp.unprotect(&hex(LIBSRTP_FIRST)).unwrap(), report());
    assert!(srtcp.unprotect(&hex(LIBSRTP_FIRST)).is_none());
    assert!(srtcp.unprotect(&hex(LIBSRTP_SECOND)).is_none());
}

#[test]
fn the_header_stays_readable_and_the_rest_is_hidden() {
    let wire = Srtcp::new(&crypto(Suite::Aes128Sha1_80))
        .protect(&report())
        .unwrap();
    assert_eq!(wire[..CLEAR_PREFIX], report()[..CLEAR_PREFIX]);
    assert_ne!(wire[CLEAR_PREFIX..report().len()], report()[CLEAR_PREFIX..]);
    assert_eq!(wire.len(), report().len() + INDEX_LEN + TAG_LEN);
}

#[test]
fn damaged_or_foreign_packets_are_refused() {
    let wire = hex(LIBSRTP_FIRST);
    let mut srtcp = Srtcp::new(&crypto(Suite::Aes128Sha1_80));
    for position in [0, 5, 12, wire.len() - 15, wire.len() - 1] {
        let mut bad = wire.clone();
        bad[position] ^= 0x01;
        assert!(srtcp.unprotect(&bad).is_none(), "byte {position}");
    }
    assert!(srtcp.unprotect(&wire[..wire.len() - 1]).is_none());
    assert!(srtcp.unprotect(&[0; 4]).is_none());
    let other = Crypto {
        tag: 1,
        suite: Suite::Aes128Sha1_80,
        key: MasterKey::from_bytes(Suite::Aes128Sha1_80, &[7; 30]).unwrap(),
    };
    assert!(Srtcp::new(&other).unprotect(&wire).is_none());
    // Refusals did not use up the packet.
    assert!(srtcp.unprotect(&wire).is_some());
}

#[test]
fn a_packet_without_the_encrypted_flag_is_read_as_it_is() {
    let key = crypto(Suite::Aes128Sha1_80);
    let mut receiver = Srtcp::new(&key);
    let mut wire = report();
    wire.extend_from_slice(&5u32.to_be_bytes());
    let tag = receiver.mac(&wire).unwrap().finalize().into_bytes();
    wire.extend_from_slice(&tag[..TAG_LEN]);
    assert_eq!(receiver.unprotect(&wire).unwrap(), report());
}

#[test]
fn only_valid_rtcp_is_protected_and_the_index_runs_out_safely() {
    let mut srtcp = Srtcp::new(&crypto(Suite::Aes128Sha1_80));
    assert!(srtcp.protect(&[0; 3]).is_none());
    assert!(srtcp.protect(&[0x40; 8]).is_none(), "version must be 2");
    srtcp.sent = INDEX_MASK;
    assert!(srtcp.protect(&report()).is_none());
}

#[test]
fn a_long_exchange_round_trips_in_order_and_out_of_order() {
    let key = crypto(Suite::Aes128Sha1_32);
    let (mut sender, mut receiver) = (Srtcp::new(&key), Srtcp::new(&key));
    let wires: Vec<_> = (0..100)
        .map(|_| sender.protect(&report()).unwrap())
        .collect();
    for wire in wires.iter().take(60) {
        assert_eq!(receiver.unprotect(wire).unwrap(), report());
    }
    // Arriving late, inside the window of 64.
    for wire in wires[60..].iter().rev() {
        assert_eq!(receiver.unprotect(wire).unwrap(), report());
    }
    // Far behind the newest: out of the window.
    assert!(receiver.unprotect(&wires[0]).is_none());
}

#[test]
fn reports_of_a_sender_that_was_replaced_cannot_be_replayed() {
    for suite in Suite::ALL {
        let bytes = vec![7; suite.key_len() + suite.salt_len()];
        let key = Crypto {
            tag: 1,
            suite,
            key: MasterKey::from_bytes(suite, &bytes).unwrap(),
        };
        let from = |ssrc: u8| {
            let mut rtcp = report();
            rtcp[7] = ssrc;
            Srtcp::new(&key).protect(&rtcp).unwrap()
        };
        let (first, second) = (from(1), from(2));
        let mut receiver = Srtcp::new(&key);
        assert!(receiver.unprotect(&first).is_some());
        assert!(receiver.unprotect(&second).is_some());
        assert!(receiver.unprotect(&first).is_none(), "{suite:?}");
        assert!(receiver.unprotect(&second).is_none(), "{suite:?}");
    }
}
