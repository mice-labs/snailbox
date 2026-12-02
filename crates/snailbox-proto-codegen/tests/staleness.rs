//! The staleness check against the real generator and the real committed code. These need
//! `protoc` (the `PROTOC` variable, else the `PATH`); without it each test prints a note and
//! passes, so `make check` works on a machine with no `protoc`. CI installs one, so there they
//! run. The logic of the comparison is tested without `protoc` in the crate's unit tests.

use std::fs;
use std::path::Path;
use std::process::Command;

use snailbox_proto_codegen::{check, committed_dir, generate, scratch_dir, stale_files};

fn have_protoc() -> bool {
    let protoc = std::env::var_os("PROTOC").unwrap_or_else(|| "protoc".into());
    let found = Command::new(protoc).arg("--version").output().is_ok();
    if !found {
        eprintln!("skipped: no protoc (set PROTOC or put one on the PATH)");
    }
    found
}

#[test]
fn the_committed_generated_code_matches_the_proto() {
    if !have_protoc() {
        return;
    }
    let scratch = scratch_dir(&format!("staleness-current-{}", std::process::id()));
    let stale = check(&committed_dir(), &scratch, generate).unwrap();
    assert!(
        stale.is_empty(),
        "stale generated code: {stale:?}; run `make proto` and commit the result"
    );
}

#[test]
fn a_committed_copy_that_differs_from_the_proto_is_reported_stale() {
    if !have_protoc() {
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
    remove(&edited);
    assert_eq!(result.unwrap(), ["snailbox.v1.rs"]);
}

#[test]
fn comparing_a_directory_with_itself_finds_nothing() {
    assert!(stale_files(&committed_dir(), &committed_dir())
        .unwrap()
        .is_empty());
}

fn remove(dir: &Path) {
    let _ = fs::remove_dir_all(dir);
}
