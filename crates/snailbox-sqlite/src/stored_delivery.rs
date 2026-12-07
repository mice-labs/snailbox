//! A deliveries row written at the database, shared by the crate's unit tests and by any
//! integration test that includes this file through `#[path]`.

use rusqlite::Connection;

/// Inserts an Unread Delivery to `name` for the messages row with `seq`, at `position`, changed
/// at `state_changed_at`. The only test insert of a deliveries row. A column the Store's schema
/// adds reaches the tests without an edit here only when it is nullable or has a default; a NOT
/// NULL column without a default fails every insert until it is added to the statement below.
pub fn insert_unread_delivery(
    connection: &Connection,
    seq: i64,
    position: i64,
    name: &str,
    state_changed_at: &str,
) -> rusqlite::Result<usize> {
    connection.execute(
        "INSERT INTO deliveries (seq, position, name, state, state_changed_at)
         VALUES (?1, ?2, ?3, 'unread', ?4)",
        rusqlite::params![seq, position, name, state_changed_at],
    )
}
