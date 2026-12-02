//! Generates snailbox-proto's client and server code from its `.proto`, and checks that the
//! committed copy of that code is current.
//!
//! Generating needs `protoc`: prost-build calls the one the `PROTOC` variable names, or else the
//! one on the `PATH`. Comparing two directories needs nothing, so [`check`] takes the generator as
//! an argument and is tested with a fake one on a machine without `protoc`.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use thiserror::Error;

/// Why generating or comparing failed.
#[derive(Debug, Error)]
pub enum CodegenError {
    /// The code generator failed: `protoc` is missing, the `.proto` does not compile, or the
    /// output directory cannot be written.
    #[error("generating the code failed: {0}")]
    Generate(#[source] io::Error),
    /// A directory being compared, or a file in it, could not be read.
    #[error("reading {} failed: {source}", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    /// A leftover scratch directory could not be removed before generating into it.
    #[error("emptying the scratch directory {} failed: {source}", path.display())]
    Scratch {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

impl CodegenError {
    fn read(path: &Path) -> impl FnOnce(io::Error) -> Self + '_ {
        move |source| Self::Read {
            path: path.to_path_buf(),
            source,
        }
    }
}

fn proto_crate() -> PathBuf {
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
/// [`CodegenError::Generate`] when `protoc` is missing or the `.proto` does not compile, or
/// `out_dir` cannot be written.
pub fn generate(out_dir: &Path) -> Result<(), CodegenError> {
    let include = proto_crate().join("proto");
    fs::create_dir_all(out_dir).map_err(CodegenError::Generate)?;
    tonic_prost_build::configure()
        // Run outside a build script, so there is no cargo to read rerun directives.
        .emit_rerun_if_changed(false)
        .out_dir(out_dir)
        .compile_protos(&[include.join("snailbox/v1/snailbox.proto")], &[include])
        .map_err(CodegenError::Generate)
}

fn file_names(dir: &Path) -> Result<BTreeSet<String>, CodegenError> {
    fs::read_dir(dir)
        .and_then(|entries| {
            entries
                .map(|entry| entry.map(|e| e.file_name().to_string_lossy().into_owned()))
                .collect()
        })
        .map_err(CodegenError::read(dir))
}

fn read_file(dir: &Path, name: &str) -> Result<Vec<u8>, CodegenError> {
    let path = dir.join(name);
    fs::read(&path).map_err(CodegenError::read(&path))
}

/// The names of the files that differ between `committed` and `fresh`: a file in one directory
/// only, or in both with different bytes. Sorted; empty when the directories match.
///
/// # Errors
/// [`CodegenError::Read`] when either directory or a file in it cannot be read.
pub fn stale_files(committed: &Path, fresh: &Path) -> Result<Vec<String>, CodegenError> {
    let (old, new) = (file_names(committed)?, file_names(fresh)?);
    let mut differing = Vec::new();
    for name in old.union(&new) {
        let same = old.contains(name)
            && new.contains(name)
            && read_file(committed, name)? == read_file(fresh, name)?;
        if !same {
            differing.push(name.clone());
        }
    }
    Ok(differing)
}

/// Generates into `scratch` with `generator`, compares with `committed`, and returns the names of
/// the files that are stale (empty when the committed code is current). `scratch` is emptied
/// first and removed after; a failure to remove it after is ignored, since the result is already
/// known and the next run empties it again.
///
/// # Errors
/// [`CodegenError::Scratch`] when a leftover `scratch` cannot be emptied,
/// [`CodegenError::Generate`] when the generator fails, [`CodegenError::Read`] when a directory
/// cannot be read.
pub fn check(
    committed: &Path,
    scratch: &Path,
    generator: impl FnOnce(&Path) -> Result<(), CodegenError>,
) -> Result<Vec<String>, CodegenError> {
    if scratch.exists() {
        fs::remove_dir_all(scratch).map_err(|source| CodegenError::Scratch {
            path: scratch.to_path_buf(),
            source,
        })?;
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
    fn writes<'a>(
        files: &'a [(&'a str, &'a str)],
    ) -> impl FnOnce(&Path) -> Result<(), CodegenError> + 'a {
        move |out| {
            fs::create_dir_all(out).unwrap();
            for (file, content) in files {
                fs::write(out.join(file), content).unwrap();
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
            fs::create_dir_all(out).unwrap();
            Err(CodegenError::Generate(io::Error::other("no protoc")))
        })
        .unwrap_err();
        assert!(
            matches!(&err, CodegenError::Generate(e) if e.to_string() == "no protoc"),
            "{err:?}"
        );
        assert!(!scratch.exists());
    }

    #[test]
    fn a_scratch_path_that_cannot_be_emptied_is_a_scratch_error_naming_it() {
        let committed = Dir::new("unemptiable", &[("a.rs", "one")]);
        let scratch = scratch_dir(&format!("unemptiable-scratch-{}", std::process::id()));
        fs::write(&scratch, "a file, not a directory").unwrap();
        let err = check(&committed.0, &scratch, writes(&[("a.rs", "one")])).unwrap_err();
        let _ = fs::remove_file(&scratch);
        assert!(
            matches!(&err, CodegenError::Scratch { path, .. } if *path == scratch),
            "{err:?}"
        );
    }

    #[test]
    fn an_unreadable_committed_directory_is_a_read_error_naming_it() {
        let missing = scratch_dir(&format!("missing-{}", std::process::id()));
        let scratch = scratch_dir(&format!("missing-scratch-{}", std::process::id()));
        let err = check(&missing, &scratch, writes(&[("a.rs", "one")])).unwrap_err();
        assert!(
            matches!(&err, CodegenError::Read { path, .. } if *path == missing),
            "{err:?}"
        );
    }
}
