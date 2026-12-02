//! Regenerates snailbox-proto's client and server code from `proto/snailbox/v1/snailbox.proto`
//! into its `src/generated/`, which is committed so that building snailbox-proto needs no
//! `protoc`. Running this does: prost-build calls the `protoc` the `PROTOC` variable names, or
//! else the one on the `PATH`. `make proto` runs it.
//!
//! With `--check` it writes nothing to `src/generated/`: it generates into the workspace's
//! `.tmp/` and exits non-zero, naming the files, when the committed code differs from what the
//! `.proto` generates, and 2 on a usage error. `make proto-check` runs it. `make check` runs the
//! same comparison through this crate's tests only where `PROTOC_VERSION` is set, as the CI
//! workflow sets it beside the pinned `protoc` it installs; with it unset those tests skip, so a
//! machine without `protoc` passes.

use std::process::ExitCode;

use snailbox_proto_codegen::{check, committed_dir, generate, scratch_dir, CodegenError};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => report(generate(&committed_dir())),
        ["--check"] => {
            let scratch = scratch_dir(&format!("proto-check-{}", std::process::id()));
            match check(&committed_dir(), &scratch, generate) {
                Ok(stale) if stale.is_empty() => ExitCode::SUCCESS,
                Ok(stale) => {
                    eprintln!(
                        "generated code is stale: {}; run `make proto` and commit the result",
                        stale.join(", ")
                    );
                    ExitCode::FAILURE
                }
                Err(e) => report(Err(e)),
            }
        }
        _ => {
            eprintln!("usage: snailbox-proto-codegen [--check]");
            ExitCode::from(2)
        }
    }
}

fn report(result: Result<(), CodegenError>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("snailbox-proto-codegen: {e}");
            ExitCode::FAILURE
        }
    }
}
