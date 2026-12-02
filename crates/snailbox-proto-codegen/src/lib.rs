//! Generates snailbox-proto's client and server code from its `.proto`, and checks that the
//! committed copy of that code is current.
//!
//! Generating needs `protoc`: prost-build calls the one the `PROTOC` variable names, or else the
//! one on the `PATH`. Comparing two directories needs nothing, so [`stale_files`] and [`check`]
//! take the generator as an argument and are tested with a fake one on a machine without `protoc`.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// The snailbox-proto crate's directory.
#[must_use]
pub fn proto_crate() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../snailbox-proto")
}

/// The directory holding the committed generated code.
#[must_use]
pub fn committed_dir() -> PathBuf {
    proto_crate().join("src/generated")
}

/// The scratch directory a check generates into: under the workspace's gitignored `.tmp/`, so no
/// untracked file is left in the tree. A fresh subdirectory name keeps concurrent runs apart.
#[must_use]
pub fn scratch_dir(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../.tmp")
        .join(name)
}

/// Runs the code generator over the crate's `.proto` into `out_dir`. Needs `protoc`.
///
/// # Errors
/// When `protoc` is missing or the `.proto` does not compile, or `out_dir` cannot be written.
pub fn generate(out_dir: &Path) -> io::Result<()> {
    let include = proto_crate().join("proto");
    fs::create_dir_all(out_dir)?;
    tonic_prost_build::configure()
        // Run outside a build script, so there is no cargo to read rerun directives.
        .emit_rerun_if_changed(false)
        .out_dir(out_dir)
        .compile_protos(&[include.join("snailbox/v1/snailbox.proto")], &[include])
}

/// The names of the files that differ between `committed` and `fresh`: a file in one directory
/// only, or in both with different bytes. Sorted; empty when the directories match.
///
/// # Errors
/// When either directory cannot be read.
pub fn stale_files(committed: &Path, fresh: &Path) -> io::Result<Vec<String>> {
    let names = |dir: &Path| -> io::Result<BTreeSet<String>> {
        fs::read_dir(dir)?
            .map(|entry| entry.map(|e| e.file_name().to_string_lossy().into_owned()))
            .collect()
    };
    let (old, new) = (names(committed)?, names(fresh)?);
    let mut differing = Vec::new();
    for name in old.union(&new) {
        let same = old.contains(name)
            && new.contains(name)
            && fs::read(committed.join(name))? == fs::read(fresh.join(name))?;
        if !same {
            differing.push(name.clone());
        }
    }
    Ok(differing)
}

/// Generates into `scratch` with `generator`, compares with `committed`, and returns the names of
/// the files that are stale (empty when the committed code is current). `scratch` is emptied
/// first and removed after.
///
/// # Errors
/// When the generator fails or a directory cannot be read or written.
pub fn check(
    committed: &Path,
    scratch: &Path,
    generator: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<Vec<String>> {
    if scratch.exists() {
        fs::remove_dir_all(scratch)?;
    }
    let result = generator(scratch).and_then(|()| stale_files(committed, scratch));
    let _ = fs::remove_dir_all(scratch);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A directory holding `files`, removed when dropped, under the workspace's `.tmp/`.
    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str, files: &[(&str, &str)]) -> Self {
            let path = scratch_dir(&format!("{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            for (file, content) in files {
                fs::write(path.join(file), content).unwrap();
            }
            Self(path)
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// A generator that writes `files` into the directory it is given.
    fn writes<'a>(files: &'a [(&'a str, &'a str)]) -> impl FnOnce(&Path) -> io::Result<()> + 'a {
        move |out| {
            fs::create_dir_all(out)?;
            for (file, content) in files {
                fs::write(out.join(file), content)?;
            }
            Ok(())
        }
    }

    #[test]
    fn current_committed_code_is_not_stale() {
        let committed = Dir::new("current", &[("a.rs", "one")]);
        let scratch = scratch_dir(&format!("current-scratch-{}", std::process::id()));
        let stale = check(&committed.0, &scratch, writes(&[("a.rs", "one")])).unwrap();
        assert!(stale.is_empty(), "{stale:?}");
        assert!(
            !scratch.exists(),
            "the check leaves its scratch directory behind"
        );
    }

    #[test]
    fn changed_content_is_stale() {
        let committed = Dir::new("changed", &[("a.rs", "one")]);
        let scratch = scratch_dir(&format!("changed-scratch-{}", std::process::id()));
        let stale = check(&committed.0, &scratch, writes(&[("a.rs", "two")])).unwrap();
        assert_eq!(stale, ["a.rs"]);
    }

    #[test]
    fn a_file_in_only_one_directory_is_stale() {
        let committed = Dir::new("extra", &[("a.rs", "one"), ("old.rs", "x")]);
        let scratch = scratch_dir(&format!("extra-scratch-{}", std::process::id()));
        let stale = check(
            &committed.0,
            &scratch,
            writes(&[("a.rs", "one"), ("new.rs", "y")]),
        )
        .unwrap();
        assert_eq!(stale, ["new.rs", "old.rs"]);
    }

    #[test]
    fn a_failing_generator_is_an_error_and_leaves_no_scratch() {
        let committed = Dir::new("failing", &[("a.rs", "one")]);
        let scratch = scratch_dir(&format!("failing-scratch-{}", std::process::id()));
        let err = check(&committed.0, &scratch, |out| {
            fs::create_dir_all(out)?;
            Err(io::Error::other("no protoc"))
        });
        assert!(err.is_err());
        assert!(!scratch.exists());
    }
}
