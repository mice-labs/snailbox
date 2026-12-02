//! The snailbox.v1 gRPC contract (ADR 0003): the messages and the `Store` service declared in
//! `proto/snailbox/v1/snailbox.proto`, with the client and server code generated from it, and
//! `store_error`, which carries a `StoreError` across as a gRPC status.
//!
//! The build script generates that code at compile time, so building this crate needs `protoc`:
//! the one the `PROTOC` variable names, or else the one on the `PATH`. The `convert` module turns
//! the generated messages into snailbox's core types and back, so the core types carry no prost
//! trait.

pub mod convert;

// The generated server clones its `Arc` the short way, which the workspace lints refuse; the
// code is generated at build time, not edited, so the lint is lifted here.
#[allow(clippy::clone_on_ref_ptr)]
pub mod v1 {
    tonic::include_proto!("snailbox.v1");
}

pub mod store_error;
