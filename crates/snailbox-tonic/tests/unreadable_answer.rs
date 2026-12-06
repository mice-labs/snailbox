//! When the scripted snailbox.v1 service answers with a value the RPC Store cannot decode (a
//! missing field, an id that is no UUID), the call fails as `StoreError::Unavailable`, except a
//! `create`, which fails as `StoreError::OutcomeUnknown` because the Message may have been
//! stored. `inbox_mark` has no answer to decode, so no test here answers it with an undecodable
//! value. The two tests that fail `inbox_list` and `create` with an internal status that carries
//! no readable `StoreFailure` details are not about an undecodable answer: `store_error_from`
//! reads that status as `StoreError::Unavailable`. Each call crosses a real connection to
//! 127.0.0.1. A call that gets no answer at all, or an Unavailable status, is sent again; those
//! are in `retry.rs`.

mod common;

use common::{key, name, new_message, no_filter, prefix, store_of, STORED_ID};
use snailbox::store::{Store, StoreError};
use snailbox_proto::v1;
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
fn a_create_answered_with_an_id_that_is_no_uuid_fails_as_outcome_unknown() {
    let service = ScriptedService::start();
    service.answer_create(Ok(v1::CreateResponse {
        id: "not a uuid".to_owned(),
    }));

    let error = store_of(&service)
        .create(&key("retry-1"), &new_message())
        .expect_err("an id that is no UUID cannot be read");

    let StoreError::OutcomeUnknown { cause } = error else {
        panic!("the call failed as {error:?}, not as OutcomeUnknown");
    };
    assert_eq!(cause.to_string(), "the id field holds no valid value");
}

#[test]
fn a_create_the_service_failed_with_an_internal_status_fails_as_unavailable() {
    let service = ScriptedService::start();
    service.answer_create(Err(tonic::Status::internal("boom")));

    let error = store_of(&service)
        .create(&key("retry-1"), &new_message())
        .expect_err("the service failed the Create");

    assert!(
        matches!(error, StoreError::Unavailable { .. }),
        "the call failed as {error:?}, not as Unavailable"
    );
}

fn listed_message_with_no_created_at() -> v1::ListedMessage {
    v1::ListedMessage {
        id: STORED_ID.to_owned(),
        sender: "alice".to_owned(),
        receivers: vec!["bob".to_owned()],
        subject: "lunch".to_owned(),
        body: None,
        parent: None,
        created_at: None,
    }
}

#[test]
fn an_inbox_list_the_service_failed_with_an_internal_status_fails_as_unavailable() {
    let service = ScriptedService::start();
    service.answer_inbox_list(Err(tonic::Status::internal("boom")));

    let error = store_of(&service)
        .inbox_list(&name("bob"), &[], &no_filter())
        .expect_err("the service failed the InboxList");

    assert!(
        matches!(error, StoreError::Unavailable { .. }),
        "the call failed as {error:?}, not as Unavailable"
    );
}

#[test]
fn a_list_answered_with_a_message_with_no_created_at_fails_as_unavailable() {
    let service = ScriptedService::start();
    service.answer_list(Ok(v1::ListResponse {
        messages: vec![listed_message_with_no_created_at()],
        left_out: None,
    }));

    let error = store_of(&service)
        .list(None, &no_filter())
        .expect_err("a Message with no created_at cannot be read");

    assert_eq!(cause_of(error), "the created_at field is missing");
}

#[test]
fn an_inbox_list_answered_with_a_message_with_no_created_at_fails_as_unavailable() {
    let service = ScriptedService::start();
    service.answer_inbox_list(Ok(v1::InboxListResponse {
        entries: vec![v1::InboxEntry {
            message: Some(listed_message_with_no_created_at()),
            delivery: Some(v1::Delivery {
                receiver: "bob".to_owned(),
                state: v1::DeliveryState::Unread as i32,
                state_changed_at: Some(prost_types::Timestamp {
                    seconds: 1_796_130_000,
                    nanos: 0,
                }),
            }),
        }],
        left_out: None,
    }));

    let error = store_of(&service)
        .inbox_list(&name("bob"), &[], &no_filter())
        .expect_err("a Message with no created_at cannot be read");

    assert_eq!(cause_of(error), "the created_at field is missing");
}
