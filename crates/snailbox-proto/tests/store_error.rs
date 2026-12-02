//! A StoreError as it crosses the snailbox.v1 contract: the server turns it into a gRPC status
//! and the client turns that status back into a StoreError. A failure that carries data comes
//! back with the same data; any other status comes back as a Store that could not be reached,
//! read or written.

use prost::Message as _;
use snailbox::store::{IdArgument, StoreError};
use snailbox_proto::store_error::{status_from, store_error_from};
use snailbox_proto::v1::{
    self, store_failure::Failure, KeyUsedForOtherContent, NoDelivery, NoMessage, SeveralMessages,
    StoreFailure,
};
use tonic::{Code, Status};

const STORED_ID: &str = "0b6f4a52-3c1e-4d8a-9f7b-2e5c6d7a8b9c";

/// What the client rebuilds from the status the server sends for `error`.
fn across_the_wire(error: StoreError) -> StoreError {
    store_error_from(status_from(error))
}

#[test]
fn no_message_comes_back_with_its_argument_and_prefix() {
    let error = StoreError::NoMessage {
        argument: IdArgument::ReplyTo,
        prefix: "0b6f".parse().expect("the prefix is not empty"),
    };

    let StoreError::NoMessage { argument, prefix } = across_the_wire(error) else {
        panic!("the failure comes back as NoMessage");
    };
    assert!(matches!(argument, IdArgument::ReplyTo));
    assert_eq!(prefix.as_str(), "0b6f");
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

/// Every `IdArgument` beside the contract value that names it.
const ID_ARGUMENTS: [(IdArgument, v1::IdArgument); 8] = [
    (IdArgument::After, v1::IdArgument::After),
    (IdArgument::Before, v1::IdArgument::Before),
    (IdArgument::Upthread, v1::IdArgument::Upthread),
    (IdArgument::Downthread, v1::IdArgument::Downthread),
    (IdArgument::Thread, v1::IdArgument::Thread),
    (IdArgument::Show, v1::IdArgument::Show),
    (IdArgument::Mark, v1::IdArgument::Mark),
    (IdArgument::ReplyTo, v1::IdArgument::ReplyTo),
];

#[test]
fn no_message_names_each_argument_by_its_contract_value_and_comes_back_with_it() {
    for (sent, on_the_wire) in ID_ARGUMENTS {
        let status = status_from(StoreError::NoMessage {
            argument: sent,
            prefix: "0b6f".parse().expect("the prefix is not empty"),
        });

        let details = StoreFailure::decode(status.details()).expect("the details decode");
        let Some(Failure::NoMessage(NoMessage { argument, .. })) = details.failure else {
            panic!("{sent:?} crosses as NoMessage");
        };
        assert_eq!(argument, i32::from(on_the_wire), "{sent:?}");
        let StoreError::NoMessage { argument, .. } = store_error_from(status) else {
            panic!("{sent:?} comes back as NoMessage");
        };
        assert_eq!(format!("{argument:?}"), format!("{sent:?}"));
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
        store_error_from(status),
        StoreError::Unavailable { .. }
    ));
}

/// The StoreError a client reads from a status whose details are `details`.
fn read_from_details(details: Vec<u8>) -> StoreError {
    store_error_from(Status::with_details(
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
            "an unspecified argument",
            failure(Failure::NoMessage(NoMessage {
                argument: v1::IdArgument::Unspecified.into(),
                prefix: "0b6f".to_owned(),
            })),
        ),
        (
            "an argument this client does not know",
            failure(Failure::NoMessage(NoMessage {
                argument: 99,
                prefix: "0b6f".to_owned(),
            })),
        ),
        (
            "an empty prefix",
            failure(Failure::NoMessage(NoMessage {
                argument: v1::IdArgument::Show.into(),
                prefix: String::new(),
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
