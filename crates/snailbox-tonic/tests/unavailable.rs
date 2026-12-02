//! When the RPC Store gets no answer it can read from the scripted snailbox.v1 service, the call
//! fails as `StoreError::Unavailable`: the service answers with a value that is no core value,
//! or fails the call with an Unavailable or internal status, or no service listens at the
//! address. Each call crosses a real connection to 127.0.0.1, or
//! is refused there.

mod common;

use std::net::{TcpListener, TcpStream};

use common::{key, name, new_message, prefix, store_of, STORED_ID};
use snailbox::listing::Limit;
use snailbox::message::DeliveryState;
use snailbox::store::{ListFilter, Store, StoreError};
use snailbox_proto::store_error::status_from;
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

fn no_filter() -> ListFilter {
    ListFilter {
        from: None,
        after: None,
        before: None,
        upthread: None,
        downthread: None,
        thread: None,
        limit: Limit::default(),
    }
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
fn a_list_the_service_failed_as_unavailable_fails_as_unavailable() {
    let service = ScriptedService::start();
    service.answer_list(Err(status_from(StoreError::Unavailable {
        cause: "disk gone".into(),
    })));

    let error = store_of(&service)
        .list(None, &no_filter())
        .expect_err("the service failed the List");

    assert!(
        matches!(error, StoreError::Unavailable { .. }),
        "the call failed as {error:?}, not as Unavailable"
    );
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
fn an_inbox_mark_the_service_failed_as_unavailable_status_fails_as_unavailable() {
    let service = ScriptedService::start();
    service.answer_inbox_mark(Err(tonic::Status::unavailable("busy")));

    let error = store_of(&service)
        .inbox_mark(&name("bob"), DeliveryState::Read, &[prefix("0b")])
        .expect_err("the service failed the InboxMark");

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

#[test]
fn a_call_to_an_address_no_service_listens_at_fails_as_unavailable() {
    let (address, _held) = an_address_no_service_listens_at();
    let mut store = RpcStore::new(&address).expect("the address is valid");

    let error = store
        .create(&key("retry-1"), &new_message())
        .expect_err("no service answers");

    assert!(
        matches!(error, StoreError::Unavailable { .. }),
        "the call failed as {error:?}, not as Unavailable"
    );
}

/// An address on 127.0.0.1 whose port stays bound, by the client end of a connection, for as
/// long as the returned sockets live, with nothing listening on it: a connection to it is
/// refused, and no service started meanwhile can bind it. A port merely freed by a stopped
/// service could be bound again by a ScriptedService another test starts.
fn an_address_no_service_listens_at() -> (String, (TcpListener, TcpStream)) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port of 127.0.0.1 is free");
    let client = TcpStream::connect(
        listener
            .local_addr()
            .expect("a bound listener has an address"),
    )
    .expect("the listener accepts the connection");
    let held = client
        .local_addr()
        .expect("a connected socket has an address");
    (format!("http://{held}"), (listener, client))
}
