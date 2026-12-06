//! A StoreError as it crosses the snailbox.v1 contract: the server turns it into a gRPC status
//! and the client turns that status back into a StoreError. A failure that carries data comes
//! back with the same data, a NoMessage's argument included; any other status, and a NoMessage
//! whose argument is unspecified or unknown, comes back as a Store that could not be reached,
//! read or written. A FromWireError is read as a Store that could not be read, with the decode
//! error as cause; a status whose details hold no usable Failure is read as a Store that could
//! not be reached, read or written, with the status as cause.

use prost::Message as _;
use snailbox::store::{IdArgument, StoreError};
use snailbox_proto::convert::FromWireError;
use snailbox_proto::store_error::{status_from, store_error_from};
use snailbox_proto::v1;
use snailbox_proto::v1::{
    store_failure::Failure, KeyUsedForOtherContent, NoDelivery, NoMessage, SeveralMessages,
    StoreFailure,
};
use tonic::{Code, Status};

const STORED_ID: &str = "0b6f4a52-3c1e-4d8a-9f7b-2e5c6d7a8b9c";

/// A number no `v1::IdArgument` has, as a newer server's argument would arrive.
const UNKNOWN_ARGUMENT_NUMBER: i32 = 99;

/// What the client rebuilds from the status the server sends for `error`.
fn across_the_wire(error: StoreError) -> StoreError {
    store_error_from(status_from(error))
}

#[test]
fn no_message_crosses_with_its_prefix_and_its_argument() {
    let status = status_from(StoreError::NoMessage {
        argument: IdArgument::ReplyTo,
        prefix: "0b6f".parse().expect("the prefix is not empty"),
    });

    let details = StoreFailure::decode(status.details()).expect("the details decode");
    assert_eq!(
        details.failure,
        Some(Failure::NoMessage(NoMessage {
            prefix: "0b6f".to_owned(),
            argument: v1::IdArgument::ReplyTo.into(),
        }))
    );
}

#[test]
fn no_message_comes_back_with_its_prefix_and_its_argument_for_every_argument() {
    // Every wire value but the unspecified zero, read off the generated enum (its numbers run
    // without a gap), so a variant added to the contract is tried here without editing a list.
    let arguments: Vec<IdArgument> = (1..)
        .map_while(|number| v1::IdArgument::try_from(number).ok())
        .map(|wire| IdArgument::try_from(wire).expect("a specified wire argument is a core one"))
        .collect();
    assert_eq!(arguments.len(), 8, "the contract names eight id arguments");
    for sent in arguments {
        let error = StoreError::NoMessage {
            argument: sent,
            prefix: "0b6f".parse().expect("the prefix is not empty"),
        };

        let StoreError::NoMessage { argument, prefix } = across_the_wire(error) else {
            panic!("the failure comes back as NoMessage for {sent:?}");
        };

        assert_eq!(argument, sent);
        assert_eq!(prefix.as_str(), "0b6f");
    }
}

#[test]
fn each_core_argument_maps_to_the_wire_argument_of_its_name_and_back() {
    let named = [
        (IdArgument::After, v1::IdArgument::After),
        (IdArgument::Before, v1::IdArgument::Before),
        (IdArgument::Upthread, v1::IdArgument::Upthread),
        (IdArgument::Downthread, v1::IdArgument::Downthread),
        (IdArgument::Thread, v1::IdArgument::Thread),
        (IdArgument::ReplyTo, v1::IdArgument::ReplyTo),
        (IdArgument::Show, v1::IdArgument::Show),
        (IdArgument::Mark, v1::IdArgument::Mark),
    ];
    for (core, wire) in named {
        assert_eq!(v1::IdArgument::from(core), wire, "{core:?} to the wire");
        assert_eq!(
            IdArgument::try_from(wire).expect("a named wire argument"),
            core,
            "{wire:?} to the core",
        );
    }
}

#[test]
fn a_no_message_with_an_unspecified_argument_is_read_as_an_unavailable_store() {
    let details = failure(Failure::NoMessage(NoMessage {
        prefix: "0b6f".to_owned(),
        argument: v1::IdArgument::Unspecified.into(),
    }));

    let error = read_from_details(details);

    assert!(matches!(error, StoreError::Unavailable { .. }), "{error:?}");
}

#[test]
fn several_messages_comes_back_with_its_prefix_and_every_matching_id() {
    let ids = [
        "0b6f4a52-3c1e-4d8a-9f7b-2e5c6d7a8b9c",
        "0b1d9e2f-0a4b-4c6d-8e1f-3a5b7c9d1e2f",
    ];
    let error = StoreError::SeveralMessages {
        prefix: "0b".parse().expect("the prefix is not empty"),
        ids: ids
            .iter()
            .map(|id| id.parse().expect("the id is a UUID"))
            .collect(),
    };

    let StoreError::SeveralMessages { prefix, ids: got } = across_the_wire(error) else {
        panic!("the failure comes back as SeveralMessages");
    };
    assert_eq!(prefix.as_str(), "0b");
    assert_eq!(got.iter().map(ToString::to_string).collect::<Vec<_>>(), ids);
}

#[test]
fn no_delivery_comes_back_with_the_message_id_and_the_receiver() {
    let error = StoreError::NoDelivery {
        id: STORED_ID.parse().expect("the id is a UUID"),
        receiver: "dave".parse().expect("the name is not blank"),
    };

    let StoreError::NoDelivery { id, receiver } = across_the_wire(error) else {
        panic!("the failure comes back as NoDelivery");
    };
    assert_eq!(id.to_string(), STORED_ID);
    assert_eq!(receiver.as_str(), "dave");
}

#[test]
fn key_used_for_other_content_comes_back_with_the_idempotency_key() {
    let error = StoreError::KeyUsedForOtherContent {
        key: " Retry-1 ".parse().expect("the key is not blank"),
    };

    let StoreError::KeyUsedForOtherContent { key } = across_the_wire(error) else {
        panic!("the failure comes back as KeyUsedForOtherContent");
    };
    assert_eq!(key.to_string(), " Retry-1 ");
}

#[test]
fn a_data_bearing_failure_crosses_with_its_grpc_code_and_its_message() {
    let cases = [
        (
            StoreError::NoMessage {
                argument: IdArgument::Show,
                prefix: "0b6f".parse().expect("the prefix is not empty"),
            },
            Code::NotFound,
            "no Message has an id starting with 0b6f",
        ),
        (
            StoreError::SeveralMessages {
                prefix: "0b".parse().expect("the prefix is not empty"),
                ids: vec![STORED_ID.parse().expect("the id is a UUID")],
            },
            Code::InvalidArgument,
            "the id prefix 0b matches several Messages:\n\
             0b6f4a52-3c1e-4d8a-9f7b-2e5c6d7a8b9c\n\
             give more characters of the id to pick one",
        ),
        (
            StoreError::NoDelivery {
                id: STORED_ID.parse().expect("the id is a UUID"),
                receiver: "dave".parse().expect("the name is not blank"),
            },
            Code::NotFound,
            "Message 0b6f4a52-3c1e-4d8a-9f7b-2e5c6d7a8b9c has no Delivery for dave",
        ),
        (
            StoreError::KeyUsedForOtherContent {
                key: "retry-1".parse().expect("the key is not blank"),
            },
            Code::AlreadyExists,
            "the Idempotency key retry-1 was already used to create a different Message; \
             give a new key, or none",
        ),
    ];

    for (error, code, message) in cases {
        let case = format!("{error:?}");

        let status = status_from(error);

        assert_eq!(status.code(), code, "{case}");
        assert_eq!(status.message(), message, "{case}");
    }
}

#[test]
fn an_unavailable_store_crosses_with_no_details_nor_its_cause_and_comes_back_unavailable() {
    let status = status_from(StoreError::Unavailable {
        cause: "the disk is full".into(),
    });

    assert_eq!(status.code(), Code::Unavailable);
    assert_eq!(status.message(), "cannot reach, read or write the Store");
    assert!(status.details().is_empty(), "no details: {status:?}");
    assert!(matches!(
        read_by_client(status),
        StoreError::Unavailable { .. }
    ));
}

#[test]
fn an_unknown_outcome_crosses_with_its_message_and_comes_back_unavailable() {
    let status = status_from(StoreError::OutcomeUnknown {
        cause: "the connection dropped".into(),
    });

    assert_eq!(status.code(), Code::Unavailable);
    assert_eq!(
        status.message(),
        "the Store gave no usable answer (none, only UNAVAILABLE ones, or one that could not be \
         read), so whether the Message was stored is unknown"
    );
    assert!(status.details().is_empty(), "no details: {status:?}");
    assert!(matches!(
        read_by_client(status),
        StoreError::Unavailable { .. }
    ));
}

#[test]
fn an_answer_the_client_cannot_decode_is_read_as_an_unavailable_store_with_the_reason_as_cause() {
    let error = StoreError::from(FromWireError::MissingField("message"));

    let StoreError::Unavailable { cause } = error else {
        panic!("the answer is read as Unavailable, not {error:?}");
    };
    assert_eq!(cause.to_string(), "the message field is missing");
}

/// The StoreError a client reads from `status`.
fn read_by_client(status: Status) -> StoreError {
    store_error_from(status)
}

/// The StoreError a client reads from a status whose details are `details`.
fn read_from_details(details: Vec<u8>) -> StoreError {
    read_by_client(Status::with_details(
        Code::NotFound,
        "the server failed",
        details.into(),
    ))
}

fn failure(failure: Failure) -> Vec<u8> {
    StoreFailure {
        failure: Some(failure),
    }
    .encode_to_vec()
}

#[test]
fn a_status_without_usable_details_is_read_as_an_unavailable_store() {
    let unusable = [
        ("no details", Vec::new()),
        ("details that are no StoreFailure", vec![0xff, 0xff, 0xff]),
        (
            "a StoreFailure holding no failure",
            StoreFailure::default().encode_to_vec(),
        ),
        (
            "an empty prefix",
            failure(Failure::NoMessage(NoMessage {
                prefix: String::new(),
                argument: v1::IdArgument::Show.into(),
            })),
        ),
        (
            "an argument number outside the wire enum",
            failure(Failure::NoMessage(NoMessage {
                prefix: "0b6f".to_owned(),
                argument: UNKNOWN_ARGUMENT_NUMBER,
            })),
        ),
        (
            "several Messages with no ids",
            failure(Failure::SeveralMessages(SeveralMessages {
                prefix: "0b".to_owned(),
                ids: Vec::new(),
            })),
        ),
        (
            "an id that is not a UUID",
            failure(Failure::SeveralMessages(SeveralMessages {
                prefix: "0b".to_owned(),
                ids: vec![STORED_ID.to_owned(), "0b-not-a-uuid".to_owned()],
            })),
        ),
        (
            "a blank Receiver",
            failure(Failure::NoDelivery(NoDelivery {
                id: STORED_ID.to_owned(),
                receiver: " ".to_owned(),
            })),
        ),
        (
            "a blank Idempotency key",
            failure(Failure::KeyUsedForOtherContent(KeyUsedForOtherContent {
                idempotency_key: String::new(),
            })),
        ),
    ];

    for (case, details) in unusable {
        let error = read_from_details(details);

        assert!(
            matches!(error, StoreError::Unavailable { .. }),
            "{case} gives {error:?}"
        );
    }
}

#[test]
fn a_failure_with_one_broken_or_missing_field_is_refused_with_its_reason() {
    let cases = [
        (
            "an empty NoMessage prefix",
            Failure::NoMessage(NoMessage {
                prefix: String::new(),
                argument: v1::IdArgument::Show.into(),
            }),
            "the prefix field holds no valid value",
        ),
        (
            "an unspecified NoMessage argument",
            Failure::NoMessage(NoMessage {
                prefix: "0b6f".to_owned(),
                argument: v1::IdArgument::Unspecified.into(),
            }),
            "0 is not an id argument",
        ),
        (
            "a NoMessage argument outside the wire enum",
            Failure::NoMessage(NoMessage {
                prefix: "0b6f".to_owned(),
                argument: UNKNOWN_ARGUMENT_NUMBER,
            }),
            "99 is not an id argument",
        ),
        (
            "a SeveralMessages with no ids",
            Failure::SeveralMessages(SeveralMessages {
                prefix: "0b".to_owned(),
                ids: Vec::new(),
            }),
            "the ids field is missing",
        ),
        (
            "a SeveralMessages with a blank prefix",
            Failure::SeveralMessages(SeveralMessages {
                prefix: String::new(),
                ids: vec![STORED_ID.to_owned()],
            }),
            "the prefix field holds no valid value",
        ),
        (
            "a SeveralMessages with an id that is not a UUID",
            Failure::SeveralMessages(SeveralMessages {
                prefix: "0b".to_owned(),
                ids: vec![STORED_ID.to_owned(), "0b-not-a-uuid".to_owned()],
            }),
            "the ids field holds no valid value",
        ),
        (
            "a NoDelivery whose id is not a UUID",
            Failure::NoDelivery(NoDelivery {
                id: "0b-not-a-uuid".to_owned(),
                receiver: "dave".to_owned(),
            }),
            "the id field holds no valid value",
        ),
        (
            "a NoDelivery with a blank Receiver",
            Failure::NoDelivery(NoDelivery {
                id: STORED_ID.to_owned(),
                receiver: " ".to_owned(),
            }),
            "the receiver field holds no valid value",
        ),
        (
            "a KeyUsedForOtherContent with a blank Idempotency key",
            Failure::KeyUsedForOtherContent(KeyUsedForOtherContent {
                idempotency_key: String::new(),
            }),
            "the idempotency_key field holds no valid Idempotency key",
        ),
    ];

    for (case, failure, message) in cases {
        let error = StoreError::try_from(failure).expect_err(case);

        assert_eq!(error.to_string(), message, "{case}");
    }
}
