use super::*;
use crate::media::rtp::socket::hear;

/// RFC 5769 section 2.2: a response with SOFTWARE, XOR-MAPPED-ADDRESS, MESSAGE-INTEGRITY and
/// FINGERPRINT.
const RESPONSE: [u8; 80] = [
    0x01, 0x01, 0x00, 0x3c, 0x21, 0x12, 0xa4, 0x42, 0xb7, 0xe7, 0xa7, 0x01, 0xbc, 0x34, 0xd6, 0x86,
    0xfa, 0x87, 0xdf, 0xae, 0x80, 0x22, 0x00, 0x0b, 0x74, 0x65, 0x73, 0x74, 0x20, 0x76, 0x65, 0x63,
    0x74, 0x6f, 0x72, 0x20, 0x00, 0x20, 0x00, 0x08, 0x00, 0x01, 0xa1, 0x47, 0xe1, 0x12, 0xa6, 0x43,
    0x00, 0x08, 0x00, 0x14, 0x2b, 0x91, 0xf5, 0x99, 0xfd, 0x9e, 0x90, 0xc3, 0x8c, 0x74, 0x89, 0xf9,
    0x2a, 0xf9, 0xba, 0x53, 0xf0, 0x6b, 0xe7, 0xd7, 0x80, 0x28, 0x00, 0x04, 0xc0, 0x7d, 0x4c, 0x96,
];

fn question() -> Query {
    Query {
        id: RESPONSE[8..20].try_into().unwrap(),
    }
}

/// An answer with one attribute.
fn answer(id: Id, kind: u16, value: &[u8]) -> Vec<u8> {
    let mut out = message(BINDING_SUCCESS, id);
    push_attribute(&mut out, kind, value);
    out
}

#[test]
fn the_vector_of_the_rfc_is_read() {
    let address = question().read(&RESPONSE);
    assert_eq!(address, Some("192.0.2.1:32853".parse().unwrap()));
}

#[test]
fn an_answer_to_another_question_is_not_ours() {
    assert_eq!(Query::new().unwrap().read(&RESPONSE), None);
}

#[test]
fn an_old_server_with_a_plain_address_will_do() {
    let old = answer(
        question().id,
        MAPPED_ADDRESS,
        &[0, 1, 0x1f, 0x90, 203, 0, 113, 7],
    );
    let address = question().read(&old);
    assert_eq!(address, Some("203.0.113.7:8080".parse().unwrap()));
}

#[test]
fn a_cut_or_empty_answer_gives_no_address() {
    for len in 0..RESPONSE.len() {
        assert_eq!(question().read(&RESPONSE[..len]), None, "{len} bytes");
    }
    let nowhere = answer(question().id, MAPPED_ADDRESS, &[0, 1, 0, 0, 0, 0, 0, 0]);
    assert_eq!(question().read(&nowhere), None);
}

#[tokio::test]
async fn a_server_that_answers_the_second_time_tells_our_address() {
    let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let ours = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let at = server.local_addr().unwrap();
    tokio::spawn(async move {
        let mut buf = [0u8; 64];
        hear(&server, &mut buf).await.unwrap();
        let (len, from) = hear(&server, &mut buf).await.unwrap();
        assert_eq!((len, &buf[..2]), (20, &[0u8, 1][..]));
        let id = buf[8..20].try_into().unwrap();
        let value = [0, 1, 0x1f, 0x90, 203, 0, 113, 7];
        let sent = server
            .send_to(&answer(id, MAPPED_ADDRESS, &value), from)
            .await;
        sent.unwrap();
    });
    let address = public_address(&ours, at).await.unwrap();
    assert_eq!(address, "203.0.113.7:8080".parse().unwrap());
}

#[tokio::test]
async fn a_silent_server_costs_its_time_and_no_more() {
    let silent = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let ours = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let begun = std::time::Instant::now();
    let result = public_address(&ours, silent.local_addr().unwrap()).await;
    assert!(result.unwrap_err().to_string().contains("does not answer"));
    assert!(begun.elapsed() < ATTEMPT_WAIT * (ATTEMPTS + 1));
}

#[test]
fn a_check_is_answered_with_the_address_it_came_from() {
    let query = Query::new().unwrap();
    for from in ["203.0.113.7:61000", "[2001:db8::7]:61000"] {
        let from: SocketAddr = from.parse().unwrap();
        let answer = super::answer(&query.request(), from).unwrap();
        assert_eq!(query.read(&answer), Some(from));
    }
    assert_eq!(
        super::answer(&RESPONSE, "192.0.2.1:1".parse().unwrap()),
        None
    );
    assert_eq!(
        super::answer(&[0, 1, 0], "192.0.2.1:1".parse().unwrap()),
        None
    );
}

/// RFC 8489 section 6.3.1: what has to be understood and is not is named in a 420.
#[test]
fn a_check_with_something_we_must_know_and_do_not_is_refused() {
    let from = "192.0.2.1:1".parse().unwrap();
    let mut check = Query::new().unwrap().request();
    push_attribute(&mut check, 0x8022, b"optional");
    let answered = super::answer(&check, from).unwrap();
    assert_eq!(answered[..2], BINDING_SUCCESS.to_be_bytes());

    push_attribute(&mut check, 0x0024, &[0; 4]);
    let refused = super::answer(&check, from).unwrap();
    assert_eq!(refused[..2], BINDING_ERROR.to_be_bytes());
    assert_eq!(refused[4..20], check[4..20], "the same question");
    let named = Message::read(&refused).unwrap().attributes;
    assert_eq!(
        named,
        [
            (ERROR_CODE, &[0, 0, 4, 20][..]),
            (UNKNOWN_ATTRIBUTES, &[0, 0x24][..])
        ]
    );
}

/// RFC 8489 section 5: the length in the header is that of the whole message, in steps of four.
#[test]
fn a_check_that_is_not_whole_is_not_answered() {
    let from = "192.0.2.1:1".parse().unwrap();
    let mut whole = Query::new().unwrap().request();
    push_attribute(&mut whole, 0x8022, b"optional");
    assert!(super::answer(&whole, from).is_some());
    assert!(super::answer(&whole[..whole.len() - 4], from).is_none());

    let mut with_tail = whole.clone();
    with_tail.extend_from_slice(&[0; 4]);
    assert!(super::answer(&with_tail, from).is_none());

    let mut no_length = whole.clone();
    no_length[2..4].fill(0);
    assert!(super::answer(&no_length, from).is_none());

    // The attribute claims more than there is.
    let mut cut = whole;
    cut[23] = 9;
    assert!(super::answer(&cut, from).is_none());
}

/// On Windows a datagram that found no listener comes back as an error of the next read. It must not
/// cost the attempt: the server is asked once.
#[tokio::test]
async fn an_error_before_the_answer_costs_no_attempt() {
    let server = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let ours = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let at = server.local_addr().unwrap();
    let nobody = UdpSocket::bind("127.0.0.1:0").await.unwrap();
    let gone = nobody.local_addr().unwrap();
    drop(nobody);
    ours.send_to(b"anybody?", gone).await.unwrap();
    let asked = tokio::spawn(async move {
        let mut buf = [0u8; 64];
        let (_, from) = hear(&server, &mut buf).await.unwrap();
        let id = buf[8..20].try_into().unwrap();
        let value = [0, 1, 0x1f, 0x90, 203, 0, 113, 7];
        let sent = server
            .send_to(&answer(id, MAPPED_ADDRESS, &value), from)
            .await;
        sent.unwrap();
        let again = tokio::time::timeout(ATTEMPT_WAIT, hear(&server, &mut buf)).await;
        assert!(again.is_err(), "asked again");
    });
    public_address(&ours, at).await.unwrap();
    asked.await.unwrap();
}
