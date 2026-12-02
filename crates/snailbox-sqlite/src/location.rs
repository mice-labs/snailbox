//! Making the Store folder and its database file on first use.

use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

type Result<T, E = LocationError> = std::result::Result<T, E>;

/// How making the Store folder or its database file failed. A variant's message
/// leaves out its cause, which is its `source`.
#[derive(Debug, thiserror::Error)]
pub enum LocationError {
    /// The folder `path` could not be created.
    #[error("cannot create {}", path.display())]
    CreateFolder {
        path: PathBuf,
        source: std::io::Error,
    },
    /// The file `path` could not be opened or created.
    #[error("cannot open or create {}", path.display())]
    OpenFile {
        path: PathBuf,
        source: std::io::Error,
    },
}

/// Creates `folder` if it is missing, readable and writable by its owner only. Missing
/// parents get the default permissions, since they are shared folders such as
/// `~/.local/share`; an existing folder keeps whatever permissions it has.
pub fn ensure_folder(folder: &Path) -> Result<()> {
    if let Some(parent) = folder.parent() {
        std::fs::create_dir_all(parent).map_err(|source| LocationError::CreateFolder {
            path: parent.to_path_buf(),
            source,
        })?;
    }
    match std::fs::DirBuilder::new().mode(0o700).create(folder) {
        Err(source) if source.kind() != std::io::ErrorKind::AlreadyExists => {
            Err(LocationError::CreateFolder {
                path: folder.to_path_buf(),
                source,
            })
        }
        _ => Ok(()),
    }
}

/// Creates the empty file `path` if it is missing, readable and writable by its owner only
/// whatever the folder's mode (subject to the process umask, which can only remove more bits);
/// an existing file is left as it is, content and permissions. Made before SQLite opens the path
/// so that SQLite, which would create it 644 under the common umask 022 (the umask removes
/// bits from SQLite's 666 default), finds it already there.
pub fn ensure_private_file(path: &Path) -> Result<()> {
    std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .open(path)
        .map(drop)
        .map_err(|source| LocationError::OpenFile {
            path: path.to_path_buf(),
            source,
        })
}
