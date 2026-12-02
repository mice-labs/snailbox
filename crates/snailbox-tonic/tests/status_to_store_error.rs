//! An error status the scripted snailbox.v1 service answers any call with comes back from
//! the RPC Store as the same StoreError the server failed with: each status here is the one a
//! server builds from that StoreError, details included.

mod common;

use common::{key, name, new_message, prefix, store_of, STORED_ID};
use snailbox::listing::Limit;
use snailbox::message::{DeliveryState, MessageId};
use snailbox::store::{IdArgument, ListFilter, Store, StoreError};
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

fn filter_with(set: impl FnOnce(&mut ListFilter)) -> ListFilter {
    let mut filter = ListFilter {
        from: None,
        after: None,
        before: None,
        upthread: None,
        downthread: None,
        thread: None,
        limit: Limit::default(),
    };
    set(&mut filter);
    filter
}

fn no_message_status(prefix_text: &str) -> tonic::Status {
    status_from(StoreError::NoMessage {
        argument: IdArgument::Show,
        prefix: prefix(prefix_text),
    })
}

fn assert_no_message_for(
    error: StoreError,
    expected: impl FnOnce(&IdArgument) -> bool,
    prefix_text: &str,
) {
    match error {
        StoreError::NoMessage { argument, prefix } => {
            assert!(expected(&argument), "named the argument {argument:?}");
            assert_eq!(prefix.to_string(), prefix_text);
        }
        other => panic!("expected NoMessage, got {other:?}"),
    }
}

#[test]
fn list_with_a_filter_prefix_no_message_starts_with_names_the_filter_field_that_gave_it() {
    type Case = (fn(&mut ListFilter), fn(&IdArgument) -> bool);
    let cases: [Case; 5] = [
        (
            |f| f.after = Some(prefix("0b")),
            |a| matches!(a, IdArgument::After),
        ),
        (
            |f| f.before = Some(prefix("0b")),
            |a| matches!(a, IdArgument::Before),
        ),
        (
            |f| f.upthread = Some(prefix("0b")),
            |a| matches!(a, IdArgument::Upthread),
        ),
        (
            |f| f.downthread = Some(prefix("0b")),
            |a| matches!(a, IdArgument::Downthread),
        ),
        (
            |f| f.thread = Some(prefix("0b")),
            |a| matches!(a, IdArgument::Thread),
        ),
    ];
    for (set, expected) in cases {
        let service = ScriptedService::start();
        service.answer_list(Err(no_message_status("0b")));

        let error = store_of(&service)
            .list(None, &filter_with(set))
            .expect_err("the service failed the List");

        assert_no_message_for(error, expected, "0b");
    }
}

#[test]
fn inbox_list_with_a_filter_prefix_no_message_starts_with_names_the_filter_field_that_gave_it() {
    let service = ScriptedService::start();
    service.answer_inbox_list(Err(no_message_status("7c")));

    let error = store_of(&service)
        .inbox_list(
            &name("bob"),
            &[],
            &filter_with(|f| f.downthread = Some(prefix("7c"))),
        )
        .expect_err("the service failed the InboxList");

    assert_no_message_for(error, |a| matches!(a, IdArgument::Downthread), "7c");
}

#[test]
fn inbox_mark_of_a_prefix_no_message_starts_with_fails_naming_the_mark_argument() {
    let service = ScriptedService::start();
    service.answer_inbox_mark(Err(no_message_status("0b")));

    let error = store_of(&service)
        .inbox_mark(&name("bob"), DeliveryState::Read, &[prefix("0b")])
        .expect_err("the service failed the InboxMark");

    assert_no_message_for(error, |a| matches!(a, IdArgument::Mark), "0b");
}

#[test]
fn inbox_mark_of_a_message_with_no_delivery_for_the_receiver_fails_with_both() {
    let service = ScriptedService::start();
    service.answer_inbox_mark(Err(status_from(StoreError::NoDelivery {
        id: id(STORED_ID),
        receiver: name("bob"),
    })));

    let error = store_of(&service)
        .inbox_mark(&name("bob"), DeliveryState::Read, &[prefix("0b")])
        .expect_err("the service failed the InboxMark");

    match error {
        StoreError::NoDelivery {
            id: failed,
            receiver,
        } => {
            assert_eq!(failed, id(STORED_ID));
            assert_eq!(receiver, name("bob"));
        }
        other => panic!("expected NoDelivery, got {other:?}"),
    }
}

#[test]
fn list_with_a_prefix_no_filter_field_holds_names_the_thread_filter() {
    let service = ScriptedService::start();
    service.answer_list(Err(no_message_status("9f")));

    let error = store_of(&service)
        .list(None, &filter_with(|f| f.after = Some(prefix("0b"))))
        .expect_err("the service failed the List");

    assert_no_message_for(error, |a| matches!(a, IdArgument::Thread), "9f");
}

fn assert_several_messages(error: StoreError) {
    match error {
        StoreError::SeveralMessages { prefix, ids } => {
            assert_eq!(prefix.to_string(), "0b");
            assert_eq!(ids, vec![id(STORED_ID), id(OTHER_ID)]);
        }
        other => panic!("expected SeveralMessages, got {other:?}"),
    }
}

fn several_messages_status() -> tonic::Status {
    status_from(StoreError::SeveralMessages {
        prefix: prefix("0b"),
        ids: vec![id(STORED_ID), id(OTHER_ID)],
    })
}

#[test]
fn list_of_a_filter_prefix_several_messages_start_with_fails_with_their_ids() {
    let service = ScriptedService::start();
    service.answer_list(Err(several_messages_status()));

    let error = store_of(&service)
        .list(None, &filter_with(|f| f.after = Some(prefix("0b"))))
        .expect_err("the service failed the List");

    assert_several_messages(error);
}

#[test]
fn inbox_list_of_a_filter_prefix_several_messages_start_with_fails_with_their_ids() {
    let service = ScriptedService::start();
    service.answer_inbox_list(Err(several_messages_status()));

    let error = store_of(&service)
        .inbox_list(
            &name("bob"),
            &[],
            &filter_with(|f| f.after = Some(prefix("0b"))),
        )
        .expect_err("the service failed the InboxList");

    assert_several_messages(error);
}

#[test]
fn inbox_mark_of_a_prefix_several_messages_start_with_fails_with_their_ids() {
    let service = ScriptedService::start();
    service.answer_inbox_mark(Err(several_messages_status()));

    let error = store_of(&service)
        .inbox_mark(&name("bob"), DeliveryState::Read, &[prefix("0b")])
        .expect_err("the service failed the InboxMark");

    assert_several_messages(error);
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
