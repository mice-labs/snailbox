//! A `StoreError` as a gRPC status and back. The failures that carry data a caller acts on put a
//! `StoreFailure` in the status details; the client rebuilds the same `StoreError` from them,
//! and reads any status whose details it cannot rebuild one from as a Store that could not be
//! reached, read or written. That failure crosses as a status with no details, and its cause
//! stays with the server. A create whose answer never reached the client is no `StoreError` the
//! server can hold, so it has no status here.

use prost::Message as _;
use snailbox::store::{IdArgument, StoreError};
use tonic::{Code, Status};

use crate::v1::store_failure::Failure;
use crate::v1::{
    self, KeyUsedForOtherContent, NoDelivery, NoMessage, SeveralMessages, StoreFailure,
};

// Neither `StoreError` nor `Status` is this crate's, so the orphan rule leaves the two
// conversions between them, `status_from` and `store_error_from`, as functions rather than
// `From` impls. `IdArgument`'s conversion below has a `From` impl because its target is ours.

/// The status a server answers with when a Store operation fails with `error`.
pub fn status_from(error: StoreError) -> Status {
    let message = error.to_string();
    let (code, failure) = match error {
        StoreError::NoMessage { argument, prefix } => (
            Code::NotFound,
            Failure::NoMessage(NoMessage {
                argument: v1::IdArgument::from(argument).into(),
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
        StoreError::Unavailable { .. } => return Status::new(Code::Unavailable, message),
    };
    let details = StoreFailure {
        failure: Some(failure),
    };
    Status::with_details(code, message, details.encode_to_vec().into())
}

/// The `StoreError` a client reads from a failed call's `status`.
pub fn store_error_from(status: Status) -> StoreError {
    match rebuilt(&status) {
        Some(error) => error,
        None => StoreError::Unavailable {
            cause: Box::new(status),
        },
    }
}

/// The data-bearing failure `status` carries in its details, or `None` when they hold none
/// this client can read.
fn rebuilt(status: &Status) -> Option<StoreError> {
    let failure = StoreFailure::decode(status.details()).ok()?.failure?;
    match failure {
        Failure::NoMessage(NoMessage { argument, prefix }) => Some(StoreError::NoMessage {
            argument: id_argument(argument)?,
            prefix: prefix.parse().ok()?,
        }),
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

impl From<IdArgument> for v1::IdArgument {
    fn from(argument: IdArgument) -> Self {
        match argument {
            IdArgument::After => Self::After,
            IdArgument::Before => Self::Before,
            IdArgument::Upthread => Self::Upthread,
            IdArgument::Downthread => Self::Downthread,
            IdArgument::Thread => Self::Thread,
            IdArgument::Show => Self::Show,
            IdArgument::Mark => Self::Mark,
            IdArgument::ReplyTo => Self::ReplyTo,
        }
    }
}

/// The argument the contract's `argument` field names, or `None` for one it does not know or
/// for `ID_ARGUMENT_UNSPECIFIED`, which names none.
fn id_argument(argument: i32) -> Option<IdArgument> {
    match v1::IdArgument::try_from(argument).ok()? {
        v1::IdArgument::Unspecified => None,
        v1::IdArgument::After => Some(IdArgument::After),
        v1::IdArgument::Before => Some(IdArgument::Before),
        v1::IdArgument::Upthread => Some(IdArgument::Upthread),
        v1::IdArgument::Downthread => Some(IdArgument::Downthread),
        v1::IdArgument::Thread => Some(IdArgument::Thread),
        v1::IdArgument::Show => Some(IdArgument::Show),
        v1::IdArgument::Mark => Some(IdArgument::Mark),
        v1::IdArgument::ReplyTo => Some(IdArgument::ReplyTo),
    }
}
