//! What a snailbox Store keeps and returns, independent of where it keeps them: the Message and
//! its values, the listings `list` and `inbox list` return, and the `Store` trait every Store
//! implements.

pub mod listing;
pub mod message;
pub mod store;
#[cfg(feature = "store-behaviour")]
pub mod store_behaviour;
