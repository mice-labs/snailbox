//! The snailbox.v1 gRPC contract (ADR 0003): the messages and the `Store` service declared in
//! `proto/snailbox/v1/snailbox.proto`, with the client and server code generated from it, and
//! `store_error`, which carries a `StoreError` across as a gRPC status.
//!
//! The generated code is committed, so building this crate needs no `protoc`; `make proto`
//! regenerates it after the `.proto` changes, and that needs `protoc`: the one the `PROTOC`
//! variable names, or else the one on the `PATH`. The `convert` module turns the generated
//! messages into snailbox's core types and back, so the core types carry no prost trait.

pub mod convert;

// The generated server clones its `Arc` the short way, which the workspace lints refuse; the
// code is regenerated, not edited, so the lint is lifted here.
#[allow(clippy::clone_on_ref_ptr)]
pub mod v1 {
    include!("generated/snailbox.v1.rs");
}

pub mod store_error;
