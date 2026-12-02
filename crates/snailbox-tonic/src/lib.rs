//! The RPC Store: a Store kept by a server at an address and reached over gRPC with the
//! snailbox.v1 client (ADR 0003). Each call runs on a tokio runtime the RPC Store owns and
//! blocks until the answer arrives, so the `Store` trait stays synchronous for its callers. The
//! client sends no credentials: who may reach the server is left to the network it listens on.

use snailbox::idempotency_key::IdempotencyKey;
use snailbox::listing::Listing;
use snailbox::message::{
    DeliveryState, IdPrefix, InboxEntry, MessageId, Name, NewMessage, ShownMessage,
};
use snailbox::store::{IdArgument, ListFilter, Store, StoreError};
use snailbox_proto::convert::FromWireError;
use snailbox_proto::store_error::store_error_from;
use snailbox_proto::v1;
use snailbox_proto::v1::store_client::StoreClient;
use tokio::runtime::Runtime;
use tonic::transport::{Channel, ClientTlsConfig, Endpoint};

/// A Store reached at a server address. It opens no connection until its first call. A call
/// that cannot reach the server, or whose answer holds no core value, fails as
/// `StoreError::Unavailable` and is not retried yet (snailbox-8qt.3.3). A refused connection
/// fails at once; the `Endpoint` sets no `connect_timeout` or `timeout`, so a connection the
/// network never answers waits for the operating system's TCP connect timeout, and a server
/// that accepts the connection and never answers holds the call until it does.
pub struct RpcStore {
    runtime: Runtime,
    client: StoreClient<Channel>,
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
    /// An RPC Store for the server at `address`, such as `http://127.0.0.1:50051`. An `https://`
    /// address is reached over TLS, verifying the server's certificate against the webpki roots.
    pub fn new(address: &str) -> Result<Self, OpenError> {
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
        })
    }
}

/// The core value of an answer the server sent, or `Unavailable` when the answer holds none: a
/// Store whose answers cannot be read is one that cannot be read.
// A function: `Result<T, FromWireError>` and `Result<T, StoreError>` are both foreign, so the
// orphan rule allows no impl.
fn read_answer<T>(answer: Result<T, FromWireError>) -> Result<T, StoreError> {
    answer.map_err(|cause| StoreError::Unavailable {
        cause: Box::new(cause),
    })
}

impl Store for RpcStore {
    fn create(&mut self, key: &IdempotencyKey, new: &NewMessage) -> Result<MessageId, StoreError> {
        let response = self
            .runtime
            .block_on(self.client.create(v1::CreateRequest::from((key, new))))
            .map_err(|status| store_error_from(status, |_| IdArgument::ReplyTo))?;
        read_answer(response.into_inner().try_into())
    }

    fn show(&self, prefix: &IdPrefix) -> Result<ShownMessage, StoreError> {
        // The generated client's calls take it mutably and `show`, `list` and `inbox_list` have
        // the Store shared, so each call gets a client of its own over the same channel.
        let mut client = self.client.clone();
        let response = self
            .runtime
            .block_on(client.show(v1::ShowRequest::from(prefix)))
            .map_err(|status| store_error_from(status, |_| IdArgument::Show))?;
        read_answer(response.into_inner().try_into())
    }

    fn list(&self, to: Option<&Name>, filter: &ListFilter) -> Result<Listing, StoreError> {
        let mut client = self.client.clone();
        let response = self
            .runtime
            .block_on(client.list(v1::ListRequest::from((to, filter))))
            .map_err(|status| store_error_from(status, |prefix| filter_argument(filter, prefix)))?;
        read_answer(response.into_inner().try_into())
    }

    fn inbox_list(
        &self,
        receiver: &Name,
        states: &[DeliveryState],
        filter: &ListFilter,
    ) -> Result<Listing<InboxEntry>, StoreError> {
        let mut client = self.client.clone();
        let response = self
            .runtime
            .block_on(client.inbox_list(v1::InboxListRequest::from((receiver, states, filter))))
            .map_err(|status| store_error_from(status, |prefix| filter_argument(filter, prefix)))?;
        read_answer(response.into_inner().try_into())
    }

    fn inbox_mark(
        &mut self,
        receiver: &Name,
        state: DeliveryState,
        prefixes: &[IdPrefix],
    ) -> Result<(), StoreError> {
        self.runtime
            .block_on(
                self.client
                    .inbox_mark(v1::InboxMarkRequest::from((receiver, state, prefixes))),
            )
            .map_err(|status| store_error_from(status, |_| IdArgument::Mark))?;
        Ok(())
    }
}

/// The filter field of `filter` that holds `prefix`, the text a server echoes in a `NoMessage`
/// for a listing. A server that echoes a prefix no field holds breaks the contract; the error then
/// names `--thread`, the last field, rather than failing a second time.
fn filter_argument(filter: &ListFilter, prefix: &IdPrefix) -> IdArgument {
    [
        (&filter.after, IdArgument::After),
        (&filter.before, IdArgument::Before),
        (&filter.upthread, IdArgument::Upthread),
        (&filter.downthread, IdArgument::Downthread),
    ]
    .into_iter()
    .find_map(|(field, argument)| (field.as_ref() == Some(prefix)).then_some(argument))
    .unwrap_or(IdArgument::Thread)
}
