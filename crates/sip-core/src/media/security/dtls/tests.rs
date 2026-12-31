//! Both ends of a handshake in memory.

use super::*;
use crate::DtlsCertificate;
use crate::media::security::srtp::Srtp;

fn ends(expected_by_client: Option<Fingerprint>) -> (Handshake, Handshake) {
    let new = || Identity::generate(DtlsCertificate::Ecdsa).unwrap();
    ends_with(new(), new(), expected_by_client)
}

fn ends_with(
    client: Identity,
    server: Identity,
    expected_by_client: Option<Fingerprint>,
) -> (Handshake, Handshake) {
    let (of_client, of_server) = (client.fingerprint(), server.fingerprint());
    let expected = expected_by_client.unwrap_or(of_server);
    let now = Instant::now();
    (
        Handshake::new(client, Role::Client, expected, now).unwrap(),
        Handshake::new(server, Role::Server, of_client, now).unwrap(),
    )
}

type Outcome = SipResult<(Option<SrtpKeys>, Option<SrtpKeys>)>;

/// Carries the datagrams over until both have nothing to say.
fn shake(client: &mut Handshake, server: &mut Handshake) -> Outcome {
    let now = Instant::now();
    let first = client.advance(now)?;
    let (mut client_keys, mut server_keys) = (first.keys, None);
    let mut to_server = first.datagrams;
    while !to_server.is_empty() {
        let mut to_client = Vec::new();
        for datagram in to_server.drain(..) {
            let progress = server.receive(&datagram, now)?;
            to_client.extend(progress.datagrams);
            server_keys = server_keys.or(progress.keys);
        }
        for datagram in to_client {
            let progress = client.receive(&datagram, now)?;
            to_server.extend(progress.datagrams);
            client_keys = client_keys.or(progress.keys);
        }
    }
    Ok((client_keys, server_keys))
}

#[test]
fn both_ends_get_the_same_keys_and_can_read_each_other() {
    let (mut client, mut server) = ends(None);
    let (client, server) = shake(&mut client, &mut server).unwrap();
    let (client, server) = (client.unwrap(), server.unwrap());
    assert!(client.local.has_key_of(&server.remote));
    assert!(client.remote.has_key_of(&server.local));
    assert!(!client.local.has_key_of(&client.remote));

    let packet = [&[0x80, 8, 0, 1, 0, 0, 0, 160, 1, 2, 3, 4][..], &[0x55; 160]].concat();
    let sealed = Srtp::new(&client.local).protect(&packet).unwrap();
    assert_ne!(sealed[12..172], packet[12..]);
    let opened = Srtp::new(&server.remote).unprotect(&sealed);
    assert_eq!(opened.as_deref(), Some(&packet[..]));
}

/// The object identifier of an RSA key (RFC 8017 appendix A.1), as it stands in a certificate.
const RSA_KEY: [u8; 9] = [0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, 1];

fn is_rsa(identity: &Identity) -> bool {
    let certificate = &identity.0.certificate;
    certificate.windows(RSA_KEY.len()).any(|at| at == RSA_KEY)
}

/// RFC 5280 section 4.1.2.5: a date up to 2049 is a `UTCTime`, a later one a `GeneralizedTime`.
#[test]
fn no_certificate_of_ours_is_valid_for_centuries() {
    const UTC_TIME: [u8; 2] = [0x17, 13];
    for kind in DtlsCertificate::ALL {
        let certificate = Identity::generate(kind).unwrap().0.certificate;
        let dates: Vec<&[u8]> = certificate
            .windows(15)
            .filter(|at| at.starts_with(&UTC_TIME) && at.ends_with(b"Z"))
            .collect();
        let [from, until] = dates[..] else {
            panic!("{kind:?}: {} dates before 2050", dates.len());
        };
        assert!(from[2..] < until[2..], "{kind:?}");
    }
}

#[test]
fn every_pair_of_certificates_makes_the_same_keys() {
    for of_client in DtlsCertificate::ALL {
        for of_server in DtlsCertificate::ALL {
            let client = Identity::generate(of_client).unwrap();
            let server = Identity::generate(of_server).unwrap();
            assert_eq!(is_rsa(&client), of_client == DtlsCertificate::Rsa);
            let (mut client, mut server) = ends_with(client, server, None);
            let (client, server) = shake(&mut client, &mut server).unwrap();
            let (client, server) = (client.unwrap(), server.unwrap());
            assert!(client.local.has_key_of(&server.remote));
            assert!(client.remote.has_key_of(&server.local));
        }
    }
}

#[test]
fn an_rsa_certificate_the_sdp_does_not_name_is_refused_from_either_side() {
    let new = |kind| Identity::generate(kind).unwrap();
    let somebody = Fingerprint::of(b"somebody else");
    let (mut client, mut server) = ends_with(
        new(DtlsCertificate::Ecdsa),
        new(DtlsCertificate::Rsa),
        Some(somebody),
    );
    let err = shake(&mut client, &mut server).unwrap_err().to_string();
    assert!(err.contains("not who the call says it is"), "{err}");

    let (client, server) = (new(DtlsCertificate::Rsa), new(DtlsCertificate::Ecdsa));
    let now = Instant::now();
    let of_server = server.fingerprint();
    let mut client = Handshake::new(client, Role::Client, of_server, now).unwrap();
    let mut server = Handshake::new(server, Role::Server, somebody, now).unwrap();
    let err = shake(&mut client, &mut server).unwrap_err().to_string();
    assert!(err.contains("not who the call says it is"), "{err}");
}

/// Whether both ends get their keys when every other one of the first datagrams is lost. A loss that
/// never stops could hit the same part of a certificate each time it is repeated.
fn survives_losses(client: Identity, server: Identity) -> bool {
    let (mut client, mut server) = ends_with(client, server, None);
    let (mut now, mut sent) = (Instant::now(), 0);
    let mut arriving = |datagrams: Vec<Vec<u8>>| -> Vec<Vec<u8>> {
        let mut arrived = Vec::new();
        for datagram in datagrams {
            sent += 1;
            if sent > 8 || sent % 2 == 0 {
                arrived.push(datagram);
            }
        }
        arrived
    };
    let (mut client_has_keys, mut server_has_keys) = (false, false);
    let (mut to_client, mut to_server) = (Vec::new(), Vec::new());
    for _ in 0..200 {
        let mut steps = vec![client.advance(now).unwrap()];
        for datagram in arriving(std::mem::take(&mut to_client)) {
            steps.push(client.receive(&datagram, now).unwrap());
        }
        for step in steps {
            client_has_keys |= step.keys.is_some();
            to_server.extend(step.datagrams);
        }
        let mut steps = vec![server.advance(now).unwrap()];
        for datagram in arriving(std::mem::take(&mut to_server)) {
            steps.push(server.receive(&datagram, now).unwrap());
        }
        for step in steps {
            server_has_keys |= step.keys.is_some();
            to_client.extend(step.datagrams);
        }
        if client_has_keys && server_has_keys {
            return true;
        }
        now += std::time::Duration::from_millis(250);
    }
    false
}

/// FreeSWITCH makes RSA 4096 for itself, whose certificate needs more than one datagram.
#[test]
fn a_long_rsa_certificate_gets_through_a_network_that_loses_datagrams() {
    let far = || Identity::rsa(4096).unwrap();
    for ours in DtlsCertificate::ALL {
        let ours = || Identity::generate(ours).unwrap();
        assert!(survives_losses(ours(), far()));
        assert!(survives_losses(far(), ours()));
    }
}

#[test]
fn a_certificate_the_sdp_does_not_name_ends_the_handshake_without_keys() {
    let (mut client, mut server) = ends(Some(Fingerprint::of(b"somebody else")));
    let err = shake(&mut client, &mut server).unwrap_err().to_string();
    assert!(err.contains("not who the call says it is"), "{err}");
}

#[test]
fn garbage_does_not_end_a_handshake() {
    let (mut client, mut server) = ends(None);
    for junk in [&[22u8][..], &[22, 254, 253, 0, 0], &[63; 900], &[20; 13]] {
        assert!(server.receive(junk, Instant::now()).unwrap().keys.is_none());
    }
    let (client, server) = shake(&mut client, &mut server).unwrap();
    assert!(client.is_some() && server.is_some());
}

#[test]
fn exactly_one_side_opens_the_handshake() {
    assert_eq!(Role::answering(Some(Setup::ActPass)), Role::Client);
    assert_eq!(Role::answering(Some(Setup::Active)), Role::Server);
    assert_eq!(Role::answering(Some(Setup::Passive)), Role::Client);
    // RFC 4145 section 4: active in an offer and passive in an answer when nothing is said.
    assert_eq!(Role::answering(None), Role::Server);
    assert_eq!(Role::answered(None), Role::Client);
    for role in [Role::Client, Role::Server] {
        assert_ne!(Role::answered(Some(role.setup())), role);
    }
}
