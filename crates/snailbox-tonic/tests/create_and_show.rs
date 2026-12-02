//! The RPC Store's create and show against the scripted snailbox.v1 service when the service
//! answers: what each call sends, which holds no credentials, and how each answer comes back as
//! snailbox's core types; and the refusal of an address that is no URI. Each call crosses a real
//! connection to 127.0.0.1.

mod common;

use chrono::DateTime;
use common::{key, name, new_message, prefix, store_of, STORED_ID};
use prost_types::Timestamp;
use snailbox::message::{Delivery, DeliveryState, ShownMessage};
use snailbox::store::Store;
use snailbox_proto::v1;
use snailbox_tonic::RpcStore;
use snailbox_tonic_scripted::ScriptedService;

const PARENT_ID: &str = "7c1d9e2f-0a4b-4c6d-8e1f-3a5b7c9d1e2f";

#[test]
fn create_sends_the_new_message_with_its_key_and_returns_the_id_the_service_answered() {
    let service = ScriptedService::start();
    service.answer_create(Ok(v1::CreateResponse {
        id: STORED_ID.to_owned(),
    }));

    let id = store_of(&service)
        .create(&key("retry-1"), &new_message())
        .expect("the service answered with an id");

    assert_eq!(id.to_string(), STORED_ID);
    let received = service.creates_received();
    assert_eq!(received.len(), 1);
    assert_eq!(
        received[0].message,
        v1::CreateRequest {
            idempotency_key: "retry-1".to_owned(),
            message: Some(v1::NewMessage {
                sender: "alice".to_owned(),
                receivers: vec!["bob".to_owned(), "carol".to_owned()],
                subject: "lunch".to_owned(),
                body: Some("at noon".to_owned()),
                reply_to: Some("7c1d".to_owned()),
            }),
        }
    );
}

/// 2026-12-01T12:00:00Z.
const CREATED_AT: i64 = 1_796_126_400;
/// 2026-12-01T13:00:00Z.
const STATE_CHANGED_AT: i64 = 1_796_130_000;

#[test]
fn show_sends_the_prefix_and_returns_the_answer_as_a_shown_message() {
    let service = ScriptedService::start();
    service.answer_show(Ok(v1::ShowResponse {
        message: Some(v1::ShownMessage {
            id: STORED_ID.to_owned(),
            sender: "alice".to_owned(),
            deliveries: vec![v1::Delivery {
                receiver: "bob".to_owned(),
                state: v1::DeliveryState::Archived.into(),
                state_changed_at: Some(Timestamp {
                    seconds: STATE_CHANGED_AT,
                    nanos: 500_000_000,
                }),
            }],
            subject: "lunch".to_owned(),
            body: Some("at noon".to_owned()),
            parent: Some(PARENT_ID.to_owned()),
            created_at: Some(Timestamp {
                seconds: CREATED_AT,
                nanos: 0,
            }),
        }),
    }));

    let shown = store_of(&service)
        .show(&prefix("0b6f"))
        .expect("the service answered with a Message");

    assert_eq!(
        shown,
        ShownMessage {
            id: STORED_ID.parse().expect("the id is a UUID"),
            sender: name("alice"),
            per_receiver: vec![Delivery {
                receiver: name("bob"),
                state: DeliveryState::Archived,
                state_changed_at: DateTime::from_timestamp(STATE_CHANGED_AT, 500_000_000)
                    .expect("the time is in range"),
            }],
            subject: "lunch".parse().expect("the subject is not blank"),
            body: Some("at noon".to_owned()),
            parent: Some(PARENT_ID.parse().expect("the id is a UUID")),
            created_at: DateTime::from_timestamp(CREATED_AT, 0).expect("the time is in range"),
        }
    );
    let received = service.shows_received();
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].message.prefix, "0b6f");
}

#[test]
fn neither_call_sends_credentials() {
    let service = ScriptedService::start();
    service.answer_create(Ok(v1::CreateResponse {
        id: STORED_ID.to_owned(),
    }));
    service.answer_show(Err(tonic::Status::not_found("no Message")));
    let mut store = store_of(&service);

    store
        .create(&key("retry-1"), &new_message())
        .expect("the service answered with an id");
    store
        .show(&prefix("0b6f"))
        .expect_err("the service failed the Show");

    let metadata = [
        service.creates_received()[0].metadata.clone(),
        service.shows_received()[0].metadata.clone(),
    ];
    for sent in metadata {
        let headers = sent.into_headers();
        let beyond_grpc: Vec<&str> = headers
            .keys()
            .map(|header| header.as_str())
            .filter(|header| !is_grpc_transport_header(header))
            .collect();
        assert!(
            beyond_grpc.is_empty(),
            "a call sent {beyond_grpc:?} beside gRPC's own headers"
        );
    }
}

/// A header the gRPC protocol over HTTP/2 itself sends with a call: no credential is among them,
/// so a call sending only these sends none, whatever name a credential would travel under.
fn is_grpc_transport_header(header: &str) -> bool {
    matches!(header, "te" | "content-type" | "user-agent") || header.starts_with("grpc-")
}

#[test]
fn an_address_that_is_no_uri_is_refused() {
    let error = RpcStore::new("not an address")
        .err()
        .expect("the address is refused");

    assert_eq!(error.to_string(), "not an address is not a server address");
}
