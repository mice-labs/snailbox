//! The Store location a command runs against, read from the environment.

use std::ffi::OsString;
use std::path::PathBuf;

/// Why no Store folder could be chosen from the environment. A variant's message is what the
/// command prints after `snailbox: `.
#[derive(Debug, thiserror::Error)]
pub enum StoreLocationError {
    /// None of the variables `store_folder` looks in is set.
    #[error("cannot find the Store folder: SNAILBOX_STORE, XDG_DATA_HOME and HOME are unset")]
    NoFolder,
    /// `SNAILBOX_STORE` holds an `http://` or `https://` address, which no Store is reached by
    /// yet.
    #[error(
        "a server address is not yet supported: SNAILBOX_STORE is {}; give a folder path",
        address.to_string_lossy()
    )]
    AddressNotSupported { address: OsString },
}

/// The Store folder: the path `SNAILBOX_STORE` holds when set, else `$XDG_DATA_HOME/snailbox`
/// when that is set, else `~/.local/share/snailbox` when `HOME` is set, else
/// [`StoreLocationError::NoFolder`]. An empty variable counts as unset, as the XDG Base Directory
/// specification has it, so `HOME` must be set and non-empty for the last fallback. A `SNAILBOX_STORE` value starting with `http://` or
/// `https://` is an address and is refused; any other value is a folder path, so `./https:/x`
/// names a folder.
pub fn store_folder() -> Result<PathBuf, StoreLocationError> {
    if let Some(store) = non_empty_var("SNAILBOX_STORE") {
        let text = store.to_string_lossy();
        if text.starts_with("http://") || text.starts_with("https://") {
            return Err(StoreLocationError::AddressNotSupported { address: store });
        }
        return Ok(PathBuf::from(store));
    }
    if let Some(data_home) = non_empty_var("XDG_DATA_HOME") {
        return Ok(PathBuf::from(data_home).join("snailbox"));
    }
    let home = non_empty_var("HOME").ok_or(StoreLocationError::NoFolder)?;
    Ok(PathBuf::from(home).join(".local/share/snailbox"))
}

fn non_empty_var(name: &str) -> Option<OsString> {
    std::env::var_os(name).filter(|value| !value.is_empty())
}
