//! Whose names go out: ours, never those of a library.

use super::call::state::dial_answered;
use super::fakes::uas::{Answer, Uas, registered};
use super::{Commands, client, header};
use crate::APP_NAME;

pub(super) fn bears_only_our_name(message: &str) {
    let ours = format!("@{APP_NAME}");
    let call_id = header(message, "Call-ID").expect("Call-ID");
    let random = call_id.strip_suffix(&ours).expect(call_id);
    assert_eq!(random.len(), 32, "{call_id}");
    let lower = message.to_lowercase();
    for library in ["restsend", "rsipstack", "dimpl", "str0m"] {
        assert!(!lower.contains(library), "{message}");
    }
}

#[tokio::test]
async fn every_message_bears_our_name_and_none_that_of_a_library() {
    let uas = Uas::start(Answer::Accept).await;
    let (mut engine, mut events) = client("");
    registered(&uas, &mut engine, &mut events).await;
    let id = dial_answered(&uas, &mut engine, &mut events).await;
    uas.until("the mailbox", |u| !u.requests("SUBSCRIBE").is_empty())
        .await;
    engine.hangup(id).expect("queued");
    uas.until("BYE", |u| !u.requests("BYE").is_empty()).await;

    for method in ["REGISTER", "SUBSCRIBE", "INVITE", "ACK", "BYE"] {
        let sent = uas.requests(method);
        assert!(!sent.is_empty(), "{method}");
        for message in sent {
            bears_only_our_name(&message);
        }
    }
}
