//! When no answer arrives, because the connection is refused or dropped or the attempt's
//! deadline passes, or the answer is an Unavailable status, the RPC Store sends the call again,
//! doubling the base of each wait up to `max_delay` and adding a random part of up to that base,
//! until another answer arrives or the retry limit passes, which also cuts short a wait or an
//! attempt still running. A create resends its Idempotency key and, at the retry limit, fails as
//! an unknown outcome; any other call fails as a Store that could not be reached. Any other
//! answer, an error status included, ends the call. The tests set the retry figures in code,
//! mostly to `SHORT_RETRY`, against the scripted snailbox.v1 service on 127.0.0.1, so each call
//! crosses a real connection or is refused there. Waits are checked against the clock, within a
//! slack that a heavily loaded machine could exceed. The jitter test seeds the random parts with
//! a seed checked against backon 1.7 and fastrand 2.5.0 (`Cargo.lock`), so chance does not
//! decide which waits are long; re-check the seed after a change to either version.

mod common;

use std::error::Error;
use std::time::{Duration, Instant};

use common::{
    an_address_no_service_listens_at, key, name, new_message, no_filter, prefix, store_at,
    store_of, SHORT_RETRY, STORED_ID,
};
use snailbox::message::DeliveryState;
use snailbox::store::{Store, StoreError};
use snailbox_proto::store_error::status_from;
use snailbox_proto::v1;
use snailbox_tonic::{Retry, RpcStore};
use snailbox_tonic_scripted::{Cue, ScriptedService};

/// Well past `SHORT_RETRY`'s retry limit, and well short of what a call that waited out the
/// default 30-second retry limit would take: a call ending sooner stopped at the retry limit the
/// test set.
const PROMPTLY: Duration = Duration::from_secs(5);

/// The seed of the jitter test's random parts, checked once to give at least one wait of 130ms or
/// more among the eight it draws. The draws come from fastrand 2.5.0 through backon 1.7, so
/// after a change to either version (a `cargo update` can move fastrand alone) re-check that
/// this seed still does, and pick another if not.
const JITTER_SEED: u64 = 7;

/// More attempts than `SHORT_RETRY` can start before its retry limit passes, since each attempt
/// after the first waits at least its first delay.
const ATTEMPTS_IN_SHORT_RETRY: u32 =
    (SHORT_RETRY.retry_limit.as_millis() / SHORT_RETRY.first_delay.as_millis()) as u32 + 1;

fn answering_create_with_an_id() -> ScriptedService {
    let service = ScriptedService::start();
    service.answer_create(Ok(v1::CreateResponse {
        id: STORED_ID.to_owned(),
    }));
    service
}

#[test]
fn a_create_whose_connection_drops_is_sent_again_with_the_same_key_until_answered() {
    let service = answering_create_with_an_id();
    service.cue_create(Cue::DropConnection);
    service.cue_create(Cue::DropConnection);

    let id = store_of(&service)
        .create(&key("retry-1"), &new_message())
        .expect("the third attempt is answered");

    assert_eq!(id.to_string(), STORED_ID);
    assert_eq!(keys_of_creates(&service), ["retry-1", "retry-1", "retry-1"]);
}

#[test]
fn a_show_whose_connection_drops_is_sent_again_until_answered() {
    let service = ScriptedService::start();
    service.answer_show(Ok(v1::ShowResponse {
        message: Some(v1::ShownMessage {
            id: STORED_ID.to_owned(),
            sender: "alice".to_owned(),
            deliveries: vec![],
            subject: "lunch".to_owned(),
            body: None,
            parent: None,
            created_at: Some(prost_types::Timestamp {
                seconds: 1_796_126_400,
                nanos: 0,
            }),
        }),
    }));
    service.cue_show(Cue::DropConnection);

    let shown = store_of(&service)
        .show(&prefix("0b6f"))
        .expect("the second attempt is answered");

    assert_eq!(shown.id.to_string(), STORED_ID);
    assert_eq!(service.shows_received().len(), 2);
}

/// The Idempotency key of each attempt `service` received for a create, in the order received.
fn keys_of_creates(service: &ScriptedService) -> Vec<String> {
    service
        .creates_received()
        .into_iter()
        .map(|received| received.message.idempotency_key)
        .collect()
}

/// The time between each attempt `service` received for a create and the one before it.
fn gaps_between_creates(service: &ScriptedService) -> Vec<Duration> {
    let arrivals: Vec<Instant> = service
        .creates_received()
        .into_iter()
        .map(|received| received.received_at)
        .collect();
    arrivals
        .iter()
        .zip(&arrivals[1..])
        .map(|(earlier, later)| *later - *earlier)
        .collect()
}

#[test]
fn the_wait_before_each_attempt_doubles_before_its_random_part() {
    // A wait is its doubled base plus a random part of up to that base again. Each gap is also a
    // new TCP connection and HTTP/2 handshake on 127.0.0.1, so its upper bound adds half a base,
    // at least 100ms, for that and a busy machine's scheduling.
    let retry = Retry {
        first_delay: Duration::from_millis(200),
        max_delay: Duration::from_secs(10),
        retry_limit: Duration::from_secs(10),
        ..SHORT_RETRY
    };
    let service = answering_create_with_an_id();
    for _ in 0..3 {
        service.cue_create(Cue::DropConnection);
    }

    RpcStore::with_retry(service.address(), retry)
        .expect("the address is valid")
        .create(&key("retry-1"), &new_message())
        .expect("the fourth attempt is answered");

    let gaps = gaps_between_creates(&service);
    assert_eq!(gaps.len(), 3);
    for (gap, waited) in gaps.into_iter().enumerate() {
        let base = retry.first_delay * 2u32.pow(gap as u32);
        assert!(
            waited >= base && waited < base * 2 + base / 2,
            "attempt {} came {waited:?} after the one before, not between {base:?} and twice that",
            gap + 2
        );
    }
}

#[test]
fn the_waits_are_jittered_and_their_base_stops_growing_at_max_delay() {
    // `max_delay` equals `first_delay`, so the base stays at 100ms: were it to keep doubling, the
    // later gaps would pass 250ms. Without the random part each gap would be the 100ms wait plus
    // a handshake of a few milliseconds on 127.0.0.1. With it, each wait falls between 100ms and
    // 200ms. The seed fixes those eight waits, so whether one reaches 130ms does not change from
    // run to run; the gaps also hold a handshake and scheduling delay, which vary with load and
    // only lengthen them.
    let retry = Retry {
        first_delay: Duration::from_millis(100),
        max_delay: Duration::from_millis(100),
        retry_limit: Duration::from_secs(10),
        jitter_seed: Some(JITTER_SEED),
        ..SHORT_RETRY
    };
    let service = answering_create_with_an_id();
    for _ in 0..8 {
        service.cue_create(Cue::DropConnection);
    }

    RpcStore::with_retry(service.address(), retry)
        .expect("the address is valid")
        .create(&key("retry-1"), &new_message())
        .expect("the ninth attempt is answered");

    let gaps = gaps_between_creates(&service);
    assert_eq!(gaps.len(), 8);
    assert!(
        gaps.iter().any(|gap| *gap >= Duration::from_millis(130)),
        "every wait was close to the 100ms base: {gaps:?}"
    );
    assert!(
        gaps.iter().all(|gap| *gap < Duration::from_millis(250)),
        "a wait was longer than twice the base allows: {gaps:?}"
    );
}

#[test]
fn a_create_the_service_answers_unavailable_is_sent_again_with_the_same_key_until_answered() {
    let service = answering_create_with_an_id();
    service.cue_create(Cue::Unavailable);
    service.cue_create(Cue::Unavailable);

    let id = store_of(&service)
        .create(&key("retry-1"), &new_message())
        .expect("the third attempt is answered");

    assert_eq!(id.to_string(), STORED_ID);
    assert_eq!(keys_of_creates(&service), ["retry-1", "retry-1", "retry-1"]);
}

#[test]
fn a_create_the_service_answers_unavailable_until_the_retry_limit_fails_as_an_unknown_outcome() {
    let service = ScriptedService::start();
    service.answer_create(Err(tonic::Status::unavailable("busy")));
    let started = Instant::now();

    let error = store_of(&service)
        .create(&key("retry-1"), &new_message())
        .expect_err("every attempt is answered Unavailable");

    let took = started.elapsed();
    let StoreError::OutcomeUnknown { cause } = error else {
        panic!("the call failed as {error:?}, not as an unknown outcome");
    };
    let cause = cause_once_the_retry_limit_passed(cause.as_ref());
    assert!(
        cause.to_string().contains("busy"),
        "the cause printed as {cause}, not the service's Unavailable answer"
    );
    assert!(
        took >= SHORT_RETRY.retry_limit && took < PROMPTLY,
        "the create gave up after {took:?}"
    );
    assert!(
        service.creates_received().len() > 1,
        "an Unavailable answer was not sent again"
    );
}

#[test]
fn a_show_whose_server_stays_unable_to_reach_its_store_fails_as_a_store_that_cannot_be_reached() {
    let service = ScriptedService::start();
    service.answer_show(Err(status_from(StoreError::Unavailable {
        cause: "disk gone".into(),
    })));

    let error = store_of(&service)
        .show(&prefix("0b6f"))
        .expect_err("every attempt is answered Unavailable");

    assert_could_not_reach_the_store_after_the_unavailable_answer(
        error,
        "cannot reach, read or write the Store",
    );
    assert!(
        service.shows_received().len() > 1,
        "an Unavailable answer was not sent again"
    );
}

#[test]
fn a_list_answered_unavailable_to_the_limit_fails_as_a_store_that_cannot_be_reached() {
    let service = ScriptedService::start();
    service.answer_list(Err(tonic::Status::unavailable("busy")));

    let error = store_of(&service)
        .list(None, &no_filter())
        .expect_err("every attempt is answered Unavailable");

    assert_could_not_reach_the_store_after_the_unavailable_answer(error, "busy");
    assert!(
        service.lists_received().len() > 1,
        "an Unavailable answer was not sent again"
    );
}

#[test]
fn an_inbox_list_answered_unavailable_to_the_limit_fails_as_a_store_that_cannot_be_reached() {
    let service = ScriptedService::start();
    service.answer_inbox_list(Err(tonic::Status::unavailable("busy")));

    let error = store_of(&service)
        .inbox_list(&name("bob"), &[], &no_filter())
        .expect_err("every attempt is answered Unavailable");

    assert_could_not_reach_the_store_after_the_unavailable_answer(error, "busy");
    assert!(
        service.inbox_lists_received().len() > 1,
        "an Unavailable answer was not sent again"
    );
}

#[test]
fn an_inbox_mark_answered_unavailable_to_the_limit_fails_as_a_store_that_cannot_be_reached() {
    let service = ScriptedService::start();
    service.answer_inbox_mark(Err(tonic::Status::unavailable("busy")));

    let error = store_of(&service)
        .inbox_mark(&name("bob"), DeliveryState::Read, &[prefix("0b")])
        .expect_err("every attempt is answered Unavailable");

    assert_could_not_reach_the_store_after_the_unavailable_answer(error, "busy");
    assert!(
        service.inbox_marks_received().len() > 1,
        "an Unavailable answer was not sent again"
    );
}

/// `error` is a Store that could not be reached once the retry limit passed, whose cause chain
/// ends in the service's own Unavailable answer, carrying `message`. On tonic 0.14 a status
/// prints its code as "The service is currently unavailable" and its message, which is what this
/// matches; another tonic version may print them differently.
fn assert_could_not_reach_the_store_after_the_unavailable_answer(error: StoreError, message: &str) {
    let cause = cause_of_a_store_that_could_not_be_reached(error);
    let source = cause_once_the_retry_limit_passed(cause.source().expect("the cause names why"));
    let printed = source.to_string();
    assert!(
        printed.contains("currently unavailable") && printed.contains(message),
        "the cause printed as {printed}, not the service's Unavailable answer {message:?}"
    );
}

/// The cause `error` carries, once it is checked to be a Store that could not be reached.
fn cause_of_a_store_that_could_not_be_reached(error: StoreError) -> Box<dyn Error + Send + Sync> {
    let StoreError::Unavailable { cause } = error else {
        panic!("the call failed as {error:?}, not as Unavailable");
    };
    assert_eq!(cause.to_string(), "could not reach the Store");
    cause
}

/// What the retry limit's give-up carries as its source, once `gave_up` is checked to be
/// `SHORT_RETRY`'s retry limit passing: the failure of the last attempt that ended, or the retry
/// limit's own timeout when no attempt had ended before it cut one short.
fn cause_once_the_retry_limit_passed<'a>(
    gave_up: &'a (dyn Error + 'static),
) -> &'a (dyn Error + 'static) {
    assert_eq!(
        gave_up.to_string(),
        "the Store stayed unavailable for 300ms"
    );
    gave_up
        .source()
        .expect("the give-up carries a cause: an attempt's failure or the retry limit's timeout")
}

#[test]
fn a_create_the_service_answers_with_another_error_status_is_not_sent_again() {
    let service = ScriptedService::start();
    service.answer_create(Err(tonic::Status::invalid_argument("bad")));

    let error = store_of(&service)
        .create(&key("retry-1"), &new_message())
        .expect_err("the service failed the Create");

    assert!(
        matches!(error, StoreError::Unavailable { .. }),
        "the call failed as {error:?}, not as Unavailable"
    );
    assert_eq!(service.creates_received().len(), 1);
}

#[test]
fn a_show_the_service_answers_not_found_is_not_sent_again() {
    let service = ScriptedService::start();
    service.answer_show(Err(tonic::Status::not_found("gone")));

    store_of(&service)
        .show(&prefix("0b6f"))
        .expect_err("the service failed the Show");

    assert_eq!(service.shows_received().len(), 1);
}

#[test]
fn a_create_no_service_answers_by_the_retry_limit_fails_as_an_unknown_outcome() {
    let (address, _held) = an_address_no_service_listens_at();
    let started = Instant::now();

    let error = store_at(&address)
        .create(&key("retry-1"), &new_message())
        .expect_err("no service answers");

    let took = started.elapsed();
    let StoreError::OutcomeUnknown { cause } = error else {
        panic!("the call failed as {error:?}, not as an unknown outcome");
    };
    assert_the_cause_is_a_transport_failure(cause_once_the_retry_limit_passed(cause.as_ref()));
    assert!(
        took >= SHORT_RETRY.retry_limit && took < PROMPTLY,
        "the create gave up after {took:?}"
    );
}

#[test]
fn a_wait_still_running_at_the_retry_limit_is_cut_short() {
    let (address, _held) = an_address_no_service_listens_at();
    let retry = Retry {
        first_delay: PROMPTLY * 4,
        max_delay: PROMPTLY * 4,
        ..SHORT_RETRY
    };
    let started = Instant::now();

    RpcStore::with_retry(&address, retry)
        .expect("the address is valid")
        .create(&key("retry-1"), &new_message())
        .expect_err("no service answers");

    let took = started.elapsed();
    assert!(
        took >= SHORT_RETRY.retry_limit && took < PROMPTLY,
        "the create gave up after {took:?}"
    );
}

/// How long the scripted answer waits in the in-flight test below: past `SHORT_RETRY`'s retry
/// limit.
const ANSWER_DELAY: Duration = Duration::from_secs(2);

/// The bound the in-flight test's call must end within: half of `ANSWER_DELAY`, so a call that
/// waited for the answer fails it.
const ENDED_WITHIN: Duration = Duration::from_secs(ANSWER_DELAY.as_secs() / 2);

/// The attempt's deadline is far past the retry limit, so the retry limit ends this attempt before
/// its answer or its deadline, whichever would come first.
#[test]
fn an_attempt_still_in_flight_at_the_retry_limit_is_cut_short_before_its_deadline() {
    let service = answering_create_with_an_id();
    service.cue_create(Cue::Delay(ANSWER_DELAY));
    let retry = Retry {
        attempt_deadline: PROMPTLY,
        ..SHORT_RETRY
    };
    let started = Instant::now();

    let error = RpcStore::with_retry(service.address(), retry)
        .expect("the address is valid")
        .create(&key("retry-1"), &new_message())
        .expect_err("the answer comes after the retry limit");

    let took = started.elapsed();
    let StoreError::OutcomeUnknown { cause } = error else {
        panic!("the call failed as {error:?}, not as an unknown outcome");
    };
    assert_eq!(
        cause_once_the_retry_limit_passed(cause.as_ref()).to_string(),
        "deadline has elapsed",
        "the cause did not print as a timeout, though no attempt ended before the retry limit"
    );
    assert_eq!(
        service.creates_received().len(),
        1,
        "the attempt cut short was not the only one sent"
    );
    assert!(
        took >= SHORT_RETRY.retry_limit && took < ENDED_WITHIN,
        "the create ended after {took:?}, not at the retry limit"
    );
}

/// The retry limit ends an attempt still in flight without recording how that attempt ended, so
/// the failure the call reports is the one before it.
#[test]
fn an_attempt_cut_short_at_the_retry_limit_leaves_the_failure_of_the_attempt_before_it() {
    let service = answering_create_with_an_id();
    service.cue_create(Cue::Unavailable);
    service.cue_create(Cue::Delay(ANSWER_DELAY));
    let retry = Retry {
        attempt_deadline: PROMPTLY,
        ..SHORT_RETRY
    };

    let error = RpcStore::with_retry(service.address(), retry)
        .expect("the address is valid")
        .create(&key("retry-1"), &new_message())
        .expect_err("the second attempt's answer comes after the retry limit");

    let StoreError::OutcomeUnknown { cause } = error else {
        panic!("the call failed as {error:?}, not as an unknown outcome");
    };
    let cause = cause_once_the_retry_limit_passed(cause.as_ref());
    let printed = cause.to_string();
    assert!(
        printed.contains("currently unavailable") && printed.contains("the test cued Unavailable"),
        "the cause printed as {printed}, not the first attempt's Unavailable answer"
    );
    assert_eq!(
        service.creates_received().len(),
        2,
        "the second attempt, the one cut short, was not sent"
    );
}

/// A refused attempt ends at once, so a cause that is a transport failure, not an attempt's
/// deadline, shows attempts kept being made until the retry limit passed. On tonic 0.14 the
/// client's own status prints as `code: '...', message: ...` and carries the underlying error as
/// its source, which prints as tonic's "transport error"; a timeout prints as tokio's "deadline
/// has elapsed" and has no source. Another tonic version may print these differently.
fn assert_the_cause_is_a_transport_failure(cause: &(dyn Error + 'static)) {
    let printed = cause.to_string();
    let source = cause.source().map(ToString::to_string);
    assert!(
        printed.starts_with("code: '") && source.as_deref() == Some("transport error"),
        "the cause printed as {printed} with underlying error {source:?}, not a transport failure"
    );
}

#[test]
fn a_create_whose_answer_misses_the_attempts_deadline_is_sent_again_with_the_same_key() {
    let service = answering_create_with_an_id();
    service.cue_create(Cue::Delay(PROMPTLY * 2));
    let started = Instant::now();

    let id = store_of(&service)
        .create(&key("retry-1"), &new_message())
        .expect("the second attempt is answered");

    let took = started.elapsed();
    assert_eq!(id.to_string(), STORED_ID);
    assert!(took < PROMPTLY, "the create ended after {took:?}");
    assert_eq!(keys_of_creates(&service), ["retry-1", "retry-1"]);
}

#[test]
fn a_create_every_attempt_of_which_is_answered_late_fails_as_an_unknown_outcome() {
    let service = answering_create_with_an_id();
    for _ in 0..ATTEMPTS_IN_SHORT_RETRY {
        service.cue_create(Cue::Delay(PROMPTLY * 2));
    }
    let started = Instant::now();

    let error = store_of(&service)
        .create(&key("retry-1"), &new_message())
        .expect_err("every answer comes after its attempt's deadline");

    let took = started.elapsed();
    assert!(
        matches!(error, StoreError::OutcomeUnknown { .. }),
        "the call failed as {error:?}, not as an unknown outcome"
    );
    assert!(took < PROMPTLY, "the create gave up after {took:?}");
    assert!(
        service.creates_received().len() > 1,
        "a late attempt was not sent again"
    );
}

/// The two timeouts, an attempt's deadline and the retry limit, print alike, so this pins only
/// the printed text; the unit test in `src/retry.rs` pins which one the retry gave up on.
#[test]
fn a_create_every_attempt_of_which_is_answered_late_prints_a_timeout_as_its_cause() {
    let service = answering_create_with_an_id();
    for _ in 0..ATTEMPTS_IN_SHORT_RETRY {
        service.cue_create(Cue::Delay(PROMPTLY * 2));
    }

    let error = store_of(&service)
        .create(&key("retry-1"), &new_message())
        .expect_err("every answer comes after its attempt's deadline");

    let StoreError::OutcomeUnknown { cause } = error else {
        panic!("the call failed as {error:?}, not as an unknown outcome");
    };
    let cause = cause_once_the_retry_limit_passed(cause.as_ref());
    assert_eq!(cause.to_string(), "deadline has elapsed");
}

#[test]
fn a_show_no_service_answers_by_the_retry_limit_fails_as_a_store_that_cannot_be_reached() {
    let (address, _held) = an_address_no_service_listens_at();

    let error = store_at(&address)
        .show(&prefix("0b6f"))
        .expect_err("no service answers");

    let cause = cause_of_a_store_that_could_not_be_reached(error);
    assert_the_cause_is_a_transport_failure(cause_once_the_retry_limit_passed(
        cause.source().expect("the cause names why"),
    ));
}
