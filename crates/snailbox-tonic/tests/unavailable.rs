//! When the RPC Store gets no answer it can read from the scripted snailbox.v1 service, the call
//! fails as `StoreError::Unavailable`: the service answers with a value that is no core value,
//! or no service listens at the address. Each call crosses a real connection to 127.0.0.1, or
//! is refused there.

mod common;

use common::{key, new_message, prefix, store_of};
use snailbox::store::{Store, StoreError};
use snailbox_proto::v1;
use snailbox_tonic::RpcStore;
use snailbox_tonic_scripted::ScriptedService;

fn cause_of(error: StoreError) -> String {
    let StoreError::Unavailable { cause } = error else {
        panic!("the call failed as {error:?}, not as Unavailable");
    };
    cause.to_string()
}

#[test]
fn a_show_answered_with_no_message_fails_as_unavailable() {
    let service = ScriptedService::start();
    service.answer_show(Ok(v1::ShowResponse { message: None }));

    let error = store_of(&service)
        .show(&prefix("0b6f"))
        .expect_err("an answer with no Message cannot be read");

    assert_eq!(cause_of(error), "the message field is missing");
}

#[test]
fn a_create_answered_with_an_id_that_is_no_uuid_fails_as_unavailable() {
    let service = ScriptedService::start();
    service.answer_create(Ok(v1::CreateResponse {
        id: "not a uuid".to_owned(),
    }));

    let error = store_of(&service)
        .create(&key("retry-1"), &new_message())
        .expect_err("an id that is no UUID cannot be read");

    assert_eq!(cause_of(error), "the id field holds no valid value");
}

#[test]
fn a_call_to_an_address_no_service_listens_at_fails_as_unavailable() {
    // The address of a service that has stopped: its port was bound, so it is a real address,
    // and nothing listens there any more.
    let address = ScriptedService::start().address().to_owned();
    let mut store = RpcStore::new(&address).expect("the address is valid");

    let error = store
        .create(&key("retry-1"), &new_message())
        .expect_err("no service answers");

    assert!(
        matches!(error, StoreError::Unavailable { .. }),
        "the call failed as {error:?}, not as Unavailable"
    );
}
