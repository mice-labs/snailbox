//! A `StoreError` as a gRPC status and back. The failures that carry data a caller acts on put a
//! `StoreFailure` in the status details; the client rebuilds the same `StoreError` from them,
//! and reads any status whose details it cannot rebuild one from as a Store that could not be
//! reached, read or written. A `NoMessage` crosses with only its prefix: the client knows which
//! argument of the request it sent gave that prefix, and names it when it rebuilds the error.
//! An unreachable Store crosses as an Unavailable status with no details, and its cause stays
//! with the server; gRPC reads that code as one to retry, so a client may send the call again
//! before it gives up. An unknown outcome is the client's own finding, a create that got no
//! answer, or only Unavailable ones, until its retry limit passed; a server whose Store found
//! one, such as a server that itself reaches its Store over gRPC, answers as for an unreachable
//! Store, with the unknown outcome's message, and its client reads an unreachable Store.
//! An answer that arrives but that the client cannot decode, a `FromWireError`, is read as a
//! Store that could not be read too, with the decode error as its cause.

use prost::Message as _;
use snailbox::message::IdPrefix;
use snailbox::store::{IdArgument, StoreError};
use tonic::{Code, Status};

use crate::convert::FromWireError;
use crate::v1::store_failure::Failure;
use crate::v1::{KeyUsedForOtherContent, NoDelivery, NoMessage, SeveralMessages, StoreFailure};

// Neither `StoreError` nor `Status` is this crate's, so the orphan rule leaves the two
// conversions between them, `status_from` and `store_error_from`, as functions rather than
// `From` impls. The matches inside them between `StoreError` and `Failure` stay matches too,
// though `Failure` is this crate's: an `Unavailable` has no `Failure` and each arm also picks the
// status code, and a `NoMessage` read back needs `argument_for`, which no impl can take.

/// The status a server answers with when a Store operation fails with `error`.
pub fn status_from(error: StoreError) -> Status {
    let message = error.to_string();
    let (code, failure) = match error {
        StoreError::NoMessage { prefix, .. } => (
            Code::NotFound,
            Failure::NoMessage(NoMessage {
                prefix: prefix.to_string(),
            }),
        ),
        StoreError::SeveralMessages { prefix, ids } => (
            Code::InvalidArgument,
            Failure::SeveralMessages(SeveralMessages {
                prefix: prefix.to_string(),
                ids: ids.iter().map(ToString::to_string).collect(),
            }),
        ),
        StoreError::NoDelivery { id, receiver } => (
            Code::NotFound,
            Failure::NoDelivery(NoDelivery {
                id: id.to_string(),
                receiver: receiver.to_string(),
            }),
        ),
        StoreError::KeyUsedForOtherContent { key } => (
            Code::AlreadyExists,
            Failure::KeyUsedForOtherContent(KeyUsedForOtherContent {
                idempotency_key: key.to_string(),
            }),
        ),
        StoreError::Unavailable { .. } | StoreError::OutcomeUnknown { .. } => {
            return Status::new(Code::Unavailable, message)
        }
    };
    let details = StoreFailure {
        failure: Some(failure),
    };
    Status::with_details(code, message, details.encode_to_vec().into())
}

/// The `StoreError` a client reads from a failed call's `status`. A `NoMessage` takes its
/// argument from `argument_for`, given the prefix no Message matched: the argument of the
/// client's own request that gave that prefix.
pub fn store_error_from(
    status: Status,
    argument_for: impl FnOnce(&IdPrefix) -> IdArgument,
) -> StoreError {
    match rebuilt(&status, argument_for) {
        Some(error) => error,
        None => StoreError::Unavailable {
            cause: Box::new(status),
        },
    }
}

/// How a client reads an answer it cannot decode: as `StoreError::Unavailable`, with the decode
/// error as its cause, whatever the server did to send that answer.
///
/// Requests are the other direction and do not pass through here: a server that cannot decode a
/// request is expected to answer INVALID_ARGUMENT. Nothing in this repo enforces that, as no
/// server lives here.
impl From<FromWireError> for StoreError {
    fn from(cause: FromWireError) -> Self {
        StoreError::Unavailable {
            cause: Box::new(cause),
        }
    }
}

/// The data-bearing failure `status` carries in its details, or `None` when they hold none
/// this client can read.
// A function rather than a `TryFrom<&Status>` impl, for the reasons in the note above
// `status_from`.
fn rebuilt(
    status: &Status,
    argument_for: impl FnOnce(&IdPrefix) -> IdArgument,
) -> Option<StoreError> {
    let failure = StoreFailure::decode(status.details()).ok()?.failure?;
    match failure {
        Failure::NoMessage(NoMessage { prefix }) => {
            let prefix = prefix.parse().ok()?;
            Some(StoreError::NoMessage {
                argument: argument_for(&prefix),
                prefix,
            })
        }
        Failure::SeveralMessages(SeveralMessages { ids, .. }) if ids.is_empty() => None,
        Failure::SeveralMessages(SeveralMessages { prefix, ids }) => {
            Some(StoreError::SeveralMessages {
                prefix: prefix.parse().ok()?,
                ids: ids
                    .iter()
                    .map(|id| id.parse().ok())
                    .collect::<Option<_>>()?,
            })
        }
        Failure::NoDelivery(NoDelivery { id, receiver }) => Some(StoreError::NoDelivery {
            id: id.parse().ok()?,
            receiver: receiver.parse().ok()?,
        }),
        Failure::KeyUsedForOtherContent(KeyUsedForOtherContent { idempotency_key }) => {
            Some(StoreError::KeyUsedForOtherContent {
                key: idempotency_key.parse().ok()?,
            })
        }
    }
}
