//! The RPC Store's inbox_mark against the scripted snailbox.v1 service when the service answers:
//! it sends the Receiver, the state and the id prefixes to mark, and returns when the service
//! says they are marked. The call crosses a real connection to 127.0.0.1.

mod common;

use common::{name, prefix, store_of};
use snailbox::message::DeliveryState;
use snailbox::store::Store;
use snailbox_proto::v1;
use snailbox_tonic_scripted::ScriptedService;

#[test]
fn inbox_mark_sends_the_receiver_the_state_and_the_prefixes_in_order() {
    let service = ScriptedService::start();
    service.answer_inbox_mark(Ok(v1::InboxMarkResponse {}));

    store_of(&service)
        .inbox_mark(
            &name("bob"),
            DeliveryState::Archived,
            &[prefix("0b6f"), prefix("7c1d")],
        )
        .expect("the service marked the Deliveries");

    let received = service.inbox_marks_received();
    assert_eq!(received.len(), 1);
    assert_eq!(
        received[0].message,
        v1::InboxMarkRequest {
            receiver: "bob".to_owned(),
            state: v1::DeliveryState::Archived.into(),
            prefixes: vec!["0b6f".to_owned(), "7c1d".to_owned()],
        }
    );
}
