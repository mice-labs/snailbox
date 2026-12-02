//! Generates the snailbox.v1 client and server code from `proto/snailbox/v1/snailbox.proto` into
//! Cargo's `OUT_DIR`, where `src/lib.rs` includes it. This needs `protoc`: prost-build calls the
//! one the `PROTOC` variable names, or else the one on the `PATH`, and the build fails without
//! one. Cargo reruns this when the `.proto` or this file changes, not when `PROTOC` changes: after
//! pointing `PROTOC` at another protoc, `cargo clean -p snailbox-proto` forces a regeneration.

const PROTO: &str = "proto/snailbox/v1/snailbox.proto";

fn main() -> std::io::Result<()> {
    // tonic-prost-build 0.14 prints no rerun directive of its own, and without one Cargo reruns
    // this on any change in the crate; with this one it reruns on a `.proto` or build.rs change.
    println!("cargo::rerun-if-changed={PROTO}");
    tonic_prost_build::configure().compile_protos(&[PROTO], &["proto"])
}
