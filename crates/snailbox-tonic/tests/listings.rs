//! The RPC Store's list and inbox_list against the scripted snailbox.v1 service when the service
//! answers: what each call sends (filter, Cursors' ids, Limit, Receiver, states) and how each
//! answer, a listing with what was left out included, comes back as snailbox's core types. Each
//! call crosses a real connection to 127.0.0.1.

mod common;

use chrono::DateTime;
use common::{name, store_of, STORED_ID};
use prost_types::Timestamp;
use snailbox::listing::{Cursor, LeftOut, Limit, Listing};
use snailbox::message::{Delivery, DeliveryState, InboxEntry, ListedMessage};
use snailbox::store::{ListFilter, Store};
use snailbox_proto::v1;
use snailbox_tonic_scripted::ScriptedService;

const PARENT_ID: &str = "7c1d9e2f-0a4b-4c6d-8e1f-3a5b7c9d1e2f";
const KEPT_ID: &str = "5e2a8c10-6b3d-4f7e-9a1b-0c4d8e2f6a3b";
/// 2026-12-01T12:00:00Z.
const CREATED_AT: i64 = 1_796_126_400;
/// 2026-12-01T13:00:00Z.
const STATE_CHANGED_AT: i64 = 1_796_130_000;

fn every_filter_field() -> ListFilter {
    ListFilter {
        from: Some(name("alice")),
        after: Some("1a".parse().expect("the prefix is valid")),
        before: Some("2b".parse().expect("the prefix is valid")),
        upthread: Some("3c".parse().expect("the prefix is valid")),
        downthread: Some("4d".parse().expect("the prefix is valid")),
        thread: Some("5e".parse().expect("the prefix is valid")),
        limit: Limit::try_from(7).expect("7 is a Limit"),
    }
}

fn every_filter_field_on_the_wire() -> v1::ListFilter {
    v1::ListFilter {
        from: Some("alice".to_owned()),
        after: Some("1a".to_owned()),
        before: Some("2b".to_owned()),
        upthread: Some("3c".to_owned()),
        downthread: Some("4d".to_owned()),
        thread: Some("5e".to_owned()),
        limit: 7,
    }
}

fn wire_message() -> v1::ListedMessage {
    v1::ListedMessage {
        id: STORED_ID.to_owned(),
        sender: "alice".to_owned(),
        receivers: vec!["bob".to_owned(), "carol".to_owned()],
        subject: "lunch".to_owned(),
        body: Some("at noon".to_owned()),
        parent: Some(PARENT_ID.to_owned()),
        created_at: Some(Timestamp {
            seconds: CREATED_AT,
            nanos: 0,
        }),
    }
}

fn core_message() -> ListedMessage {
    ListedMessage {
        id: STORED_ID.parse().expect("the id is a UUID"),
        sender: name("alice"),
        per_receiver: vec![name("bob"), name("carol")],
        subject: "lunch".parse().expect("the subject is not blank"),
        body: Some("at noon".to_owned()),
        parent: Some(PARENT_ID.parse().expect("the id is a UUID")),
        created_at: DateTime::from_timestamp(CREATED_AT, 0).expect("the time is in range"),
    }
}

#[test]
fn list_sends_the_receiver_and_every_filter_field_and_returns_the_messages_with_what_was_left_out()
{
    let service = ScriptedService::start();
    service.answer_list(Ok(v1::ListResponse {
        messages: vec![wire_message()],
        left_out: Some(v1::LeftOut {
            count: 3,
            cursor: Some(v1::left_out::Cursor::After(KEPT_ID.to_owned())),
        }),
    }));

    let listing = store_of(&service)
        .list(Some(&name("bob")), &every_filter_field())
        .expect("the service answered with a listing");

    assert_eq!(
        listing,
        Listing {
            entries: vec![core_message()],
            left_out: Some(LeftOut {
                count: 3,
                cursor: Cursor::After(KEPT_ID.parse().expect("the id is a UUID")),
            }),
        }
    );
    let received = service.lists_received();
    assert_eq!(received.len(), 1);
    assert_eq!(
        received[0].message,
        v1::ListRequest {
            to: Some("bob".to_owned()),
            filter: Some(every_filter_field_on_the_wire()),
        }
    );
}

#[test]
fn list_of_every_receiver_sends_no_to_and_a_listing_that_cut_nothing_has_nothing_left_out() {
    let service = ScriptedService::start();
    service.answer_list(Ok(v1::ListResponse {
        messages: vec![],
        left_out: None,
    }));

    let listing = store_of(&service)
        .list(None, &every_filter_field())
        .expect("the service answered with a listing");

    assert_eq!(
        listing,
        Listing {
            entries: vec![],
            left_out: None,
        }
    );
    assert_eq!(service.lists_received()[0].message.to, None);
}

#[test]
fn inbox_list_sends_the_receiver_states_and_filter_and_returns_each_entry_with_its_delivery() {
    let service = ScriptedService::start();
    service.answer_inbox_list(Ok(v1::InboxListResponse {
        entries: vec![v1::InboxEntry {
            message: Some(wire_message()),
            delivery: Some(v1::Delivery {
                receiver: "bob".to_owned(),
                state: v1::DeliveryState::Read.into(),
                state_changed_at: Some(Timestamp {
                    seconds: STATE_CHANGED_AT,
                    nanos: 0,
                }),
            }),
        }],
        left_out: Some(v1::LeftOut {
            count: 2,
            cursor: Some(v1::left_out::Cursor::Before(KEPT_ID.to_owned())),
        }),
    }));

    let listing = store_of(&service)
        .inbox_list(
            &name("bob"),
            &[DeliveryState::Unread, DeliveryState::Read],
            &every_filter_field(),
        )
        .expect("the service answered with a listing");

    assert_eq!(
        listing,
        Listing {
            entries: vec![InboxEntry {
                message: core_message(),
                delivery: Delivery {
                    receiver: name("bob"),
                    state: DeliveryState::Read,
                    state_changed_at: DateTime::from_timestamp(STATE_CHANGED_AT, 0)
                        .expect("the time is in range"),
                },
            }],
            left_out: Some(LeftOut {
                count: 2,
                cursor: Cursor::Before(KEPT_ID.parse().expect("the id is a UUID")),
            }),
        }
    );
    let received = service.inbox_lists_received();
    assert_eq!(received.len(), 1);
    assert_eq!(
        received[0].message,
        v1::InboxListRequest {
            receiver: "bob".to_owned(),
            states: vec![
                v1::DeliveryState::Unread.into(),
                v1::DeliveryState::Read.into()
            ],
            filter: Some(every_filter_field_on_the_wire()),
        }
    );
}
