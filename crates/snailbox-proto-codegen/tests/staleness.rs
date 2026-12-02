//! The staleness check against the real generator and the real committed code. The tests that
//! generate need a pinned `protoc`, so each runs only where `PROTOC_VERSION` is set (the CI
//! workflow sets it beside the `protoc` it installs and points `PROTOC` at); with it unset each
//! prints a note and passes, so `make check` works on a machine with no `protoc` or an unpinned
//! one. The variable is only a switch: the tests do not check that the `protoc` found is the
//! version it names, so with it set, a different version may report stale code. With it set, a missing or failing `protoc` fails the test: `PROTOC` names the binary,
//! else the `PATH` is searched. The usage-error test and the comparison of a directory with itself
//! need no `protoc` and always run. The comparison logic is tested with a fake generator in the
//! crate's unit tests.

use std::fs;
use std::process::Command;

use snailbox_proto_codegen::{check, committed_dir, generate, scratch_dir, stale_files};

fn pinned_protoc_is_set() -> bool {
    let set = std::env::var_os("PROTOC_VERSION").is_some();
    if !set {
        eprintln!("skipped: PROTOC_VERSION is not set, so no pinned protoc is expected");
    }
    set
}

fn codegen() -> Command {
    Command::new(env!("CARGO_BIN_EXE_snailbox-proto-codegen"))
}

#[test]
fn the_committed_generated_code_matches_the_proto() {
    if !pinned_protoc_is_set() {
        return;
    }
    let scratch = scratch_dir(&format!("staleness-current-{}", std::process::id()));
    let stale = check(&committed_dir(), &scratch, generate).unwrap();
    assert!(
        stale.is_empty(),
        "stale generated code: {stale:?}; run `make proto` with the protoc of PROTOC_VERSION and commit the result"
    );
}

#[test]
fn a_committed_copy_that_differs_from_the_proto_is_reported_stale() {
    if !pinned_protoc_is_set() {
        return;
    }
    let pid = std::process::id();
    let edited = scratch_dir(&format!("staleness-edited-{pid}"));
    let _ = fs::remove_dir_all(&edited);
    fs::create_dir_all(&edited).unwrap();
    for entry in fs::read_dir(committed_dir()).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), edited.join(entry.file_name())).unwrap();
    }
    let file = edited.join("snailbox.v1.rs");
    let mut text = fs::read_to_string(&file).unwrap();
    text.push_str("// hand edit\n");
    fs::write(&file, text).unwrap();

    let scratch = scratch_dir(&format!("staleness-edited-scratch-{pid}"));
    let result = check(&edited, &scratch, generate);
    let _ = fs::remove_dir_all(&edited);
    assert_eq!(result.unwrap(), ["snailbox.v1.rs"]);
}

#[test]
fn check_flag_exits_zero_when_the_committed_code_is_current() {
    if !pinned_protoc_is_set() {
        return;
    }
    let output = codegen().arg("--check").output().unwrap();
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn an_unknown_argument_is_a_usage_error() {
    let output = codegen().arg("--bogus").output().unwrap();
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        String::from_utf8_lossy(&output.stderr),
        "usage: snailbox-proto-codegen [--check]\n"
    );
}

#[test]
fn comparing_a_directory_with_itself_finds_nothing() {
    assert!(stale_files(&committed_dir(), &committed_dir())
        .unwrap()
        .is_empty());
}
