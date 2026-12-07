//! What the RPC Store's tests share: an RPC Store reaching the scripted service, and the values
//! they send through it.

#![allow(dead_code)] // each test file uses only some of these

use std::net::{TcpListener, TcpStream};
use std::time::Duration;

use snailbox::idempotency_key::IdempotencyKey;
use snailbox::listing::Limit;
use snailbox::message::{IdPrefix, Name, NewMessage};
use snailbox::store::ListFilter;
use snailbox_tonic::{Retry, RpcStore};
use snailbox_tonic_scripted::ScriptedService;

pub const STORED_ID: &str = "0b6f4a52-3c1e-4d8a-9f7b-2e5c6d7a8b9c";

/// How long the RPC Store's tests retry: long enough for a few attempts on 127.0.0.1, short
/// enough that a test reaching the retry limit ends quickly. An attempt's deadline leaves room
/// for a second attempt before the retry limit passes.
pub const SHORT_RETRY: Retry = Retry {
    first_delay: Duration::from_millis(10),
    max_delay: Duration::from_millis(100),
    attempt_deadline: Duration::from_millis(100),
    retry_limit: Duration::from_millis(300),
    jitter_seed: None,
};

pub fn store_of(service: &ScriptedService) -> RpcStore {
    store_at(service.address())
}

/// An RPC Store for `address` that retries for `SHORT_RETRY`.
pub fn store_at(address: &str) -> RpcStore {
    RpcStore::with_retry(address, SHORT_RETRY).expect("the address is valid")
}

/// An address on 127.0.0.1 whose port stays bound, by the client end of a connection, for as
/// long as the returned sockets live, with nothing listening on it: a connection to it is
/// refused, and no service started meanwhile can bind it. A port merely freed by a stopped
/// service could be bound again by a ScriptedService another test starts.
pub fn an_address_no_service_listens_at() -> (String, (TcpListener, TcpStream)) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a port of 127.0.0.1 is free");
    let client = TcpStream::connect(
        listener
            .local_addr()
            .expect("a bound listener has an address"),
    )
    .expect("the listener accepts the connection");
    let held = client
        .local_addr()
        .expect("a connected socket has an address");
    (format!("http://{held}"), (listener, client))
}

pub fn name(text: &str) -> Name {
    text.parse().expect("the name is not blank")
}

pub fn prefix(text: &str) -> IdPrefix {
    text.parse().expect("the prefix is valid")
}

pub fn key(text: &str) -> IdempotencyKey {
    text.parse().expect("the key is not blank")
}

/// A filter that narrows nothing, with the default limit.
pub fn no_filter() -> ListFilter {
    ListFilter {
        from: None,
        after: None,
        before: None,
        upthread: None,
        downthread: None,
        thread: None,
        limit: Limit::default(),
    }
}

/// From alice to bob and carol, replying to the Message `7c1d` names.
pub fn new_message() -> NewMessage {
    NewMessage {
        sender: name("alice"),
        receivers: vec![name("bob"), name("carol")]
            .try_into()
            .expect("each Receiver is named once"),
        subject: "lunch".parse().expect("the subject is not blank"),
        body: Some("at noon".parse().expect("the body is not empty")),
        reply_to: Some(prefix("7c1d")),
    }
}
