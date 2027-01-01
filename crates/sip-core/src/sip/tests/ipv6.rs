//! The whole engine with a server that is reached over IPv6 only, and with both kinds at once.

use super::call::state::dial_answered;
use super::call::statistics::report;
use super::fakes::uas::{
    Answer, Uas, V6, audio, line_for, next_call, next_call_any, registered, registered_as,
};
use super::{
    Commands, SipClient, TEST_MEDIA_TIMEOUT, TEST_SESSION_TIMER_SECS, WAIT, client, header,
    test_config,
};
use crate::config::simulated_network::{Kind, SimulatedNetwork};
use crate::{CallEnd, CallEvent, EngineConfig, LineId, NetworkBackend};

#[tokio::test]
async fn a_line_registers_and_calls_over_ipv6() {
    let uas = Uas::start_on(V6, Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;
    let id = dial_answered(&uas, &mut engine, &mut events).await;
    uas.media_packet().await;
    let told = report(&mut engine, &mut events).await;
    assert_eq!(told.local_media.ip(), V6);
    assert_eq!(told.media.path.remote.ip(), V6);

    // Our audio is heard too, in the media port that the SDP names.
    let mut packet = vec![0xd5; 172];
    packet[..12].copy_from_slice(&[0x80, 8, 0, 1, 0, 0, 0, 160, 1, 2, 3, 4]);
    let far_end = uas.rtp_socket();
    far_end
        .send_to(&packet, told.local_media)
        .await
        .expect("sent");
    let heard = async {
        while report(&mut engine, &mut events)
            .await
            .media
            .received
            .packets
            == 0
        {}
    };
    tokio::time::timeout(WAIT, heard)
        .await
        .expect("the audio of the far end");

    // Every request names the address and the port that it has come from.
    let from = uas.engine.lock().expect("engine").expect("an address");
    for method in ["REGISTER", "INVITE", "ACK"] {
        let request = uas.requests(method).pop().expect("a request");
        let via = header(&request, "Via").expect("Via");
        assert!(via.contains(&format!("UDP {from}")), "{method}: {via}");
    }
    for method in ["REGISTER", "INVITE"] {
        let request = uas.requests(method).pop().expect("a request");
        let contact = header(&request, "Contact").expect("Contact");
        assert!(contact.contains(&format!("@{from}")), "{method}: {contact}");
    }
    let invite = uas.requests("INVITE").pop().expect("an INVITE");
    assert!(invite.contains("c=IN IP6 ::1"), "{invite}");

    engine.hangup(id).expect("queued");
    while next_call_any(&mut events).await != (id, CallEvent::Ended(CallEnd::LocalHangup)) {}
    uas.until("the BYE", |u| !u.requests("BYE").is_empty())
        .await;
}

#[tokio::test]
async fn a_call_comes_in_over_ipv6() {
    let uas = Uas::start_on(V6, Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;
    let invite = uas.invite_engine("over-six").await;
    let (id, _) = next_call(&mut events).await;
    engine.answer(id, audio()).expect("queued");
    let ok = uas.accepted(1).await;
    assert!(ok.contains("c=IN IP6 ::1"), "{ok}");
    uas.acknowledge(&invite, &ok, 1, "").await;
    uas.media_packet().await;
}

/// Each server gets the port of the socket that reaches it, whichever line came first.
#[tokio::test]
async fn lines_over_ipv4_and_ipv6_work_side_by_side() {
    let four = Uas::start(Answer::Accept).await;
    let six = Uas::start_on(V6, Answer::Accept).await;
    let mut second = line_for(&six);
    second.id = LineId::from_u128(6);
    let (mut engine, mut events) = client("");
    registered(&four, &mut engine, &mut events).await;
    registered_as(&second, &mut engine, &mut events).await;
    for uas in [&four, &six] {
        let from = uas.engine.lock().expect("engine").expect("an address");
        let register = uas.requests("REGISTER").pop().expect("a REGISTER");
        for name in ["Via", "Contact"] {
            let value = header(&register, name).expect("the header");
            assert!(value.contains(&from.to_string()), "{name}: {value}");
        }
    }
    for uas in [&four, &six] {
        let id = format!("over-{}", uas.addr.port());
        uas.invite_engine(&id).await;
        let (call, _) = next_call(&mut events).await;
        engine.reject(call).expect("queued");
        uas.answer_to("INVITE", 1).await;
        while next_call_any(&mut events).await.0 != call {}
    }
}

/// Who has both kinds of address must be looked for with the resolver of the system, not with that of
/// the library, which asks for IPv6 only when there is no IPv4. `localhost` has both on every system,
/// and only IPv6 leads anywhere here.
#[tokio::test]
async fn the_system_turns_the_name_of_a_server_into_its_address() {
    let uas = Uas::start_on(V6, Answer::Accept).await;
    let mut line = line_for(&uas);
    line.domain = String::from("localhost");
    line.sip_server.clone_from(&line.domain);
    let config = test_config("", TEST_MEDIA_TIMEOUT, TEST_SESSION_TIMER_SECS);
    let (mut engine, mut events) = SipClient::start(EngineConfig {
        network: NetworkBackend::Simulated(SimulatedNetwork::new(Kind::Ipv6)),
        ..config
    })
    .expect("engine starts");
    registered_as(&line, &mut engine, &mut events).await;
    let from = uas.engine.lock().expect("engine").expect("an address");
    assert_eq!(from.ip(), V6);
    let register = uas.requests("REGISTER").pop().expect("a REGISTER");
    let via = header(&register, "Via").expect("Via");
    assert!(via.contains(&from.to_string()), "{via}");
}
