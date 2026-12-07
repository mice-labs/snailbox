//! The snailbox Store kept in a SQLite database file, and the folder on this machine that holds
//! it.

mod location;
mod store;
#[cfg(test)]
mod stored_delivery;
#[cfg(test)]
mod stored_message;
#[cfg(test)]
mod test_folder;

pub use location::LocationError;
pub use store::{SqliteStore, SqliteStoreError, DATABASE_FILE_NAME};
