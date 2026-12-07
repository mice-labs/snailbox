//! A messages row written by hand at the database, shared by the crate's unit tests and, through
//! `#[path]`, its integration tests.

use rusqlite::Connection;

/// A messages row as the tests write it by hand; its `insert` is the only hand-written insert of
/// a messages row. A column the Store's schema adds reaches the tests without an edit here only
/// when it is nullable or has a default; a NOT NULL column without a default fails every insert
/// until it is added to the row and the statement below.
pub struct StoredMessage<'a> {
    pub id: &'a str,
    pub idempotency_key: &'a str,
    pub sender: &'a str,
    pub subject: &'a str,
    pub body: Option<&'a str>,
    pub created_at: &'a str,
    pub parent: Option<&'a str>,
}

impl<'a> StoredMessage<'a> {
    /// A parentless Message from alice with no body, created at `2026-11-26T01:02:03Z`. Its
    /// idempotency key is `k1` and its fingerprint is 32 zero bytes, so two rows built from it
    /// differ only in what the caller overrides.
    pub fn root(id: &'a str) -> Self {
        Self {
            id,
            idempotency_key: "k1",
            sender: "alice",
            subject: "root",
            body: None,
            created_at: "2026-11-26T01:02:03Z",
            parent: None,
        }
    }

    /// A Message from bob with no body, replying to `parent`, with idempotency key `k2`; the
    /// rest as `root` has it.
    pub fn reply(id: &'a str, parent: &'a str) -> Self {
        Self {
            idempotency_key: "k2",
            sender: "bob",
            subject: "reply",
            parent: Some(parent),
            ..Self::root(id)
        }
    }

    pub fn insert(&self, connection: &Connection) -> rusqlite::Result<usize> {
        connection.execute(
            "INSERT INTO messages
                 (id, idempotency_key, fingerprint, sender, subject, body, created_at, parent)
             VALUES (?1, ?2, zeroblob(32), ?3, ?4, ?5, ?6, ?7)",
            rusqlite::params![
                self.id,
                self.idempotency_key,
                self.sender,
                self.subject,
                self.body,
                self.created_at,
                self.parent
            ],
        )
    }
}
