//! Robustness: every parser of untrusted input gets thousands of mutated inputs and must not panic.
//!
//! Deterministic (fixed seed) and dependency-free; a cheap stand-in until `cargo-fuzz` targets exist.

use std::hint::black_box;
use std::time::{Instant, SystemTime};

use rsipstack::sip::Request;

use crate::media::audio::codec;
use crate::media::nat::fake_turn::{self, FakeTurn, Out};
use crate::media::nat::ice::{Ice, IceTerms};
use crate::media::nat::stun;
use crate::media::nat::turn::Relay;
use crate::media::rtcp::Rtcp;
use crate::media::rtp::{DtmfEvent, Packet, RxStats};
use crate::media::sdp::candidates::IceDescription;
use crate::media::sdp::certificate::Fingerprint;
use crate::media::sdp::keys::{Crypto, Suite};
use crate::media::sdp::{AudioSdp, Origin};
use crate::media::security::dtls::{Handshake, Identity, Role};
use crate::media::security::protection;
use crate::media::security::srtcp::Srtcp;
use crate::media::security::srtp::Srtp;
use crate::sip::blf::dialog_info::DialogInfo;
use crate::sip::blf::dialogs::Dialogs;
use crate::sip::blf::pidf;
use crate::sip::lists::resource_list;
use crate::sip::message;
use crate::sip::message::subscription_state::SubscriptionState;
use crate::sip::mwi::summary::parse_mwi_summary;
use crate::sip::transport::pinning::extract_spki_der;
use crate::{Codec, DtlsCertificate, SrtpMode};

const ROUNDS: usize = 3000;

/// xorshift64: deterministic, so a failure reproduces.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
}

/// One mutation of `seed`: flipped bytes, a cut, an insertion or a repeated chunk.
fn mutate(rng: &mut Rng, seed: &[u8]) -> Vec<u8> {
    let mut data = seed.to_vec();
    for _ in 0..=rng.below(4) {
        match rng.below(4) {
            0 if !data.is_empty() => {
                let i = rng.below(data.len());
                data[i] = rng.next() as u8;
            }
            1 => data.truncate(rng.below(data.len() + 1)),
            2 => {
                let i = rng.below(data.len() + 1);
                let extra: Vec<u8> = (0..rng.below(16)).map(|_| rng.next() as u8).collect();
                data.splice(i..i, extra);
            }
            _ if !data.is_empty() => {
                let start = rng.below(data.len());
                let end = start + rng.below(data.len() - start);
                let chunk = data[start..end].to_vec();
                data.extend(chunk);
            }
            _ => data.push(rng.next() as u8),
        }
    }
    data
}

/// Runs `check` on `ROUNDS` mutations of every seed, plus the seeds themselves.
fn fuzz(seeds: &[&[u8]], mut check: impl FnMut(&[u8])) {
    let mut rng = Rng(0x5eed_1234_abcd_0001);
    for seed in seeds {
        check(seed);
        for _ in 0..ROUNDS {
            check(&mutate(&mut rng, seed));
        }
    }
}

pub(in crate::sip) fn fuzz_text(seeds: &[&str], mut check: impl FnMut(&str)) {
    let seeds: Vec<&[u8]> = seeds.iter().map(|s| s.as_bytes()).collect();
    fuzz(&seeds, |bytes| check(&String::from_utf8_lossy(bytes)));
}

const SDP: &str = "v=0\r\no=- 1 1 IN IP4 10.0.0.1\r\ns=-\r\nc=IN IP4 10.0.0.1\r\nt=0 0\r\n\
m=audio 4000 RTP/SAVP 9 0 8 101\r\na=rtpmap:101 telephone-event/8000\r\na=fmtp:101 0-16\r\n\
a=crypto:1 AES_CM_128_HMAC_SHA1_80 inline:WVNfX19zZW1jdGwgKCkgewkyMjA7fQp9CnVubGVz\r\n\
a=rtcp:4001\r\na=rtcp-mux\r\na=ptime:20\r\na=sendrecv\r\n";

const WEBRTC_SDP: &str = "v=0\r\no=- 1 1 IN IP4 10.0.0.1\r\ns=-\r\nc=IN IP4 10.0.0.1\r\nt=0 0\r\n\
a=fingerprint:sha-256 AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99\r\n\
m=audio 4000 UDP/TLS/RTP/SAVPF 8\r\na=setup:actpass\r\na=ice-ufrag:abcd\r\na=ice-pwd:0123456789012345678901\r\n\
a=candidate:1 1 UDP 2130706431 10.0.0.1 4000 typ host\r\n\
a=candidate:2 1 UDP 1694498815 203.0.113.7 61000 typ srflx raddr 10.0.0.1 rport 4000\r\n\
a=rtcp-mux\r\na=sendrecv\r\n";

/// A video, a refused audio and then the one we take, with the outcome of ICE.
const STREAMS_SDP: &str = "v=0\r\no=- 1 1 IN IP6 ::1\r\ns=-\r\nt=0 0\r\na=ice-lite\r\n\
m=video 4002/2 RTP/AVP 96\r\nc=IN IP4 224.2.1.1/127/2\r\na=rtpmap:96 VP8/90000\r\n\
m=audio 0 RTP/AVP 0\r\n\
m=audio 4000 RTP/AVPF 8\r\nc=IN IP4 10.0.0.1\r\na=ice-mismatch\r\n\
a=remote-candidates:1 10.0.0.2 5000 2 10.0.0.2 5001\r\na=rtcp:4001 IN IP4 10.0.0.1\r\na=sendonly\r\n\
m=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\na=sctp-port:5000\r\n";

const REQUEST: &str = "INVITE sip:1001@10.0.0.1 SIP/2.0\r\nVia: SIP/2.0/UDP 10.0.0.2;branch=z9hG4bKx\r\n\
From: <sip:a@pbx>;tag=a\r\nTo: <sip:1001@pbx>;tag=b\r\nCall-ID: c\r\nCSeq: 2 INVITE\r\n\
Require: 100rel, timer,foo\r\nContent-Type: application/sdp;charset=x\r\nContent-Encoding: gzip\r\n\
Content-Disposition: session;handling=optional\r\nContent-Length: 5\r\n\r\nv=0\r\n";

const DIALOG_INFO: &str = r#"<?xml version="1.0"?>
<dialog-info xmlns="urn:ietf:params:xml:ns:dialog-info" version="7" state="full" entity="sip:1002@pbx">
<dialog id="a1" call-id="c1" local-tag="lt" remote-tag="rt" direction="recipient">
<state>early</state></dialog></dialog-info>"#;

const PIDF: &str = r#"<presence entity="sip:1002@pbx"><tuple id="t"><status><basic>closed</basic></status></tuple></presence>"#;

const MWI: &str =
    "Messages-Waiting: yes\r\nMessage-Account: sip:*97@pbx\r\nVoice-Message: 2/8 (0/2)\r\n";

const LIST_TYPE: &str =
    "multipart/related;type=\"application/rlmi+xml\";start=\"<i@pbx>\";boundary=\"B\"";

const LIST: &str = "--B\r\nContent-ID: <i@pbx>\r\nContent-Type: application/rlmi+xml\r\n\r\n\
<list uri=\"sip:parking@pbx\" version=\"3\" fullState=\"true\"><resource uri=\"sip:701@pbx\"><name>701</name>\
<instance id=\"a\" state=\"active\" cid=\"p@pbx\"/></resource></list>\r\n\
--B\r\nContent-ID: <p@pbx>\r\nContent-Type: application/dialog-info+xml\r\n\r\n\
<dialog-info version=\"1\" state=\"full\"><dialog id=\"1\"><state>confirmed</state></dialog></dialog-info>\r\n--B--\r\n";

#[test]
fn the_list_parser_survives_mutated_input() {
    assert!(resource_list::parse(LIST_TYPE, LIST).is_some());
    fuzz_text(&[LIST], |body| {
        black_box(resource_list::parse(LIST_TYPE, body));
    });
    fuzz_text(&[LIST_TYPE], |content_type| {
        black_box(resource_list::parse(content_type, LIST));
    });
}

#[test]
fn text_parsers_survive_mutated_input() {
    fuzz_text(&[SDP], |body| {
        black_box(AudioSdp::parse(body).ok());
    });
    fuzz_text(&[WEBRTC_SDP], |body| {
        if let Ok(sdp) = AudioSdp::parse(body) {
            black_box(protection::answer(&sdp, SrtpMode::Dtls).ok());
            black_box(sdp.render(Origin::new(1, sdp.addr), 1));
        }
    });
    fuzz_text(&[STREAMS_SDP], |body| {
        if let Ok(sdp) = AudioSdp::parse(body) {
            let answer = AudioSdp::answer(&sdp, sdp.addr, 4000);
            black_box(
                answer
                    .map(|ours| ours.render(Origin::new(1, ours.addr), 1))
                    .ok(),
            );
        }
    });
    fuzz_text(&[REQUEST, &REQUEST.replace("INVITE", "INFO")], |text| {
        if let Ok(request) = Request::try_from(text.as_bytes()) {
            black_box(message::refusal(&request, true));
            black_box(message::names_dialog(&request));
            black_box(message::sdp_of(&request));
        }
    });
    fuzz_text(&[DIALOG_INFO, PIDF], |body| {
        if let Some(info) = DialogInfo::parse(body) {
            let mut calls = Dialogs::default();
            black_box(calls.apply(info));
            black_box((calls.presence(), calls.pickup()));
        }
        black_box(pidf::read(body));
    });
    fuzz_text(&[MWI], |body| {
        black_box(parse_mwi_summary(body));
    });
    fuzz_text(
        &[
            "active;expires=60",
            "terminated;reason=timeout;retry-after=30",
        ],
        |value| {
            black_box(SubscriptionState::parse(value));
        },
    );
    fuzz_text(
        &["1 AEAD_AES_256_GCM inline:WVNfX19zZW1jdGwgKCkgewkyMjA7fQp9CnVubGVzc2xmZWZ3ZWVr"],
        |value| {
            black_box(Crypto::parse(value));
        },
    );
}

#[test]
fn rtp_and_rtcp_parsers_survive_mutated_packets() {
    let rtp = Packet {
        marker: true,
        payload_type: 0,
        seq: 65535,
        timestamp: 160,
        ssrc: 7,
        payload: vec![0x55; 160],
    }
    .encode();
    let dtmf = [5u8, 0x8a, 0x03, 0x20];
    let report = Rtcp::new(9).report(&RxStats::default(), Instant::now(), SystemTime::now());
    let mut rtcp = Rtcp::new(9);
    fuzz(&[&rtp, &dtmf, &report], |data| {
        if let Some(p) = Packet::parse(data) {
            black_box(DtmfEvent::parse(&p.payload));
        }
        black_box(DtmfEvent::parse(data));
        black_box(rtcp.read(data, Instant::now(), SystemTime::now()));
    });
}

#[test]
fn srtp_and_srtcp_unprotect_survive_mutated_packets() {
    let rtp = Packet {
        marker: false,
        payload_type: 0,
        seq: 1,
        timestamp: 160,
        ssrc: 7,
        payload: vec![0x55; 160],
    }
    .encode();
    let report = Rtcp::new(7).report(&RxStats::default(), Instant::now(), SystemTime::now());
    for suite in Suite::ALL {
        let crypto = Crypto::generate(1, suite).unwrap();
        let sealed_rtp = Srtp::new(&crypto).protect(&rtp).unwrap();
        let sealed_rtcp = Srtcp::new(&crypto).protect(&report).unwrap();
        let mut srtp = Srtp::new(&crypto);
        let mut srtcp = Srtcp::new(&crypto);
        fuzz(&[&sealed_rtp, &sealed_rtcp], |data| {
            black_box(srtp.unprotect(data));
            black_box(srtcp.unprotect(data));
        });
    }
}

#[test]
fn decoders_survive_mutated_audio() {
    for codec in Codec::ALL {
        let tone: Vec<i16> = (0..codec.samples_per_packet())
            .map(|at| (at as i16 % 40 - 20) * 400)
            .collect();
        let packet = codec::encoder(codec).encode(&tone);
        let mut decoder = codec::decoder(codec);
        fuzz(&[&packet], |data| {
            // Whatever comes, one packet is never more than 120 ms of sound (RFC 6716 section 2.1.4).
            let longest = codec.sample_rate() as usize * 120 / 1000;
            assert!(decoder.decode(data).len() <= longest.max(4 * data.len()));
        });
    }
}

#[test]
fn a_mutated_certificate_is_survived() {
    let certified = rcgen::generate_simple_self_signed(vec![String::from("pbx")]).unwrap();
    let der = certified.cert.der().to_vec();
    assert!(extract_spki_der(&der).is_some());
    fuzz(&[&der], |data| {
        black_box(extract_spki_der(data));
    });
}

/// What a TURN server sends, or somebody in its name.
#[test]
fn a_relay_survives_mutated_datagrams() {
    let now = Instant::now();
    let (ours, far) = (
        "192.0.2.1:4000".parse().unwrap(),
        "192.0.2.2:5000".parse().unwrap(),
    );
    let mut server = FakeTurn::new("192.0.2.9:6000".parse().unwrap());
    let mut answer_to = |request: &[u8]| match server.client_sent(request, ours, now) {
        Some(Out::Client(answer)) => answer,
        _ => panic!("no answer"),
    };
    let start = || {
        let mut relay = Relay::new(fake_turn::account(), false, true, now).unwrap();
        let request = relay.advance(now).unwrap().remove(0);
        (relay, request)
    };
    // Nobody signs the first answer, so whatever comes under the right id is looked at.
    let (mut relay, request) = start();
    let challenge = answer_to(&request);
    fuzz(&[&challenge], |data| {
        let (mut relay, request) = start();
        let mut data = data.to_vec();
        if let Some(id) = data.get_mut(8..20) {
            id.copy_from_slice(&request[8..20]);
        }
        black_box(relay.receive(&data, now).ok());
        black_box(relay.advance(now).ok());
    });
    relay.receive(&challenge, now).unwrap();
    // The address, and then a channel: nothing but the signed answer counts.
    for _ in 0..2 {
        let request = relay.advance(now).unwrap().remove(0);
        let answer = answer_to(&request);
        fuzz(&[&answer], |data| {
            if data != answer {
                black_box(relay.receive(data, now).ok());
            }
        });
        relay.receive(&answer, now).unwrap();
        relay.send(b"x", far, now).unwrap();
    }
    let through_channel = server.peer_sent(b"hello", far, now).unwrap();
    let outside = fake_turn::indication([1; 12], far, b"hello");
    fuzz(&[&through_channel, &outside], |data| {
        black_box(relay.receive(data, now).ok());
    });
    let read = relay.receive(&through_channel, now).unwrap();
    assert_eq!(read, Some((far, &b"hello"[..])));
}

#[test]
fn stun_ice_and_dtls_survive_mutated_datagrams() {
    let (here, there) = (
        "192.0.2.1:4000".parse().unwrap(),
        "192.0.2.2:5000".parse().unwrap(),
    );
    let ours = IceDescription::ours(here, None, &[]).unwrap();
    let theirs = IceDescription::ours(there, None, &[]).unwrap();
    let now = Instant::now();
    let ice = |ours: &IceDescription, theirs: &IceDescription, local, we_offered| {
        Ice::new(&IceTerms {
            ours: ours.clone(),
            theirs: theirs.clone(),
            local,
            we_offered,
        })
    };
    let check = ice(&theirs, &ours, there, false).advance(now).remove(0).0;
    let query = stun::Query::new().unwrap();
    let mut agent = ice(&ours, &theirs, here, true);
    fuzz(&[&check, &query.request()], |data| {
        black_box(query.read(data));
        black_box(stun::answer(data, there));
        agent.receive(data, there.into(), now);
    });

    let nobody = Fingerprint::of(b"nobody");
    let side = |role| {
        Handshake::new(
            Identity::generate(DtlsCertificate::Ecdsa).unwrap(),
            role,
            nobody,
            now,
        )
        .unwrap()
    };
    let hello = side(Role::Client).advance(now).unwrap().datagrams.remove(0);
    let mut server = side(Role::Server);
    fuzz(&[&hello], |data| {
        black_box(server.receive(data, now).ok());
    });
}
