//! Regenerates snailbox-proto's client and server code from `proto/snailbox/v1/snailbox.proto`
//! into its `src/generated/`, which is committed so that building snailbox-proto needs no
//! `protoc`. Running this does: prost-build calls the `protoc` the `PROTOC` variable names, or
//! else the one on the `PATH`. `make proto` runs it.
//!
//! With `--check` it writes nothing to `src/generated/`: it generates into the workspace's
//! `.tmp/` and exits non-zero, naming the files, when the committed code differs from what the
//! `.proto` generates, and 2 on a usage error. `make proto-check` runs it. `make check` runs the
//! same comparison through this crate's tests only where `PROTOC_VERSION` is set, as the CI
//! workflow sets it beside the pinned `protoc` it installs. With it unset those tests skip where
//! the `CI` variable is unset, so a machine without `protoc` passes, and fail where `CI` is set
//! (GitHub Actions sets it), so the workflow cannot skip them. The variable is only a switch: with it set, whichever `protoc`
//! is found generates, and a different version than the one named may report stale code.

use std::process::ExitCode;

use snailbox_proto_codegen::{check, committed_dir, generate, scratch_dir, CodegenError};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        [] => report(generate(&committed_dir())),
        ["--check"] => {
            let scratch = scratch_dir(&format!("proto-check-{}", std::process::id()));
            let (code, message) = check_outcome(check(&committed_dir(), &scratch, generate));
            if let Some(message) = message {
                eprintln!("{message}");
            }
            ExitCode::from(code)
        }
        _ => {
            eprintln!("usage: snailbox-proto-codegen [--check]");
            ExitCode::from(2)
        }
    }
}

fn failure_line(e: &CodegenError) -> String {
    format!("snailbox-proto-codegen: {e}")
}

fn report(result: Result<(), CodegenError>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{}", failure_line(&e));
            ExitCode::FAILURE
        }
    }
}

/// The exit code and the line for stderr (none when the code is current) that `--check` ends
/// with, given what [`check`] returned.
fn check_outcome(result: Result<Vec<String>, CodegenError>) -> (u8, Option<String>) {
    match result {
        Ok(stale) if stale.is_empty() => (0, None),
        Ok(stale) => (
            1,
            Some(format!(
                "generated code is stale: {}; run `make proto` and commit the result",
                stale.join(", ")
            )),
        ),
        Err(e) => (1, Some(failure_line(&e))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_current_check_exits_zero_silently() {
        assert_eq!(check_outcome(Ok(vec![])), (0, None));
    }

    #[test]
    fn a_stale_check_exits_one_naming_the_files_and_the_fix() {
        let (code, message) = check_outcome(Ok(vec!["a.rs".into(), "b.rs".into()]));
        assert_eq!(code, 1);
        assert_eq!(
            message.as_deref(),
            Some("generated code is stale: a.rs, b.rs; run `make proto` and commit the result")
        );
    }

    #[test]
    fn a_failed_check_exits_one_with_the_error() {
        let err = CodegenError::Generate(std::io::Error::other("no protoc"));
        let (code, message) = check_outcome(Err(err));
        assert_eq!(code, 1);
        assert_eq!(
            message.as_deref(),
            Some("snailbox-proto-codegen: generating the code failed: no protoc")
        );
    }
}
