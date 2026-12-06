//! The Store location a command runs against, read from the environment.

use std::ffi::OsString;
use std::path::PathBuf;

/// Why no Store location could be chosen from the environment. A variant's message is what the
/// command prints after `snailbox: `.
#[derive(Debug, thiserror::Error)]
pub enum StoreLocationError {
    /// None of the variables `store_location` looks in is set.
    #[error("cannot find the Store folder: SNAILBOX_STORE, XDG_DATA_HOME and HOME are unset")]
    NoFolder,
}

/// Where the Store is: a folder on this machine, or the address of the server that keeps it.
#[derive(Debug, PartialEq, Eq)]
pub enum StoreLocation {
    Folder(PathBuf),
    Address(String),
}

/// The Store location: the address or folder path `SNAILBOX_STORE` holds when set, else the folder
/// `$XDG_DATA_HOME/snailbox` when that is set, else `~/.local/share/snailbox` when `HOME` is set,
/// else [`StoreLocationError::NoFolder`]. An empty variable counts as unset, as the XDG Base
/// Directory specification has it, so `HOME` must be set and non-empty for the last fallback. A
/// `SNAILBOX_STORE` value starting with `http://` or `https://` is an address; any other value is
/// a folder path, so `./https:/x` names a folder. A value that is not UTF-8 is a folder path.
pub fn store_location() -> Result<StoreLocation, StoreLocationError> {
    if let Some(store) = non_empty_var("SNAILBOX_STORE") {
        return Ok(match store.to_str() {
            Some(text) if text.starts_with("http://") || text.starts_with("https://") => {
                StoreLocation::Address(text.to_owned())
            }
            _ => StoreLocation::Folder(PathBuf::from(store)),
        });
    }
    if let Some(data_home) = non_empty_var("XDG_DATA_HOME") {
        return Ok(StoreLocation::Folder(
            PathBuf::from(data_home).join("snailbox"),
        ));
    }
    let home = non_empty_var("HOME").ok_or(StoreLocationError::NoFolder)?;
    Ok(StoreLocation::Folder(
        PathBuf::from(home).join(".local/share/snailbox"),
    ))
}

fn non_empty_var(name: &str) -> Option<OsString> {
    std::env::var_os(name).filter(|value| !value.is_empty())
}
