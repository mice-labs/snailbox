//! An error status the scripted snailbox.v1 service answers create or show with comes back from
//! the RPC Store as the same StoreError the server failed with: each status here is the one a
//! server builds from that StoreError, details included.

mod common;

use common::{key, new_message, prefix, store_of, STORED_ID};
use snailbox::message::MessageId;
use snailbox::store::{IdArgument, Store, StoreError};
use snailbox_proto::store_error::status_from;
use snailbox_tonic_scripted::ScriptedService;

const OTHER_ID: &str = "0b1d9e2f-0a4b-4c6d-8e1f-3a5b7c9d1e2f";

fn id(text: &str) -> MessageId {
    text.parse().expect("the id is a UUID")
}

fn show_failing_with(error: StoreError) -> StoreError {
    let service = ScriptedService::start();
    service.answer_show(Err(status_from(error)));
    store_of(&service)
        .show(&prefix("0b"))
        .expect_err("the service failed the Show")
}

fn create_failing_with(error: StoreError) -> StoreError {
    let service = ScriptedService::start();
    service.answer_create(Err(status_from(error)));
    store_of(&service)
        .create(&key("retry-1"), &new_message())
        .expect_err("the service failed the Create")
}

#[test]
fn show_of_a_prefix_no_message_starts_with_fails_naming_the_show_argument() {
    let error = show_failing_with(StoreError::NoMessage {
        argument: IdArgument::Show,
        prefix: prefix("0b"),
    });

    match error {
        StoreError::NoMessage {
            argument: IdArgument::Show,
            prefix,
        } => assert_eq!(prefix.to_string(), "0b"),
        other => panic!("expected NoMessage for the show argument, got {other:?}"),
    }
}

#[test]
fn create_replying_to_no_message_fails_naming_the_reply_to_argument() {
    let error = create_failing_with(StoreError::NoMessage {
        argument: IdArgument::ReplyTo,
        prefix: prefix("7c1d"),
    });

    match error {
        StoreError::NoMessage {
            argument: IdArgument::ReplyTo,
            prefix,
        } => assert_eq!(prefix.to_string(), "7c1d"),
        other => panic!("expected NoMessage for the reply-to argument, got {other:?}"),
    }
}

#[test]
fn show_of_a_prefix_several_messages_start_with_fails_with_their_ids() {
    let error = show_failing_with(StoreError::SeveralMessages {
        prefix: prefix("0b"),
        ids: vec![id(STORED_ID), id(OTHER_ID)],
    });

    match error {
        StoreError::SeveralMessages { prefix, ids } => {
            assert_eq!(prefix.to_string(), "0b");
            assert_eq!(ids, vec![id(STORED_ID), id(OTHER_ID)]);
        }
        other => panic!("expected SeveralMessages, got {other:?}"),
    }
}

#[test]
fn create_with_a_key_kept_for_other_content_fails_with_that_key() {
    let error = create_failing_with(StoreError::KeyUsedForOtherContent {
        key: key("retry-1"),
    });

    match error {
        StoreError::KeyUsedForOtherContent { key } => assert_eq!(key.to_string(), "retry-1"),
        other => panic!("expected KeyUsedForOtherContent, got {other:?}"),
    }
}
