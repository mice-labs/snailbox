//! The RPC Store: a Store kept by a server at an address and reached over gRPC with the
//! snailbox.v1 client (ADR 0003). Each call runs on a tokio runtime the RPC Store owns and
//! blocks until the answer arrives or the retry limit passes, so the `Store` trait stays
//! synchronous for its callers. The client sends no credentials: who may reach the server is
//! left to the network it listens on.

mod retry;

use std::future::Future;

use snailbox::idempotency_key::IdempotencyKey;
use snailbox::listing::Listing;
use snailbox::message::{
    DeliveryState, IdPrefix, InboxEntry, MessageId, Name, NewMessage, ShownMessage,
};
use snailbox::store::{ListFilter, Store, StoreError};
use snailbox_proto::convert::FromWireError;
use snailbox_proto::store_error::store_error_from;
use snailbox_proto::v1;
use snailbox_proto::v1::store_client::StoreClient;
use tokio::runtime::Runtime;
use tonic::transport::{Channel, ClientTlsConfig, Endpoint};
use tonic::{Response, Status};

pub use retry::Retry;
use retry::StayedUnavailable;

/// A Store reached at a server address. It opens no connection until its first call. A call no
/// answer arrives for, because the attempt fails in transport (such as a refused, reset or
/// dropped connection, a failed TLS handshake, or, on tonic 0.14, any other client error with a
/// source) or its deadline passes, or that is answered with an Unavailable status, by the server
/// or a proxy before it, is sent again as its `Retry` says; a `create` sends the same Idempotency
/// key each time. When the retry limit passes that way, `create` fails as
/// `StoreError::OutcomeUnknown` and every other operation as `StoreError::Unavailable`. Any other
/// answer ends the call, an error status included. An answer that holds no core value fails as
/// `StoreError::Unavailable`, except a `create`'s, which fails as `StoreError::OutcomeUnknown`
/// because the Message may be stored.
///
/// The `cause` of a `create`'s `OutcomeUnknown` is, when the retry limit passed, how the last
/// attempt that ended failed: a transport failure, an Unavailable status the server or a proxy
/// before it answered with, or the attempt deadline passing. Read it down the error's `source()`
/// chain. When no attempt ended before the retry limit passed, it is the retry limit's own
/// timeout. The attempt deadline and the retry limit's timeout both print as tokio's "deadline
/// has elapsed", so the text alone does not say which passed. When the answer arrived but could
/// not be read, the `cause` is the decode error of that answer instead.
pub struct RpcStore {
    runtime: Runtime,
    client: StoreClient<Channel>,
    retry: Retry,
}

/// Why an RPC Store could not be made.
#[derive(Debug, thiserror::Error)]
pub enum OpenError {
    /// The address is no URI tonic can connect to.
    #[error("{address} is not a server address")]
    InvalidAddress {
        address: String,
        #[source]
        cause: tonic::transport::Error,
    },
    /// The TLS settings of an `https://` address could not be applied.
    #[error("cannot set up TLS for {address}")]
    Tls {
        address: String,
        #[source]
        cause: tonic::transport::Error,
    },
    /// The runtime the calls run on could not be built.
    #[error("cannot start the runtime that reaches the Store")]
    Runtime(#[source] std::io::Error),
}

impl RpcStore {
    /// An RPC Store for the server at `address`, such as `http://127.0.0.1:50051`, retrying as
    /// `Retry::default()` says. An `https://` address is reached over TLS, as `with_retry` says.
    pub fn new(address: &str) -> Result<Self, OpenError> {
        Self::with_retry(address, Retry::default())
    }

    /// An RPC Store for the server at `address` that retries as `retry` says. An `https://`
    /// address is reached over TLS, verifying the server's certificate against the webpki roots.
    pub fn with_retry(address: &str, retry: Retry) -> Result<Self, OpenError> {
        let mut endpoint = Endpoint::from_shared(address.to_owned()).map_err(|cause| {
            OpenError::InvalidAddress {
                address: address.to_owned(),
                cause,
            }
        })?;
        if address.starts_with("https://") {
            // Trusts the webpki root certificates and sends no client certificate (ADR 0003).
            endpoint = endpoint
                .tls_config(ClientTlsConfig::new().with_webpki_roots())
                .map_err(|cause| OpenError::Tls {
                    address: address.to_owned(),
                    cause,
                })?;
        }
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(OpenError::Runtime)?;
        // The lazy channel spawns its connection task when it is made, so it is made inside the
        // runtime that later drives each call.
        let channel = {
            let _inside = runtime.enter();
            endpoint.connect_lazy()
        };
        Ok(Self {
            runtime,
            client: StoreClient::new(channel),
            retry,
        })
    }

    /// The server's answer to the call `attempt` makes with a client of its own, made again
    /// while it gets no answer or an Unavailable one, or `StayedUnavailable` once the retry
    /// limit passes.
    // Each attempt gets a client of its own over the same channel: the generated client's calls
    // take it mutably, and each attempt's future holds it.
    fn call<T, Attempt>(
        &self,
        mut attempt: impl FnMut(StoreClient<Channel>) -> Attempt,
    ) -> Result<Result<Response<T>, Status>, StayedUnavailable>
    where
        Attempt: Future<Output = Result<Response<T>, Status>>,
    {
        self.runtime
            .block_on(self.retry.call(|| attempt(self.client.clone())))
    }
}

/// Why an operation other than `create` failed at the retry limit: the message the caller
/// prints, and how the Store stayed unavailable as its source.
#[derive(Debug, thiserror::Error)]
#[error("could not reach the Store")]
struct CouldNotReach(#[source] StayedUnavailable);

impl From<CouldNotReach> for StoreError {
    fn from(cause: CouldNotReach) -> Self {
        StoreError::Unavailable {
            cause: Box::new(cause),
        }
    }
}

impl Store for RpcStore {
    fn create(&mut self, key: &IdempotencyKey, new: &NewMessage) -> Result<MessageId, StoreError> {
        let request = v1::CreateRequest::new(key, new);
        let response = self
            .call(|mut client| {
                let request = request.clone();
                async move { client.create(request).await }
            })
            .map_err(|stayed_unavailable| StoreError::OutcomeUnknown {
                cause: Box::new(stayed_unavailable),
            })?
            .map_err(store_error_from)?;
        // An answer that arrived but cannot be read may still report a stored Message.
        response
            .into_inner()
            .try_into()
            .map_err(|cause: FromWireError| StoreError::OutcomeUnknown {
                cause: Box::new(cause),
            })
    }

    fn show(&self, prefix: &IdPrefix) -> Result<ShownMessage, StoreError> {
        let request = v1::ShowRequest::from(prefix);
        let response = self
            .call(|mut client| {
                let request = request.clone();
                async move { client.show(request).await }
            })
            .map_err(CouldNotReach)?
            .map_err(store_error_from)?;
        Ok(response.into_inner().try_into()?)
    }

    fn list(&self, to: Option<&Name>, filter: &ListFilter) -> Result<Listing, StoreError> {
        let request = v1::ListRequest::new(to, filter);
        let response = self
            .call(|mut client| {
                let request = request.clone();
                async move { client.list(request).await }
            })
            .map_err(CouldNotReach)?
            .map_err(store_error_from)?;
        Ok(response.into_inner().try_into()?)
    }

    fn inbox_list(
        &self,
        receiver: &Name,
        states: &[DeliveryState],
        filter: &ListFilter,
    ) -> Result<Listing<InboxEntry>, StoreError> {
        let request = v1::InboxListRequest::new(receiver, states, filter);
        let response = self
            .call(|mut client| {
                let request = request.clone();
                async move { client.inbox_list(request).await }
            })
            .map_err(CouldNotReach)?
            .map_err(store_error_from)?;
        Ok(response.into_inner().try_into()?)
    }

    fn inbox_mark(
        &mut self,
        receiver: &Name,
        state: DeliveryState,
        prefixes: &[IdPrefix],
    ) -> Result<(), StoreError> {
        let request = v1::InboxMarkRequest::new(receiver, state, prefixes);
        self.call(|mut client| {
            let request = request.clone();
            async move { client.inbox_mark(request).await }
        })
        .map_err(CouldNotReach)?
        .map_err(store_error_from)?;
        Ok(())
    }
}
