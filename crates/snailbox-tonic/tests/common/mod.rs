//! What the RPC Store's tests share: an RPC Store reaching the scripted service, and the values
//! they send through it.

#![allow(dead_code)] // each test file uses only some of these

use snailbox::idempotency_key::IdempotencyKey;
use snailbox::message::{IdPrefix, Name, NewMessage};
use snailbox_tonic::RpcStore;
use snailbox_tonic_scripted::ScriptedService;

pub const STORED_ID: &str = "0b6f4a52-3c1e-4d8a-9f7b-2e5c6d7a8b9c";

pub fn store_of(service: &ScriptedService) -> RpcStore {
    RpcStore::new(service.address()).expect("the address is valid")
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

/// From alice to bob and carol, replying to the Message `7c1d` names.
pub fn new_message() -> NewMessage {
    NewMessage {
        sender: name("alice"),
        receivers: vec![name("bob"), name("carol")]
            .try_into()
            .expect("each Receiver is named once"),
        subject: "lunch".parse().expect("the subject is not blank"),
        body: Some("at noon".to_owned()),
        reply_to: Some(prefix("7c1d")),
    }
}
