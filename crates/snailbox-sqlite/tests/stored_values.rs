//! The Store reading a database file written by hand, through the `Store` trait: a file holding
//! the Store's tables without their indexes still opens, lists and shows a Message's body and
//! parent, and gains the indexes on that open (a new Store has them too); and a stored creation
//! time that is not an RFC 3339 time, one with no offset included, fails `show` and `list` as
//! `StoreError::Unavailable`; a stored id that is not a Message id fails `show`, `create` with
//! that prefix as the parent and `list` after it, as a stored parent that is not one fails
//! `show`; a blank stored Receiver name fails `show`, `list` and `inbox_list`; a stored Delivery
//! state or state change time that is malformed fails `show` and `inbox_list`; a BLOB in a text
//! column fails `show` naming the column and the storage class found; and a messages table
//! missing a column the read needs fails `show` saying the Store cannot be read. Each failure's
//! text, the cause and what it says of the stored value, is asserted as the chain `reported`
//! joins with `: `; the command line prints that text after `snailbox: ` only while its `main`
//! joins the chain the same way.
//! These tests write the file with rusqlite, since the Store never writes an index-less file, a
//! malformed value, a blank Receiver name or a table missing a column; the index names are read
//! from the file because only the file shows them.

#[path = "../src/test_folder.rs"]
mod test_folder;

use std::path::Path;

use chrono::{DateTime, Utc};
use rusqlite::Connection;
use snailbox::idempotency_key::IdempotencyKey;
use snailbox::listing::Limit;
use snailbox::message::{IdPrefix, ListedMessage, Name, NewMessage};
use snailbox::store::{ListFilter, Store, StoreError};
use snailbox_sqlite::SqliteStore;
use test_folder::TempFolder;

const DATABASE_FILE: &str = "store.sqlite3";

// The Store's tables with none of the indexes on messages.parent, messages.sender and
// deliveries.name, a Store `SqliteStore::open` never writes, so the tests write it by hand.
const SCHEMA_WITHOUT_INDEXES: &str = "
    CREATE TABLE messages (
        seq             INTEGER PRIMARY KEY AUTOINCREMENT,
        id              TEXT NOT NULL UNIQUE COLLATE NOCASE,
        idempotency_key TEXT NOT NULL UNIQUE,
        fingerprint     BLOB NOT NULL,
        sender          TEXT NOT NULL,
        subject         TEXT NOT NULL,
        body            TEXT,
        created_at      TEXT NOT NULL,
        parent          TEXT REFERENCES messages (id)
    );
    CREATE TABLE deliveries (
        seq              INTEGER NOT NULL REFERENCES messages (seq),
        position         INTEGER NOT NULL,
        name             TEXT NOT NULL,
        state            TEXT NOT NULL,
        state_changed_at TEXT NOT NULL,
        PRIMARY KEY (seq, position),
        UNIQUE (seq, name)
    );
";

const ROOT_ID: &str = "11111111-1111-4111-8111-111111111111";
const REPLY_ID: &str = "22222222-2222-4222-8222-222222222222";

/// The time each Delivery `folder_without_indexes` stores last changed state.
const STATE_CHANGED_AT: &str = "2026-11-26T01:02:03Z";

const EXPECTED_INDEXES: [&str; 3] = [
    "deliveries_by_name",
    "messages_by_parent",
    "messages_by_sender",
];

/// A folder holding a database file that `setup` has written to; the Store is not yet opened.
fn folder_written_by(name: &str, setup: impl FnOnce(&Connection)) -> TempFolder {
    let folder = TempFolder::new(name);
    std::fs::create_dir_all(folder.path()).expect("the folder is made");
    setup(&connection(folder.path()));
    folder
}

fn connection(folder: &Path) -> Connection {
    Connection::open(folder.join(DATABASE_FILE)).expect("the database file opens")
}

/// A Store folder with the index-less schema holding a Message and a Reply to it, each with
/// `created_at` as its stored creation time and one Unread Delivery changed at
/// `STATE_CHANGED_AT`.
fn folder_without_indexes(name: &str, created_at: &str) -> TempFolder {
    folder_written_by(name, |connection| {
        connection
            .execute_batch(SCHEMA_WITHOUT_INDEXES)
            .expect("the index-less schema applies");
        connection
            .execute_batch(&format!(
                "INSERT INTO messages
                     (id, idempotency_key, fingerprint, sender, subject, body, created_at, parent)
                 VALUES
                     ('{ROOT_ID}', 'k1', zeroblob(32), 'alice', 'root', NULL, '{created_at}',
                      NULL),
                     ('{REPLY_ID}', 'k2', zeroblob(32), 'bob', 'reply', 'ok', '{created_at}',
                      '{ROOT_ID}');
                 INSERT INTO deliveries (seq, position, name, state, state_changed_at) VALUES
                     (1, 0, 'bob', 'unread', '{STATE_CHANGED_AT}'),
                     (2, 0, 'alice', 'unread', '{STATE_CHANGED_AT}');"
            ))
            .expect("the rows insert");
    })
}

/// `folder_without_indexes` with the root Message's Delivery column `column` set to `stored`.
fn folder_with_root_delivery(name: &str, column: &str, stored: &str) -> TempFolder {
    let folder = folder_without_indexes(name, "2026-11-26T01:02:03Z");
    connection(folder.path())
        .execute(
            &format!("UPDATE deliveries SET {column} = ?1 WHERE seq = 1"),
            [stored],
        )
        .expect("the Delivery updates");
    folder
}

fn open(folder: &TempFolder) -> SqliteStore {
    SqliteStore::open(folder.path()).expect("the Store opens")
}

fn prefix(text: &str) -> IdPrefix {
    text.parse().expect("the text is a prefix")
}

fn name(text: &str) -> Name {
    Name::try_from(text.to_owned()).expect("a valid name")
}

fn unfiltered() -> ListFilter {
    snailbox_store_tests::unfiltered(Limit::default())
}

/// The failure text of `error` as the command line's `main` prints it after `snailbox: `: the
/// cause of the Store being unavailable and then each source beneath it, joined by `: `. This
/// repeats that join, so it follows `main` only for as long as `main` joins the chain this way.
/// Fails the test unless `error` is `StoreError::Unavailable`.
fn reported(error: &StoreError) -> String {
    let StoreError::Unavailable { cause } = error else {
        panic!("the Store refused for another reason: {error}");
    };
    let mut parts = vec![cause.to_string()];
    let mut source = cause.source();
    while let Some(next) = source {
        parts.push(next.to_string());
        source = next.source();
    }
    parts.join(": ")
}

fn index_names(folder: &TempFolder) -> Vec<String> {
    let connection = connection(folder.path());
    let mut statement = connection
        .prepare(
            "SELECT name FROM sqlite_master
             WHERE type = 'index' AND name NOT LIKE 'sqlite_autoindex%' ORDER BY name",
        )
        .expect("the index query prepares");
    let names = statement
        .query_map([], |row| row.get("name"))
        .expect("the index query runs")
        .collect::<rusqlite::Result<Vec<String>>>()
        .expect("each index name reads");
    names
}

#[test]
fn a_store_without_indexes_opens_lists_and_gains_them() {
    let folder = folder_without_indexes("no-indexes-list", "2026-11-26T01:02:03Z");
    assert!(index_names(&folder).is_empty());

    let store = open(&folder);
    let listing = store
        .list(
            Some(&name("alice")),
            &ListFilter {
                from: Some(name("bob")),
                downthread: Some(prefix("1111")),
                ..unfiltered()
            },
        )
        .expect("the Store lists");

    assert_eq!(
        listing.entries,
        [ListedMessage {
            id: REPLY_ID.parse().expect("a Message id"),
            sender: name("bob"),
            per_receiver: vec![name("alice")],
            subject: "reply".parse().expect("the subject is not blank"),
            body: Some("ok".to_owned()),
            parent: Some(ROOT_ID.parse().expect("a Message id")),
            created_at: "2026-11-26T01:02:03Z"
                .parse::<DateTime<Utc>>()
                .expect("an RFC 3339 time"),
        }]
    );
    assert_eq!(index_names(&folder), EXPECTED_INDEXES);
}

#[test]
fn a_store_without_indexes_still_shows_body_and_parent() {
    let folder = folder_without_indexes("no-indexes-show", "2026-11-26T01:02:03Z");

    let shown = open(&folder)
        .show(&prefix(REPLY_ID))
        .expect("the Message is shown");

    assert_eq!(shown.body.as_deref(), Some("ok"));
    assert_eq!(
        shown.parent.map(|parent| parent.to_string()).as_deref(),
        Some(ROOT_ID)
    );
}

#[test]
fn a_new_store_has_the_indexes() {
    let folder = TempFolder::new("new-store-indexes");

    drop(open(&folder));

    assert_eq!(index_names(&folder), EXPECTED_INDEXES);
}

/// Asserts that `show` and `list` each fail on a Store whose creation times are `stored`, with
/// an error quoting it.
fn assert_show_and_list_reject_time(name: &str, stored: &str) {
    let folder = folder_without_indexes(name, stored);
    let store = open(&folder);
    let expected = format!("the Store holds a malformed value: {stored} is not an RFC 3339 time: premature end of input");

    let shown = store.show(&prefix(ROOT_ID)).expect_err("show refuses");
    let listed = store.list(None, &unfiltered()).expect_err("list refuses");

    assert_eq!(reported(&shown), expected, "show");
    assert_eq!(reported(&listed), expected, "list");
}

#[test]
fn a_malformed_creation_time_fails_show_and_list_saying_so() {
    assert_show_and_list_reject_time("malformed-time", "yesterday");
}

#[test]
fn a_creation_time_without_an_offset_is_malformed() {
    assert_show_and_list_reject_time("naive-time", "2026-11-26 01:02:03");
}

/// What a stored id or parent that starts `not-`, which is not a UUID, fails with.
const MALFORMED_ID_ERROR: &str =
    "the Store holds a malformed value: the text is not a Message id: \
     invalid character: found `n` at 0";

#[test]
fn a_malformed_stored_id_fails_show_create_with_it_as_parent_and_list_after_it() {
    let folder = folder_written_by("malformed-id", |connection| {
        connection
            .execute_batch(SCHEMA_WITHOUT_INDEXES)
            .expect("the schema applies");
        connection
            .execute_batch(
                "INSERT INTO messages
                     (id, idempotency_key, fingerprint, sender, subject, body, created_at, parent)
                 VALUES
                     ('not-an-id', 'k1', zeroblob(32), 'alice', 'root', NULL,
                      '2026-11-26T01:02:03Z', NULL);",
            )
            .expect("the row inserts");
    });
    let mut store = open(&folder);
    let reply = NewMessage {
        sender: name("bob"),
        receivers: vec![name("alice")]
            .try_into()
            .expect("one Receiver is named once"),
        subject: "re".parse().expect("the subject is not blank"),
        body: None,
        reply_to: Some(prefix("not")),
    };

    let shown = store.show(&prefix("not")).expect_err("show refuses");
    let created = store
        .create(&IdempotencyKey::random(), &reply)
        .expect_err("create refuses");
    let listed = store
        .list(
            None,
            &ListFilter {
                after: Some(prefix("not")),
                ..unfiltered()
            },
        )
        .expect_err("list refuses");

    for (operation, error) in [("show", shown), ("create", created), ("list", listed)] {
        assert_eq!(reported(&error), MALFORMED_ID_ERROR, "{operation}");
    }
}

#[test]
fn a_malformed_stored_parent_fails_show() {
    let folder = folder_written_by("malformed-parent", |connection| {
        connection
            .execute_batch(SCHEMA_WITHOUT_INDEXES)
            .expect("the schema applies");
        connection
            .execute_batch(&format!(
                "INSERT INTO messages
                     (id, idempotency_key, fingerprint, sender, subject, body, created_at, parent)
                 VALUES
                     ('not-a-parent', 'k1', zeroblob(32), 'alice', 'root', NULL,
                      '2026-11-26T01:02:03Z', NULL),
                     ('{REPLY_ID}', 'k2', zeroblob(32), 'bob', 'reply', NULL,
                      '2026-11-26T01:02:03Z', 'not-a-parent');"
            ))
            .expect("the rows insert");
    });

    let error = open(&folder)
        .show(&prefix(REPLY_ID))
        .expect_err("show refuses");

    assert_eq!(reported(&error), MALFORMED_ID_ERROR);
}

#[test]
fn a_blank_stored_receiver_name_fails_show_and_list_saying_so() {
    let folder = folder_with_root_delivery("blank-receiver", "name", "");
    let store = open(&folder);

    let shown = store.show(&prefix(ROOT_ID)).expect_err("show refuses");
    let listed = store.list(None, &unfiltered()).expect_err("list refuses");

    assert_eq!(
        reported(&shown),
        format!(
            r#"the Store holds a malformed value: [{{"name":"","state":"unread","state_changed_at":"{STATE_CHANGED_AT}"}}]: the name is blank; give a name at line 1 column 11"#
        )
    );
    assert_eq!(
        reported(&listed),
        r#"the Store holds a malformed value: [""]: the name is blank; give a name at line 1 column 4"#
    );
}

#[test]
fn a_blank_stored_receiver_name_fails_inbox_list_saying_so() {
    let folder = folder_without_indexes("blank-inbox-receiver", "2026-11-26T01:02:03Z");
    connection(folder.path())
        .execute(
            "INSERT INTO deliveries (seq, position, name, state, state_changed_at)
             VALUES (1, 1, '', 'unread', ?1)",
            [STATE_CHANGED_AT],
        )
        .expect("the blank-named Delivery inserts");

    let error = open(&folder)
        .inbox_list(&name("bob"), &[], &unfiltered())
        .expect_err("inbox_list refuses");

    assert_eq!(
        reported(&error),
        r#"the Store holds a malformed value: ["bob",""]: the name is blank; give a name at line 1 column 10"#
    );
}

#[test]
fn a_stored_delivery_state_that_is_not_one_fails_show_saying_so() {
    let folder = folder_with_root_delivery("malformed-state-show", "state", "seen");

    let error = open(&folder)
        .show(&prefix(ROOT_ID))
        .expect_err("show refuses");

    assert_eq!(
        reported(&error),
        format!(
            r#"the Store holds a malformed value: [{{"name":"bob","state":"seen","state_changed_at":"{STATE_CHANGED_AT}"}}]: seen is not a Delivery state at line 1 column 29"#
        )
    );
}

#[test]
fn a_stored_delivery_state_that_is_not_one_fails_inbox_list_saying_so() {
    let folder = folder_with_root_delivery("malformed-state-inbox", "state", "seen");

    let error = open(&folder)
        .inbox_list(&name("bob"), &[], &unfiltered())
        .expect_err("inbox_list refuses");

    assert_eq!(
        reported(&error),
        "the Store holds a malformed value: seen is not a Delivery state"
    );
}

#[test]
fn a_malformed_state_change_time_fails_show_saying_so() {
    let folder =
        folder_with_root_delivery("malformed-state-time-show", "state_changed_at", "yesterday");

    let error = open(&folder)
        .show(&prefix(ROOT_ID))
        .expect_err("show refuses");

    assert_eq!(
        reported(&error),
        r#"the Store holds a malformed value: [{"name":"bob","state":"unread","state_changed_at":"yesterday"}]: yesterday is not an RFC 3339 time: premature end of input at line 1 column 63"#
    );
}

#[test]
fn a_malformed_state_change_time_fails_inbox_list_saying_so() {
    let folder = folder_with_root_delivery(
        "malformed-state-time-inbox",
        "state_changed_at",
        "yesterday",
    );

    let error = open(&folder)
        .inbox_list(&name("bob"), &[], &unfiltered())
        .expect_err("inbox_list refuses");

    assert_eq!(
        reported(&error),
        "the Store holds a malformed value: yesterday is not an RFC 3339 time: premature end of input"
    );
}

#[test]
fn a_read_that_cannot_be_prepared_fails_show_saying_the_store_cannot_be_read() {
    let folder = folder_written_by("missing-column", |connection| {
        connection
            .execute_batch(
                "CREATE TABLE messages (
                     seq             INTEGER PRIMARY KEY AUTOINCREMENT,
                     id              TEXT NOT NULL UNIQUE COLLATE NOCASE,
                     idempotency_key TEXT NOT NULL UNIQUE,
                     fingerprint     BLOB NOT NULL,
                     sender          TEXT NOT NULL,
                     subject         TEXT NOT NULL,
                     created_at      TEXT NOT NULL,
                     parent          TEXT REFERENCES messages (id)
                 );
                 CREATE TABLE deliveries (
                     seq              INTEGER NOT NULL REFERENCES messages (seq),
                     position         INTEGER NOT NULL,
                     name             TEXT NOT NULL,
                     state            TEXT NOT NULL,
                     state_changed_at TEXT NOT NULL,
                     PRIMARY KEY (seq, position),
                     UNIQUE (seq, name)
                 );",
            )
            .expect("the schema without a body column applies");
    });

    let error = open(&folder)
        .show(&prefix(ROOT_ID))
        .expect_err("show refuses");

    let reported = reported(&error);
    assert!(
        reported.starts_with("cannot read the Store: "),
        "{reported}"
    );
}

#[test]
fn a_blob_in_a_text_column_fails_show_saying_so() {
    let folder = folder_without_indexes("blob-subject", "2026-11-26T01:02:03Z");
    connection(folder.path())
        .execute(
            "UPDATE messages SET subject = X'00' WHERE id = ?1",
            [ROOT_ID],
        )
        .expect("the subject updates");

    let error = open(&folder)
        .show(&prefix(ROOT_ID))
        .expect_err("show refuses");

    assert_eq!(
        reported(&error),
        "the Store holds a malformed value: the subject column holds a Blob"
    );
}
