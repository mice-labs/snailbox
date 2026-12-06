//! A `StoreError` as a gRPC status and back. The failures that carry data a caller acts on put a
//! `StoreFailure` in the status details; the client rebuilds the same `StoreError` from them,
//! and reads any status whose details it cannot rebuild one from as a Store that could not be
//! reached, read or written. A `NoMessage` crosses with its prefix and the id argument that held
//! it; one whose argument is unspecified or unknown is unreadable details, so it reads as a Store
//! that could not be reached, read or written too.
//! An unreachable Store crosses as an Unavailable status with no details, and its cause stays
//! with the server; gRPC reads that code as one to retry, so a client may send the call again
//! before it gives up. An unknown outcome is the client's own finding, a create that got no
//! answer, or only Unavailable ones, until its retry limit passed, or whose answer arrived but
//! could not be decoded; a server whose Store found one, such as a server that itself reaches its
//! Store over gRPC, answers as for an unreachable Store, with the unknown outcome's message, and
//! its client reads an unreachable Store.
//! A `StoreError` variant newer than this crate crosses as an Unknown status with no details,
//! which its client also reads as an unreachable Store, but does not retry.
//! An answer that a caller decodes and then cannot read, a `FromWireError`, converts through
//! `From` to a Store that could not be read, with the decode error as its cause. `store_error_from`
//! does not use that conversion: a status whose details hold no usable `Failure` reads as a Store
//! that could not be reached, read or written, with the status as its cause.

use prost::Message as _;
use snailbox::store::StoreError;
use tonic::{Code, Status};

use crate::convert::{id_argument, parse, parse_each, FromWireError};
use crate::v1;
use crate::v1::store_failure::Failure;
use crate::v1::{KeyUsedForOtherContent, NoDelivery, NoMessage, SeveralMessages, StoreFailure};

// Neither `StoreError` nor `Status` is this crate's, so the orphan rule leaves the two
// conversions between them, `status_from` and `store_error_from`, as functions rather than
// `From` impls. The match in `status_from` from `StoreError` to `Failure` stays a match: an
// `Unavailable` and an `OutcomeUnknown` have no `Failure`, and each arm also picks the status code.

/// The status a server answers with when a Store operation fails with `error`.
pub fn status_from(error: StoreError) -> Status {
    let message = error.to_string();
    let (code, failure) = match error {
        StoreError::NoMessage { argument, prefix } => (
            Code::NotFound,
            Failure::NoMessage(NoMessage {
                prefix: prefix.to_string(),
                argument: v1::IdArgument::from(argument).into(),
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
        // `StoreError` is non_exhaustive (snailbox-hx35), so this arm is for a variant added to
        // `snailbox` after this crate was built against it; no such variant exists in this
        // workspace, so no test can reach it. Until this match names it, it crosses with its
        // message, no details and UNKNOWN rather than UNAVAILABLE, so a client does not retry a
        // failure nobody has said is transient; that client reads it, as any status without
        // usable details, as a Store that could not be reached, read or written.
        _ => return Status::new(Code::Unknown, message),
    };
    let details = StoreFailure {
        failure: Some(failure),
    };
    Status::with_details(code, message, details.encode_to_vec().into())
}

/// The `StoreError` a client reads from a failed call's `status`.
pub fn store_error_from(status: Status) -> StoreError {
    let read = StoreFailure::decode(status.details())
        .ok()
        .and_then(|details| details.failure)
        .and_then(|failure| StoreError::try_from(failure).ok());
    read.unwrap_or_else(|| StoreError::Unavailable {
        cause: Box::new(status),
    })
}

/// `?` applies this conversion to an answer a client cannot decode: `StoreError::Unavailable`, with
/// the decode error as its cause, whatever the server did to send that answer. The RPC Store's
/// `create` does not take this default: it maps the decode error to
/// `StoreError::OutcomeUnknown`, because the Message may have been stored.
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

/// The `StoreError` a `Failure` carries. A field that holds no core value fails with a
/// `FromWireError` naming that field, and a SeveralMessages with no ids fails with
/// `MissingField` naming `ids`; a NoMessage argument that is unspecified or outside the
/// wire enum fails with `UnknownIdArgument` naming its number instead.
impl TryFrom<Failure> for StoreError {
    type Error = FromWireError;

    fn try_from(failure: Failure) -> Result<Self, Self::Error> {
        match failure {
            Failure::NoMessage(NoMessage { prefix, argument }) => Ok(StoreError::NoMessage {
                argument: id_argument(argument)?,
                prefix: parse("prefix", &prefix)?,
            }),
            Failure::SeveralMessages(SeveralMessages { ids, .. }) if ids.is_empty() => {
                Err(FromWireError::MissingField("ids"))
            }
            Failure::SeveralMessages(SeveralMessages { prefix, ids }) => {
                Ok(StoreError::SeveralMessages {
                    prefix: parse("prefix", &prefix)?,
                    ids: parse_each("ids", &ids)?,
                })
            }
            Failure::NoDelivery(NoDelivery { id, receiver }) => Ok(StoreError::NoDelivery {
                id: parse("id", &id)?,
                receiver: parse("receiver", &receiver)?,
            }),
            Failure::KeyUsedForOtherContent(KeyUsedForOtherContent { idempotency_key }) => {
                Ok(StoreError::KeyUsedForOtherContent {
                    key: idempotency_key.parse().map_err(FromWireError::InvalidKey)?,
                })
            }
        }
    }
}
