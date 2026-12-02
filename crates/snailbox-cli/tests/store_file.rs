//! The Store's database file as these tests write it by hand: a database file holding the
//! Store's tables without their indexes still opens and lists, and gains the indexes on that
//! open, and still shows a Message's body and parent; and a stored creation time that is not an
//! RFC 3339 time, one with no offset included, fails `show` and `list` with exit status 1 and an
//! error saying so; and a stored id that is not a Message id fails `show`, `create --reply-to`
//! and `list --after`, as a stored parent that is not one fails `show`, each with exit status 1
//! and an error saying the Store holds a malformed value and why; and a blank stored Receiver
//! name fails `show`, `list` and `inbox list`, and a stored Delivery state or state change time
//! that is malformed fails `show` and `inbox list`, each with exit status 1 and an error saying
//! the Store holds a malformed value, quoting the stored text and why; a BLOB in a text column
//! fails `show` the same way, naming the column and the storage class found; and a messages
//! table missing a column the read needs fails `show` with exit status 1 and an error saying the
//! Store cannot be read, followed by SQLite's reason.
//! These tests write the database file directly, since the command line cannot produce an
//! index-less Store, a malformed time, id or Delivery state, a blank Receiver name, a BLOB in a
//! text column or a table missing a column; everything they check is the built binary's output,
//! apart from the index names, which only the file shows.

mod common;

use std::path::{Path, PathBuf};

use common::{create, snailbox, stderr, stdout, TempFolder, DATABASE_FILE_NAME};
use rusqlite::Connection;

// The Store's tables with none of the indexes on messages.parent, messages.sender and
// deliveries.name, a Store the command line cannot produce, so the tests write it by hand.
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

fn database(home: &Path) -> PathBuf {
    home.join(DATABASE_FILE_NAME)
}

/// The time each Delivery `write_store_without_indexes` stores last changed state.
const STATE_CHANGED_AT: &str = "2026-11-26T01:02:03Z";

/// Writes a Store with the index-less schema holding a Message and a Reply to it, each with
/// `created_at` as its stored creation time and one Unread Delivery changed at
/// `STATE_CHANGED_AT`.
fn write_store_without_indexes(home: &Path, created_at: &str) {
    let connection = Connection::open(database(home)).expect("the test can create the Store");
    connection
        .execute_batch(SCHEMA_WITHOUT_INDEXES)
        .expect("the index-less schema applies");
    connection
        .execute_batch(&format!(
            "INSERT INTO messages
                 (id, idempotency_key, fingerprint, sender, subject, body, created_at, parent)
             VALUES
                 ('{ROOT_ID}', 'k1', zeroblob(32), 'alice', 'root', NULL, '{created_at}', NULL),
                 ('{REPLY_ID}', 'k2', zeroblob(32), 'bob', 'reply', 'ok', '{created_at}',
                  '{ROOT_ID}');
             INSERT INTO deliveries (seq, position, name, state, state_changed_at) VALUES
                 (1, 0, 'bob', 'unread', '{STATE_CHANGED_AT}'),
                 (2, 0, 'alice', 'unread', '{STATE_CHANGED_AT}');"
        ))
        .expect("the rows insert");
}

/// The names of the indexes snailbox creates, as the database file lists them.
fn index_names(home: &Path) -> Vec<String> {
    let connection = Connection::open(database(home)).expect("the Store opens");
    let mut statement = connection
        .prepare(
            "SELECT name FROM sqlite_master
             WHERE type = 'index' AND name NOT LIKE 'sqlite_autoindex%' ORDER BY name",
        )
        .expect("the index query prepares");
    let names = statement
        .query_map([], |row| row.get(0))
        .expect("the index query runs")
        .collect::<rusqlite::Result<Vec<String>>>()
        .expect("each index name reads");
    names
}

const EXPECTED_INDEXES: [&str; 3] = [
    "deliveries_by_name",
    "messages_by_parent",
    "messages_by_sender",
];

#[test]
fn a_store_without_indexes_opens_lists_and_gains_them() {
    let home = TempFolder::new("file-without-indexes");
    write_store_without_indexes(home.path(), "2026-11-26T01:02:03Z");

    let output = snailbox(
        home.path(),
        &["list", "--downthread", "1111", "--from", "bob", "--json"],
    );

    assert!(output.status.success(), "list failed: {}", stderr(&output));
    assert!(output.stderr.is_empty(), "stderr was {}", stderr(&output));
    let listed: serde_json::Value =
        serde_json::from_str(&stdout(&output)).expect("list --json prints JSON");
    assert_eq!(
        listed,
        serde_json::json!({
            "messages": [{
                "id": REPLY_ID,
                "from": "bob",
                "to": ["alice"],
                "subject": "reply",
                "created_at": "2026-11-26T01:02:03Z",
            }],
            "left_out": 0,
            "next": null,
        })
    );
    assert_eq!(index_names(home.path()), EXPECTED_INDEXES);
}

#[test]
fn a_store_without_indexes_still_shows_body_and_parent() {
    let home = TempFolder::new("file-without-indexes-show");
    write_store_without_indexes(home.path(), "2026-11-26T01:02:03Z");

    let output = snailbox(home.path(), &["show", REPLY_ID, "--json"]);

    assert!(output.status.success(), "show failed: {}", stderr(&output));
    assert!(output.stderr.is_empty(), "stderr was {}", stderr(&output));
    let shown: serde_json::Value =
        serde_json::from_str(&stdout(&output)).expect("show --json prints JSON");
    assert_eq!(shown["body"], "ok");
    assert_eq!(shown["parent"], ROOT_ID);
}

#[test]
fn a_new_store_has_the_indexes() {
    let home = TempFolder::new("file-new-store");
    create(
        home.path(),
        &["--from", "alice", "--to", "bob", "--subject", "hello"],
    );

    assert_eq!(index_names(home.path()), EXPECTED_INDEXES);
}

/// Asserts that `show` and `list` each exit 1 on a Store whose creation times are `stored`,
/// with an error quoting it.
fn assert_show_and_list_reject_time(name: &str, stored: &str) {
    let home = TempFolder::new(name);
    write_store_without_indexes(home.path(), stored);

    for args in [&["show", ROOT_ID][..], &["list"][..]] {
        assert_eq!(
            store_error(home.path(), args),
            format!(
                "snailbox: the Store holds a malformed value: {stored} is not an RFC 3339 time: \
                 premature end of input"
            ),
            "{args:?}"
        );
    }
}

#[test]
fn a_malformed_creation_time_fails_show_and_list_saying_so() {
    assert_show_and_list_reject_time("file-malformed-time", "yesterday");
}

#[test]
fn a_creation_time_without_an_offset_is_malformed() {
    assert_show_and_list_reject_time("file-naive-time", "2026-11-26 01:02:03");
}

/// What snailbox prints for a stored id or parent that starts `not-`, which is not a UUID.
const MALFORMED_ID_ERROR: &str =
    "snailbox: the Store holds a malformed value: the text is not a Message id: \
     invalid character: found `n` at 0";

#[test]
fn a_malformed_stored_id_fails_show_reply_to_and_list_after() {
    let home = TempFolder::new("file-malformed-id");
    let connection =
        Connection::open(database(home.path())).expect("the test can create the Store");
    connection
        .execute_batch(SCHEMA_WITHOUT_INDEXES)
        .expect("the schema applies");
    connection
        .execute_batch(
            "INSERT INTO messages
                 (id, idempotency_key, fingerprint, sender, subject, body, created_at, parent)
             VALUES
                 ('not-an-id', 'k1', zeroblob(32), 'alice', 'root', NULL, '2026-11-26T01:02:03Z',
                  NULL);",
        )
        .expect("the row inserts");

    let reply = [
        "create",
        "--from",
        "bob",
        "--to",
        "alice",
        "--subject",
        "re",
        "--reply-to",
        "not",
    ];
    for args in [
        &["show", "not"][..],
        &reply[..],
        &["list", "--after", "not"][..],
    ] {
        assert_eq!(
            store_error(home.path(), args),
            MALFORMED_ID_ERROR,
            "{args:?}"
        );
    }
}

/// What snailbox printed on standard error with `args` in `home`, trailing newline trimmed,
/// failing the test unless it exited 1 with nothing on standard output.
fn store_error(home: &Path, args: &[&str]) -> String {
    let output = snailbox(home, args);
    assert_eq!(
        output.status.code(),
        Some(1),
        "{args:?} exited {}",
        output.status
    );
    assert!(output.stdout.is_empty(), "stdout was {}", stdout(&output));
    stderr(&output).trim_end().to_owned()
}

/// A Store written by `write_store_without_indexes` whose root Message's Delivery has `column`
/// set to `stored`.
fn store_with_root_delivery(name: &str, column: &str, stored: &str) -> TempFolder {
    let home = TempFolder::new(name);
    write_store_without_indexes(home.path(), "2026-11-26T01:02:03Z");
    Connection::open(database(home.path()))
        .expect("the Store opens")
        .execute(
            &format!("UPDATE deliveries SET {column} = ?1 WHERE seq = 1"),
            [stored],
        )
        .expect("the Delivery updates");
    home
}

#[test]
fn a_blank_stored_receiver_name_fails_show_and_list_saying_so() {
    let home = store_with_root_delivery("file-malformed-receivers", "name", "");

    for (args, deliveries, error_column) in [
        (
            &["show", ROOT_ID][..],
            &format!(r#"[{{"name":"","state":"unread","state_changed_at":"{STATE_CHANGED_AT}"}}]"#)
                [..],
            11,
        ),
        (&["list"][..], r#"[""]"#, 4),
    ] {
        assert_eq!(
            store_error(home.path(), args),
            format!(
                "snailbox: the Store holds a malformed value: {deliveries}: \
                 the name is blank; give a name at line 1 column {error_column}"
            ),
            "{args:?}"
        );
    }
}

#[test]
fn a_blank_stored_receiver_name_fails_inbox_list_saying_so() {
    let home = TempFolder::new("file-malformed-inbox-receivers");
    write_store_without_indexes(home.path(), "2026-11-26T01:02:03Z");
    Connection::open(database(home.path()))
        .expect("the Store opens")
        .execute(
            "INSERT INTO deliveries (seq, position, name, state, state_changed_at)
             VALUES (1, 1, '', 'unread', ?1)",
            [STATE_CHANGED_AT],
        )
        .expect("the blank-named Delivery inserts");

    assert_eq!(
        store_error(home.path(), &["inbox", "list", "--as", "bob"]),
        "snailbox: the Store holds a malformed value: [\"bob\",\"\"]: \
         the name is blank; give a name at line 1 column 10"
    );
}

#[test]
fn a_stored_delivery_state_that_is_not_one_fails_show_saying_so() {
    let home = store_with_root_delivery("file-malformed-state", "state", "seen");

    assert_eq!(
        store_error(home.path(), &["show", ROOT_ID]),
        format!(
            "snailbox: the Store holds a malformed value: \
             [{{\"name\":\"bob\",\"state\":\"seen\",\"state_changed_at\":\"{STATE_CHANGED_AT}\"}}]: \
             seen is not a Delivery state at line 1 column 29"
        )
    );
}

#[test]
fn a_stored_delivery_state_that_is_not_one_fails_inbox_list_saying_so() {
    let home = store_with_root_delivery("file-malformed-inbox-state", "state", "seen");

    assert_eq!(
        store_error(home.path(), &["inbox", "list", "--as", "bob"]),
        "snailbox: the Store holds a malformed value: seen is not a Delivery state"
    );
}

#[test]
fn a_malformed_state_change_time_fails_show_saying_so() {
    let home =
        store_with_root_delivery("file-malformed-state-time", "state_changed_at", "yesterday");

    assert_eq!(
        store_error(home.path(), &["show", ROOT_ID]),
        "snailbox: the Store holds a malformed value: \
         [{\"name\":\"bob\",\"state\":\"unread\",\"state_changed_at\":\"yesterday\"}]: \
         yesterday is not an RFC 3339 time: premature end of input at line 1 column 63"
    );
}

#[test]
fn a_malformed_state_change_time_fails_inbox_list_saying_so() {
    let home = store_with_root_delivery(
        "file-malformed-inbox-state-time",
        "state_changed_at",
        "yesterday",
    );

    assert_eq!(
        store_error(home.path(), &["inbox", "list", "--as", "bob"]),
        "snailbox: the Store holds a malformed value: yesterday is not an RFC 3339 time: \
         premature end of input"
    );
}

#[test]
fn a_read_that_cannot_be_prepared_fails_show_saying_the_store_cannot_be_read() {
    let home = TempFolder::new("file-missing-column");
    Connection::open(database(home.path()))
        .expect("the test can create the Store")
        .execute_batch(
            "CREATE TABLE messages (
                 seq        INTEGER PRIMARY KEY AUTOINCREMENT,
                 id         TEXT NOT NULL UNIQUE COLLATE NOCASE,
                 sender     TEXT NOT NULL,
                 subject    TEXT NOT NULL,
                 created_at TEXT NOT NULL,
                 parent     TEXT REFERENCES messages (id)
             );",
        )
        .expect("the schema without a body column applies");

    let error = store_error(home.path(), &["show", ROOT_ID]);
    assert!(
        error.starts_with("snailbox: cannot read the Store: "),
        "{error}"
    );
    assert!(error.contains("no such column: messages.body"), "{error}");
}

#[test]
fn a_blob_in_a_text_column_fails_show_saying_so() {
    let home = TempFolder::new("file-blob-subject");
    write_store_without_indexes(home.path(), "2026-11-26T01:02:03Z");
    Connection::open(database(home.path()))
        .expect("the Store opens")
        .execute(
            "UPDATE messages SET subject = X'00' WHERE id = ?1",
            [ROOT_ID],
        )
        .expect("the subject updates");

    assert_eq!(
        store_error(home.path(), &["show", ROOT_ID]),
        "snailbox: the Store holds a malformed value: the subject column holds a Blob"
    );
}

#[test]
fn a_malformed_stored_parent_fails_show() {
    let home = TempFolder::new("file-malformed-parent");
    let connection =
        Connection::open(database(home.path())).expect("the test can create the Store");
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
                 ('{REPLY_ID}', 'k2', zeroblob(32), 'bob', 'reply', NULL, '2026-11-26T01:02:03Z',
                  'not-a-parent');"
        ))
        .expect("the row inserts");

    assert_eq!(
        store_error(home.path(), &["show", REPLY_ID]),
        MALFORMED_ID_ERROR
    );
}
