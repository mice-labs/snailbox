//! The snailbox Store kept in a SQLite database file, and the folder on this machine that holds
//! it.

pub mod location;
mod store;

pub use store::{IdArgument, ListFilter, Store, StoreError};
