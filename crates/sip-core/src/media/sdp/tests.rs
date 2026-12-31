use super::*;

const ADDR: &str = "192.0.2.10";

fn dtmf_pt(sdp: &AudioSdp) -> Option<u8> {
    sdp.dtmf().map(|dtmf| dtmf.payload_type)
}

#[test]
fn telephone_events_follow_the_clock_of_the_codec() {
    let codecs = [Codec::Opus, Codec::Pcma];
    let ours = AudioSdp::offer(ADDR.parse().unwrap(), 40000, &codecs);
    assert_eq!(dtmf_pt(&ours), Some(110), "Opus comes first");
    let g711 = AudioSdp::offer(ADDR.parse().unwrap(), 40000, &[Codec::Pcma]);
    assert_eq!((g711.dtmf.len(), dtmf_pt(&g711)), (1, Some(101)));

    let sdp = "v=0\r\nc=IN IP4 10.0.0.1\r\nm=audio 4000 RTP/AVP 96 8 97 98\r\na=rtpmap:96 opus/48000/2\r\na=rtpmap:97 telephone-event/8000\r\na=rtpmap:98 telephone-event/48000\r\n";
    let offer = AudioSdp::parse(sdp).unwrap();
    let answer = AudioSdp::answer(&offer, ADDR.parse().unwrap(), 5000).unwrap();
    assert_eq!(answer.codecs, vec![(96, Codec::Opus)], "with their number");
    assert_eq!((answer.dtmf.len(), dtmf_pt(&answer)), (1, Some(98)));

    let old = AudioSdp::parse(&sdp.replace(" 98\r\n", "\r\n")).unwrap();
    assert_eq!(dtmf_pt(&old), Some(97), "better than none");
}

#[test]
fn our_offer_survives_a_render_parse_round_trip() {
    let offer = AudioSdp::offer(ADDR.parse().unwrap(), 40000, &Codec::ALL);
    let parsed = AudioSdp::parse(&offer.render(Origin::new(1, offer.addr), 1)).unwrap();
    assert_eq!(parsed, offer);
}

#[test]
fn offer_lists_codecs_before_telephone_event_with_rtpmap_and_ptime() {
    let offer = AudioSdp::offer(ADDR.parse().unwrap(), 40000, &Codec::ALL);
    let text = offer.render(Origin::new(7, offer.addr), 8);
    assert!(text.contains("o=- 7 8 IN IP4 192.0.2.10\r\n"));
    assert!(text.contains("m=audio 40000 RTP/AVP 8 0 9 111 101 110\r\n"));
    assert!(text.contains("a=rtpmap:111 opus/48000/2\r\n"));
    assert!(text.contains("a=fmtp:111 minptime=10;useinbandfec=1\r\n"));
    assert!(text.contains("a=rtpmap:110 telephone-event/48000\r\n"));
    assert!(text.contains("a=rtpmap:9 G722/8000\r\n"));
    assert!(text.contains("a=rtpmap:101 telephone-event/8000\r\n"));
    assert!(text.contains("a=fmtp:101 0-16\r\n"));
    assert!(text.contains("a=ptime:20\r\n") && text.contains("a=sendrecv\r\n"));
}

#[test]
fn asterisk_style_answer_is_parsed() {
    let sdp = "v=0\r\no=- 1 1 IN IP4 192.0.2.7\r\ns=Asterisk\r\nc=IN IP4 192.0.2.7\r\nt=0 0\r\nm=audio 12000 RTP/AVP 8 101\r\na=rtpmap:8 PCMA/8000\r\na=rtpmap:101 telephone-event/8000\r\na=fmtp:101 0-16\r\na=ptime:20\r\na=maxptime:150\r\na=sendrecv\r\n";
    let a = AudioSdp::parse(sdp).unwrap();
    assert_eq!(a.addr, "192.0.2.7".parse::<IpAddr>().unwrap());
    assert_eq!(
        (a.port, a.chosen(), dtmf_pt(&a)),
        (12000, Some((8, Codec::Pcma)), Some(101))
    );
    assert!(!a.is_hold());
}

#[test]
fn dynamic_dtmf_payload_type_is_taken_from_the_peer() {
    let sdp = "v=0\r\nc=IN IP4 10.0.0.1\r\nm=audio 4000 RTP/AVP 0 96\r\na=rtpmap:96 telephone-event/8000\r\n";
    let a = AudioSdp::parse(sdp).unwrap();
    assert_eq!(
        (dtmf_pt(&a), a.chosen()),
        (Some(96), Some((0, Codec::Pcmu)))
    );
}

#[test]
fn answer_picks_the_offerers_first_supported_codec_and_mirrors_direction() {
    let sdp = "v=0\r\nc=IN IP4 10.0.0.1\r\nm=audio 4000 RTP/AVP 18 8 0 101\r\na=rtpmap:101 telephone-event/8000\r\na=sendonly\r\n";
    let offer = AudioSdp::parse(sdp).unwrap();
    let ans = AudioSdp::answer(&offer, ADDR.parse().unwrap(), 5000).unwrap();
    assert_eq!(ans.codecs, vec![(8, Codec::Pcma)]);
    assert_eq!(ans.direction, Direction::RecvOnly);
    assert_eq!(dtmf_pt(&ans), Some(101));
}

#[test]
fn offer_without_a_known_codec_is_refused() {
    let offer = AudioSdp::parse("v=0\r\nc=IN IP4 10.0.0.1\r\nm=audio 4000 RTP/AVP 18\r\n").unwrap();
    assert!(AudioSdp::answer(&offer, ADDR.parse().unwrap(), 5000).is_err());
}

#[test]
fn hold_is_detected_from_zero_address_or_direction() {
    let zero = AudioSdp::parse("v=0\r\nc=IN IP4 0.0.0.0\r\nm=audio 4000 RTP/AVP 0\r\n").unwrap();
    let sendonly =
        AudioSdp::parse("v=0\r\nc=IN IP4 10.0.0.1\r\nm=audio 4000 RTP/AVP 0\r\na=sendonly\r\n")
            .unwrap();
    assert!(zero.is_hold() && sendonly.is_hold());
}

#[test]
fn media_level_connection_and_direction_override_session_level() {
    let sdp = "v=0\r\nc=IN IP4 10.0.0.1\r\na=inactive\r\nm=audio 4000 RTP/AVP 0\r\nc=IN IP4 10.0.0.2\r\na=sendrecv\r\n";
    let a = AudioSdp::parse(sdp).unwrap();
    assert_eq!(
        (a.addr, a.direction),
        ("10.0.0.2".parse().unwrap(), Direction::SendRecv)
    );
}

#[test]
fn garbage_and_missing_audio_are_errors() {
    assert!(AudioSdp::parse("hello").is_err());
    assert!(AudioSdp::parse("v=0\r\nc=IN IP4 10.0.0.1\r\nm=video 4000 RTP/AVP 96\r\n").is_err());
}

#[test]
fn rtcp_mux_and_explicit_rtcp_port_round_trip() {
    let sdp = "v=0\r\nc=IN IP4 10.0.0.1\r\nm=audio 4000 RTP/AVP 0\r\na=rtcp:4005 IN IP4 10.0.0.1\r\na=rtcp-mux\r\n";
    let parsed = AudioSdp::parse(sdp).unwrap();
    assert_eq!(parsed.rtcp_port, Some(4005));
    assert!(parsed.rtcp_mux);
    let rendered = parsed.render(Origin::new(1, parsed.addr), 1);
    assert!(rendered.contains("a=rtcp:4005\r\n"));
    assert!(rendered.contains("a=rtcp-mux\r\n"));
}

fn ours() -> IpAddr {
    ADDR.parse().unwrap()
}

/// The `m=` lines of a description.
fn media_lines(sdp: &str) -> Vec<&str> {
    sdp.lines().filter(|line| line.starts_with("m=")).collect()
}

#[test]
fn every_line_of_the_offer_has_its_place_in_the_answer() {
    let sdp = "v=0\r\nc=IN IP4 10.0.0.1\r\nm=video 4002/2 RTP/AVP 96 97\r\nc=IN IP4 10.0.0.9\r\na=inactive\r\nm=audio 4000 RTP/AVP 8\r\nm=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\na=sendonly\r\n";
    let offer = AudioSdp::parse(sdp).unwrap();
    assert_eq!(offer.addr, "10.0.0.1".parse::<IpAddr>().unwrap());
    assert_eq!(offer.direction, Direction::SendRecv, "that was the video");
    let answer = AudioSdp::answer(&offer, ours(), 5000).unwrap();
    let text = answer.render(Origin::new(1, answer.addr), 1);
    assert_eq!(
        media_lines(&text),
        [
            "m=video 0 RTP/AVP 96 97",
            "m=audio 5000 RTP/AVP 8",
            "m=application 0 UDP/DTLS/SCTP webrtc-datachannel"
        ]
    );
    assert_eq!(AudioSdp::parse(&text).unwrap().others, answer.others);
}

#[test]
fn the_first_audio_we_can_use_is_taken() {
    let sdp = "v=0\r\nc=IN IP4 10.0.0.1\r\nm=audio 4000 TCP/RTP/AVP 8\r\nm=audio 0 RTP/AVP 8\r\nm=audio 4004 RTP/AVP 0\r\nm=audio 4006 RTP/AVP 8\r\n";
    let offer = AudioSdp::parse(sdp).unwrap();
    assert_eq!(offer.port, 4004);
    let answer = AudioSdp::answer(&offer, ours(), 5000).unwrap();
    assert_eq!(
        media_lines(&answer.render(Origin::new(1, answer.addr), 1)),
        [
            "m=audio 0 TCP/RTP/AVP 8",
            "m=audio 0 RTP/AVP 8",
            "m=audio 5000 RTP/AVP 0",
            "m=audio 0 RTP/AVP 8"
        ]
    );
    assert!(AudioSdp::parse("v=0\r\nc=IN IP4 192.0.2.1\r\nm=audio 4 TCP/RTP/AVP 8\r\n").is_err());
    assert!(
        AudioSdp::parse("v=0\r\nc=IN IP4 192.0.2.1\r\nm=audio 4 RTP/AVP 8\r\nm=x\r\n").is_err()
    );
}

/// RFC 3264 section 6.1, and section 8.4 for a call we hold ourselves.
#[test]
fn the_direction_of_the_answer_fits_the_offer() {
    for (offered, answered, held) in [
        ("sendrecv", Direction::SendRecv, Direction::SendOnly),
        ("sendonly", Direction::RecvOnly, Direction::Inactive),
        ("recvonly", Direction::SendOnly, Direction::SendOnly),
        ("inactive", Direction::Inactive, Direction::Inactive),
    ] {
        let sdp = format!("v=0\r\nc=IN IP4 10.0.0.1\r\nm=audio 4000 RTP/AVP 8\r\na={offered}\r\n");
        let offer = AudioSdp::parse(&sdp).unwrap();
        let answer = AudioSdp::answer(&offer, ours(), 5000).unwrap();
        assert_eq!(answer.direction, answered, "{offered}");
        assert_eq!(answer.direction.held(), held, "{offered}, held by us");
    }
}

#[test]
fn audio_that_is_switched_off_stays_off_in_the_answer() {
    let sdp = "v=0\r\nc=IN IP4 10.0.0.1\r\nm=audio 0 RTP/AVP 18\r\n";
    let offer = AudioSdp::parse(sdp).unwrap();
    assert!(offer.is_off() && offer.is_hold());
    let answer = AudioSdp::answer(&offer, ours(), 5000).unwrap();
    let text = answer.render(Origin::new(1, answer.addr), 1);
    assert_eq!(media_lines(&text), ["m=audio 0 RTP/AVP 0"]);
    assert!(!text.contains("a="), "{text}");
}

const WITH_ICE: &str = "v=0\r\nc=IN IP4 0.0.0.0\r\na=ice-ufrag:abcd\r\na=ice-pwd:0123456789012345678901\r\nm=audio 9 RTP/AVP 0\r\na=candidate:1 1 UDP 2130706431 10.0.0.1 4000 typ host\r\n";

/// RFC 8839 section 4.2.5: neither is a failure of ICE, and the first is no hold.
#[test]
fn a_call_with_ice_needs_no_address_in_the_connection_line() {
    let sdp = AudioSdp::parse(WITH_ICE).unwrap();
    assert!(!sdp.is_hold() && sdp.ice.is_some());
    let named = WITH_ICE.replace("0.0.0.0", "phone.example.com");
    assert!(AudioSdp::parse(&named).unwrap().ice.is_some());
    let named = named.replace("ice-ufrag", "other");
    assert!(AudioSdp::parse(&named).is_err(), "nobody looks the name up");
}

#[test]
fn a_far_end_that_gave_ice_up_is_called_without_it() {
    let sdp = AudioSdp::parse(&format!("{WITH_ICE}a=ice-mismatch\r\n")).unwrap();
    assert_eq!(sdp.ice, None);
}

#[test]
fn the_addresses_the_checks_have_chosen_are_read() {
    let line = "a=remote-candidates:2 192.0.2.3 45665 1 192.0.2.3 45664\r\n";
    let sdp = AudioSdp::parse(&format!("{WITH_ICE}{line}")).unwrap();
    let chosen = sdp.ice.unwrap().chosen;
    assert_eq!(chosen, Some("192.0.2.3:45664".parse().unwrap()));
    let broken = AudioSdp::parse(&format!("{WITH_ICE}a=remote-candidates:1 x\r\n")).unwrap();
    assert_eq!(broken.ice.unwrap().chosen, None);
}

/// RFC 3264 section 8: during a call only the version in `o=` may change.
#[test]
fn a_new_address_of_the_audio_leaves_the_origin_alone() {
    let mut sdp = AudioSdp::offer(ADDR.parse().unwrap(), 40000, &[Codec::Pcma]);
    let origin = Origin::new(7, sdp.addr);
    let before = sdp.render(origin, 1);
    sdp.addr = "2001:db8::9".parse().unwrap();
    let after = sdp.render(origin, 2);
    assert!(before.contains("o=- 7 1 IN IP4 192.0.2.10\r\n"));
    assert!(after.contains("o=- 7 2 IN IP4 192.0.2.10\r\n"), "{after}");
    assert!(after.contains("c=IN IP6 2001:db8::9\r\n"), "{after}");
}

#[test]
fn the_audio_and_its_candidates_move_together() {
    let mut sdp = AudioSdp::parse(&WITH_ICE.replace("0.0.0.0", "10.0.0.1")).unwrap();
    let there: IpAddr = "64:ff9b::10.0.0.1".parse().unwrap();
    sdp.move_to(|_| there);
    assert_eq!(sdp.addr, there);
    let ice = sdp.ice.expect("ICE");
    let [moved, old] = ice.candidates.as_slice() else {
        panic!("{ice:?}");
    };
    assert_eq!(moved.addr(), (there, 4000).into());
    assert_eq!(old.addr(), "10.0.0.1:4000".parse().unwrap());
}
