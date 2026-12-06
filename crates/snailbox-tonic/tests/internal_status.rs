//! When the scripted snailbox.v1 service fails a `create` or an `inbox_list` with an internal
//! status that carries no readable `StoreFailure` details, `store_error_from` reads that status as
//! `StoreError::Unavailable`; a `create` too, since the service answered with a status, not with
//! an answer that could not be decoded (that case is in `unreadable_answer.rs`). Each call
//! crosses a real connection to 127.0.0.1.

mod common;

use common::{key, name, new_message, no_filter, store_of};
use snailbox::store::{Store, StoreError};
use snailbox_tonic_scripted::ScriptedService;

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
