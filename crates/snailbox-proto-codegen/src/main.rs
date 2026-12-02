//! Regenerates snailbox-proto's client and server code from `proto/snailbox/v1/snailbox.proto`
//! into its `src/generated/`, which is committed so that building snailbox-proto needs no
//! `protoc`. Running this does: prost-build calls the `protoc` the `PROTOC` variable names, or
//! else the one on the `PATH`. `make proto` runs it.

use std::path::Path;

fn main() -> std::io::Result<()> {
    let proto_crate = Path::new(env!("CARGO_MANIFEST_DIR")).join("../snailbox-proto");
    let include = proto_crate.join("proto");
    tonic_prost_build::configure()
        // tonic's transport runs on tokio, and snailbox-proto stays runtime-agnostic: a caller
        // brings its own channel.
        .build_transport(false)
        // Run outside a build script, so there is no cargo to read rerun directives.
        .emit_rerun_if_changed(false)
        .out_dir(proto_crate.join("src/generated"))
        .compile_protos(&[include.join("snailbox/v1/snailbox.proto")], &[include])
}
