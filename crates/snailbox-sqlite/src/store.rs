//! The Store kept in a SQLite database file: the Messages it keeps, and the snailbox `Store`
//! trait implemented on them. Two private submodules hold its parts: `columns`, how the values
//! of the snailbox crate's message module sit in its columns, and `fingerprint`, the content
//! fingerprint a messages row keeps for a repeated `create`.

mod columns;
mod fingerprint;

use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};
use rusqlite::{params, Connection, OptionalExtension, Row, TransactionBehavior};
use serde::de::DeserializeOwned;
use serde::Serialize;
use snailbox::idempotency_key::IdempotencyKey;
use snailbox::listing::{Cursor, LeftOut, ListEntry, Listing};
use snailbox::message::{
    Body, Delivery, DeliveryState, IdPrefix, InboxEntry, Message, MessageId, Name, NewMessage,
    ShownMessage,
};
use snailbox::store::{IdArgument, ListFilter, Store, StoreError};

use crate::location::{self, LocationError};
use columns::{from_text_column, Text};
use fingerprint::Fingerprint;

type Result<T, E = StoreError> = std::result::Result<T, E>;

const DATABASE_FILE: &str = "store.sqlite3";

// Several agents may write to one Store at once, each in its own process; SQLite lets one
// write at a time, so the others wait up to this long for the lock rather than fail. Set here
// rather than left to rusqlite's default so the guarantee does not move with the dependency.
const WRITER_WAIT: Duration = Duration::from_secs(30);

// `seq` is the Store's own sequence number (ADR 0001), assigned by the insert itself.
// AUTOINCREMENT keeps it from ever reusing a number, so a Message stored later always sorts
// later. `created_at` is RFC 3339 text in UTC, since SQLite has no date type. The indexes are
// IF NOT EXISTS, as the tables are, since SqliteStore::open runs this on every open: a database
// file missing an index gains it then; without the one on parent each Downthread step of a
// thread filter scans the table. SQLite enforces the REFERENCES clauses per connection, only
// where foreign_keys is on. SqliteStore::open sets it on each connection it opens, before any
// transaction, since inside one SQLite ignores the pragma; setting it keeps them enforced
// whatever the build default is (snailbox-8ly.1.22). A connection opened another way enforces them only if
// it sets the pragma or its SQLite build defaults it on, as rusqlite's `bundled` build
// (Cargo.toml) does with SQLITE_DEFAULT_FOREIGN_KEYS=1. `id` is COLLATE NOCASE because UUID
// text is case-insensitive (RFC 9562): a prefix is bound as typed and still matches, in either
// letter case. The unique index takes that collation from `id`; `parent` stays BINARY. SQLite
// checks the foreign key under the referenced column's collation, so it compares in NOCASE; of
// the thread joins, the upthread one (messages.id = upthread.id) compares in NOCASE and the
// downthread one (messages.parent = downthread.id) compares exactly, which is safe because
// parent is only ever written from an id already stored. `deliveries` holds one row per
// Receiver of a Message, in the order the Receivers were given (`position`); a Message names
// each Receiver once, so (seq, name) is unique. `state` is a Delivery state's text and
// `state_changed_at` RFC 3339 text in UTC, like `created_at`. `idempotency_key` is the
// Idempotency key the Message was created with, compared exactly (BINARY); UNIQUE keeps at most
// one Message per key, decides `create`'s insert alone, and its index serves the lookup by key
// when the insert did nothing. `fingerprint` is the 32-byte SHA-256 of the Message's content
// (store/fingerprint.rs), which that lookup compares to tell a repeat from other content.
// A database file made before either column existed keeps its table without it, since CREATE
// TABLE IF NOT EXISTS changes no table, and `create` then fails; snailbox is unreleased, so no
// migration adds them.
const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS messages (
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
    CREATE TABLE IF NOT EXISTS deliveries (
        seq              INTEGER NOT NULL REFERENCES messages (seq),
        position         INTEGER NOT NULL,
        name             TEXT NOT NULL,
        state            TEXT NOT NULL,
        state_changed_at TEXT NOT NULL,
        PRIMARY KEY (seq, position),
        UNIQUE (seq, name)
    );
    CREATE INDEX IF NOT EXISTS messages_by_parent ON messages (parent);
    CREATE INDEX IF NOT EXISTS messages_by_sender ON messages (sender);
    CREATE INDEX IF NOT EXISTS deliveries_by_name ON deliveries (name);
";

/// The Store kept in the SQLite database file `store.sqlite3` in a folder on this machine.
pub struct SqliteStore {
    connection: Connection,
}

/// How the SQLite Store failed to open, read or write. Through the `Store` trait each reaches
/// the caller as the cause of `StoreError::Unavailable`; `SqliteStore::open` returns it as is. A
/// variant's message leaves out its cause, which is its `source`, so a caller printing the whole
/// chain prints each once.
#[derive(Debug, thiserror::Error)]
pub enum SqliteStoreError {
    /// The Store holds a value snailbox never writes (the file was edited by hand or damaged);
    /// `cause` says what is wrong with it: the column type's refusal of the value, or the
    /// storage class found where the column's type reads another.
    #[error("the Store holds a malformed value")]
    Malformed {
        #[source]
        cause: Box<dyn std::error::Error + Send + Sync>,
    },
    /// The Store folder or its database file could not be found or made; the location error's
    /// own message is printed, with nothing added.
    #[error(transparent)]
    Location(#[from] LocationError),
    /// SQLite could not open the database file at `path`.
    #[error("cannot open the Store at {}", path.display())]
    Open {
        path: PathBuf,
        source: rusqlite::Error,
    },
    /// The opened database could not be configured or given its tables and indexes.
    #[error("cannot set up the Store")]
    SetUp(#[source] rusqlite::Error),
    /// `create` could not write the Message and its Deliveries.
    #[error("cannot store the Message")]
    StoreMessage(#[source] rusqlite::Error),
    /// `inbox_mark` could not check or write the Deliveries.
    #[error("cannot mark the Deliveries")]
    MarkDeliveries(#[source] rusqlite::Error),
    /// A read failed for a reason other than a malformed value, such as a query that cannot be
    /// prepared against the tables the file holds.
    #[error("cannot read the Store")]
    Read(#[source] rusqlite::Error),
}

/// A rusqlite failure on a read: a value a column type refused to read is `Malformed`, with the
/// type's own message as its cause rather than rusqlite's "Conversion error from type Text at
/// index" wrapper around it, and so is a value of a storage class the type does not read, such
/// as a BLOB in a text column, with a `WrongStorageClass` cause naming the column and the class
/// found; anything else is `Read`. The write paths map their failures to their own variants
/// instead.
impl From<rusqlite::Error> for SqliteStoreError {
    fn from(error: rusqlite::Error) -> Self {
        match error {
            rusqlite::Error::FromSqlConversionFailure(_, _, cause) => Self::Malformed { cause },
            rusqlite::Error::InvalidColumnType(_, column, found) => Self::Malformed {
                cause: Box::new(WrongStorageClass { column, found }),
            },
            other => Self::Read(other),
        }
    }
}

/// A column holding a value whose SQLite storage class its type does not read.
#[derive(Debug, thiserror::Error)]
#[error("the {column} column holds a {found}")]
struct WrongStorageClass {
    column: String,
    found: rusqlite::types::Type,
}

/// A failure of the SQLite Store as a `Store` operation reports it: the Store could not be
/// reached, read or written, with this failure as the cause.
impl From<SqliteStoreError> for StoreError {
    fn from(error: SqliteStoreError) -> Self {
        Self::Unavailable {
            cause: Box::new(error),
        }
    }
}

impl SqliteStore {
    /// Opens the Store in `folder`, creating the folder and database on first use.
    pub fn open(folder: &Path) -> Result<Self, SqliteStoreError> {
        location::ensure_folder(folder)?;
        let path = folder.join(DATABASE_FILE);
        location::ensure_private_file(&path)?;
        let connection =
            Connection::open(&path).map_err(|source| SqliteStoreError::Open { path, source })?;
        set_up(&connection).map_err(SqliteStoreError::SetUp)?;
        Ok(Self { connection })
    }

    /// Opens a write transaction. Immediate makes the lock point explicit: the write lock is
    /// taken at BEGIN, where a busy writer waits out WRITER_WAIT.
    fn begin_write(&mut self) -> rusqlite::Result<rusqlite::Transaction<'_>> {
        self.connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
    }

    /// Writes the Message `new` under `id` and `key`, and its Deliveries, in one transaction,
    /// unless a Message is already kept under `key`: then it writes nothing and says whether that
    /// Message has the same content, by its fingerprint.
    fn insert_message(
        &mut self,
        key: &IdempotencyKey,
        id: &MessageId,
        parent: Option<&MessageId>,
        new: &NewMessage,
        created_at: &DateTime<Utc>,
    ) -> rusqlite::Result<InsertOutcome> {
        let fingerprint = Fingerprint::of(new, parent);
        let transaction = self.begin_write()?;
        let inserted: Option<i64> = transaction
            .query_row(
                INSERT_MESSAGE_SQL,
                params![
                    Text(id),
                    Text(key),
                    fingerprint,
                    Text(&new.sender),
                    Text(&new.subject),
                    new.body.as_ref().map(Body::as_str),
                    StoredTime(*created_at),
                    parent.map(Text)
                ],
                |row| row.get("seq"),
            )
            .optional()?;
        let Some(seq) = inserted else {
            let (kept, same_content): (MessageId, bool) =
                transaction.query_row(FIND_BY_KEY_SQL, params![Text(key), fingerprint], |row| {
                    Ok((row.text("id")?, row.get("same_content")?))
                })?;
            return Ok(if same_content {
                InsertOutcome::AlreadyStored(kept)
            } else {
                InsertOutcome::KeyUsedForOtherContent
            });
        };
        transaction.execute(
            INSERT_DELIVERIES_SQL,
            params![
                seq,
                Json(&new.receivers),
                Text(DeliveryState::Unread),
                StoredTime(*created_at)
            ],
        )?;
        transaction.commit()?;
        Ok(InsertOutcome::Inserted)
    }

    /// Sets `receiver`'s Delivery of each Message in `ids` to `state` in one transaction, unless
    /// a Message has no Delivery for `receiver`: then it writes nothing and says which Message.
    fn write_marks(
        &mut self,
        receiver: &Name,
        ids: &[MessageId],
        state: DeliveryState,
        changed_at: &DateTime<Utc>,
    ) -> rusqlite::Result<MarkOutcome> {
        let transaction = self.begin_write()?;
        let without_delivery: Option<MessageId> = transaction
            .query_row(
                FIND_WITHOUT_DELIVERY_SQL,
                params![Json(ids), Text(receiver)],
                |row| row.text("value"),
            )
            .optional()?;
        if let Some(id) = without_delivery {
            return Ok(MarkOutcome::NoDelivery(id));
        }
        transaction.execute(
            MARK_DELIVERIES_SQL,
            params![
                Json(ids),
                Text(receiver),
                Text(state),
                StoredTime(*changed_at)
            ],
        )?;
        transaction.commit()?;
        Ok(MarkOutcome::Marked)
    }

    /// The one Message whose id starts with `prefix`, which `argument` gave (ADR 0001); fails
    /// when no Message or several do, listing the several.
    fn resolve(&self, prefix: &IdPrefix, argument: IdArgument) -> Result<ShownMessage> {
        let matches = self
            .connection
            .prepare(RESOLVE_SQL)
            .and_then(|mut statement| {
                statement
                    .query_map([prefix.as_str()], ShownMessage::from_row)?
                    .collect::<rusqlite::Result<Vec<_>>>()
            })
            .map_err(SqliteStoreError::from)?;
        one_of(prefix, argument, matches)
    }

    /// `resolve` for the id alone, read by `RESOLVE_ID_SQL`, which loads no Message body or
    /// Receiver.
    fn resolve_id(&self, prefix: &IdPrefix, argument: IdArgument) -> Result<MessageId> {
        let ids = self
            .connection
            .prepare(RESOLVE_ID_SQL)
            .and_then(|mut statement| {
                statement
                    .query_map([prefix.as_str()], |row| row.text("id"))?
                    .collect::<rusqlite::Result<Vec<MessageId>>>()
            })
            .map_err(SqliteStoreError::from)?;
        one_of(prefix, argument, ids)
    }

    /// The full id of the Message `prefix` names, or none when there is no `prefix`; fails as
    /// `resolve_id` does.
    fn full_id_of(
        &self,
        prefix: &Option<IdPrefix>,
        argument: IdArgument,
    ) -> Result<Option<MessageId>> {
        prefix
            .as_ref()
            .map(|prefix| self.resolve_id(prefix, argument))
            .transpose()
    }

    /// Runs the listing query in `sql` (`[oldest, newest]`, by the end the limit keeps), narrowed
    /// to `scope`, and reads each row as an `E`.
    fn list_entries<E: ListEntry + FromRow>(
        &self,
        sql: [&str; 2],
        scope: &ReceiverScope,
        filter: &ListFilter,
    ) -> Result<Listing<E>> {
        let mut resolved = filter
            .id_arguments()
            .map(|(argument, prefix)| Ok((argument, self.resolve_id(prefix, argument)?)))
            .collect::<Result<Vec<_>>>()?;
        // The query binds each id to a fixed positional parameter, so each is taken out by its
        // argument; one left over means `ListFilter` has an id field the query does not bind.
        let mut take = |argument| {
            let at = resolved.iter().position(|(given, _)| *given == argument)?;
            Some(resolved.swap_remove(at).1)
        };
        let after = take(IdArgument::After);
        let before = take(IdArgument::Before);
        let upthread = take(IdArgument::Upthread);
        let downthread = take(IdArgument::Downthread);
        let thread = take(IdArgument::Thread);
        assert!(
            resolved.is_empty(),
            "ListFilter id arguments the listing query does not bind: {:?}",
            resolved
                .iter()
                .map(|(argument, _)| argument)
                .collect::<Vec<_>>()
        );
        let paging_forward = after.is_some();
        let [oldest, newest] = sql;
        let read_rows = || -> rusqlite::Result<(usize, Vec<E>)> {
            let mut statement =
                self.connection
                    .prepare(if paging_forward { oldest } else { newest })?;
            let mut rows = statement.query(params![
                filter.from.as_ref().map(Text),
                scope.receiver.map(Text),
                after.as_ref().map(Text),
                before.as_ref().map(Text),
                upthread.as_ref().map(Text),
                downthread.as_ref().map(Text),
                thread.as_ref().map(Text),
                filter.limit.count(),
                scope.states_json(),
            ])?;
            let mut matched = 0;
            let mut entries = Vec::new();
            while let Some(row) = rows.next()? {
                matched = row.get("matched")?;
                entries.push(E::from_row(row)?);
            }
            Ok((matched, entries))
        };
        let (matched, entries) = read_rows().map_err(SqliteStoreError::from)?;
        let count = matched - entries.len();
        // A limit is at least 1, so a listing that left Messages out kept at least one.
        let left_out = (count > 0).then(|| LeftOut {
            count,
            cursor: if paging_forward {
                Cursor::after(entries.last().expect("a kept Message"))
            } else {
                Cursor::before(entries.first().expect("a kept Message"))
            },
        });
        Ok(Listing { entries, left_out })
    }
}

impl Store for SqliteStore {
    fn create(&mut self, key: &IdempotencyKey, new: &NewMessage) -> Result<MessageId> {
        let parent = self.full_id_of(&new.reply_to, IdArgument::ReplyTo)?;
        let id = MessageId::random();
        let outcome = self
            .insert_message(key, &id, parent.as_ref(), new, &now())
            .map_err(SqliteStoreError::StoreMessage)?;
        match outcome {
            InsertOutcome::Inserted => Ok(id),
            InsertOutcome::AlreadyStored(stored) => Ok(stored),
            InsertOutcome::KeyUsedForOtherContent => {
                Err(StoreError::KeyUsedForOtherContent { key: key.clone() })
            }
        }
    }

    fn show(&self, prefix: &IdPrefix) -> Result<ShownMessage> {
        self.resolve(prefix, IdArgument::Show)
    }

    fn list(&self, to: Option<&Name>, filter: &ListFilter) -> Result<Listing> {
        self.list_entries(
            [LIST_OLDEST_SQL, LIST_NEWEST_SQL],
            &ReceiverScope {
                receiver: to,
                states: &[],
            },
            filter,
        )
    }

    fn inbox_list(
        &self,
        receiver: &Name,
        states: &[DeliveryState],
        filter: &ListFilter,
    ) -> Result<Listing<InboxEntry>> {
        self.list_entries(
            [INBOX_LIST_OLDEST_SQL, INBOX_LIST_NEWEST_SQL],
            &ReceiverScope {
                receiver: Some(receiver),
                states,
            },
            filter,
        )
    }

    /// Resolves every prefix, then checks and writes in one transaction.
    fn inbox_mark(
        &mut self,
        receiver: &Name,
        state: DeliveryState,
        prefixes: &[IdPrefix],
    ) -> Result<()> {
        let ids = prefixes
            .iter()
            .map(|prefix| self.resolve_id(prefix, IdArgument::Mark))
            .collect::<Result<Vec<_>>>()?;
        let outcome = self
            .write_marks(receiver, &ids, state, &now())
            .map_err(SqliteStoreError::MarkDeliveries)?;
        match outcome {
            MarkOutcome::NoDelivery(id) => Err(StoreError::NoDelivery {
                id,
                receiver: receiver.clone(),
            }),
            MarkOutcome::Marked => Ok(()),
        }
    }
}

/// What `SqliteStore::insert_message` did.
enum InsertOutcome {
    Inserted,
    /// Nothing was written: this Message is kept under the key with the same content.
    AlreadyStored(MessageId),
    /// Nothing was written: a Message with other content is kept under the key.
    KeyUsedForOtherContent,
}

/// What `SqliteStore::write_marks` did.
enum MarkOutcome {
    Marked,
    /// Nothing was written: this Message has no Delivery for the Receiver.
    NoDelivery(MessageId),
}

/// The one of `matches` that the id prefix `prefix`, which `argument` gave, names: fails when
/// none does, or when several do, listing the ids they lend. Both resolvers decide 0, 1 or
/// several here.
fn one_of<T: AsRef<MessageId>>(
    prefix: &IdPrefix,
    argument: IdArgument,
    mut matches: Vec<T>,
) -> Result<T> {
    match matches.len() {
        0 => Err(StoreError::NoMessage {
            argument,
            prefix: prefix.clone(),
        }),
        1 => Ok(matches.remove(0)),
        _ => Err(StoreError::SeveralMessages {
            prefix: prefix.clone(),
            ids: matches.iter().map(|found| found.as_ref().clone()).collect(),
        }),
    }
}

/// A type one row of a query reads as.
trait FromRow: Sized {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self>;
}

/// A type a query reads as `Shape`, which converts into it.
trait Stored: Sized {
    type Shape: Into<Self>;
}

impl Stored for Name {
    type Shape = Name;
}

impl Stored for Delivery {
    type Shape = StoredDelivery;
}

impl Stored for DateTime<Utc> {
    type Shape = StoredTime;
}

/// Reads of a row's columns that `Row::get` cannot give as the type asked for.
trait RowExt {
    /// Reads `column` as the `Shape` of the type asked for, then converts it.
    fn stored<T: Stored>(&self, column: &str) -> rusqlite::Result<T>
    where
        T::Shape: FromSql;

    /// Reads `column`, which holds JSON a query aggregates, as `T`.
    fn json<T: DeserializeOwned>(&self, column: &str) -> rusqlite::Result<T>;

    /// Reads `column`, a text column, as `T` through `T`'s `FromStr`.
    fn text<T>(&self, column: &str) -> rusqlite::Result<T>
    where
        Text<T>: FromSql;

    /// Reads `column`, a nullable text column, as `T` through `T`'s `FromStr`, or `None` for
    /// NULL.
    fn optional_text<T>(&self, column: &str) -> rusqlite::Result<Option<T>>
    where
        Text<T>: FromSql;
}

impl RowExt for Row<'_> {
    fn stored<T: Stored>(&self, column: &str) -> rusqlite::Result<T>
    where
        T::Shape: FromSql,
    {
        self.get::<_, T::Shape>(column).map(Into::into)
    }

    fn text<T>(&self, column: &str) -> rusqlite::Result<T>
    where
        Text<T>: FromSql,
    {
        self.get(column).map(|Text(value)| value)
    }

    fn optional_text<T>(&self, column: &str) -> rusqlite::Result<Option<T>>
    where
        Text<T>: FromSql,
    {
        self.get(column)
            .map(|value: Option<Text<T>>| value.map(|Text(value)| value))
    }

    fn json<T: DeserializeOwned>(&self, column: &str) -> rusqlite::Result<T> {
        self.get(column).map(|Json(value)| value)
    }
}

/// The Message a row of `select_message!` holds, one `R` per Receiver, each converted from the
/// `R::Shape` the query aggregates into a JSON array.
impl<R> FromRow for Message<R>
where
    R: Stored,
    R::Shape: DeserializeOwned,
{
    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        let shapes: Vec<R::Shape> = row.json("per_receiver")?;
        Ok(Self {
            id: row.text("id")?,
            sender: row.text("sender")?,
            per_receiver: shapes.into_iter().map(Into::into).collect(),
            subject: row.text("subject")?,
            body: row.get("body")?,
            parent: row.optional_text("parent")?,
            created_at: row.stored("created_at")?,
        })
    }
}

/// A row of the Inbox listing: the Message and this Receiver's Delivery of it.
impl FromRow for InboxEntry {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            message: Message::from_row(row)?,
            delivery: Delivery {
                receiver: row.text("delivery_receiver")?,
                state: row.text("delivery_state")?,
                state_changed_at: row.stored("delivery_changed_at")?,
            },
        })
    }
}

/// A `T` as JSON text, in both directions. When a column holding JSON that a query aggregates is
/// read as a `Json<T>`, JSON that does not read as `T` fails with an error quoting the stored
/// text and saying why. When a `Json<T>` is bound as a parameter, `T` is written as JSON text,
/// and a `T` serde_json cannot write (a map whose keys are not strings, or a `Serialize` impl
/// that errs) fails the bind with serde_json's reason.
struct Json<T>(T);

impl<T: Serialize> ToSql for Json<T> {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        serde_json::to_string(&self.0)
            .map(ToSqlOutput::from)
            .map_err(|error| rusqlite::Error::ToSqlConversionFailure(error.into()))
    }
}

impl<T: DeserializeOwned> FromSql for Json<T> {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        let text = String::column_result(value)?;
        serde_json::from_str(&text)
            .map(Self)
            .map_err(|error| FromSqlError::Other(format!("{text}: {error}").into()))
    }
}

/// A Delivery as `receiver_deliveries!` aggregates it.
#[derive(serde::Deserialize)]
struct StoredDelivery {
    name: Name,
    state: DeliveryState,
    state_changed_at: StoredTime,
}

impl From<StoredDelivery> for Delivery {
    fn from(stored: StoredDelivery) -> Self {
        Self {
            receiver: stored.name,
            state: stored.state,
            state_changed_at: stored.state_changed_at.into(),
        }
    }
}

impl From<StoredTime> for DateTime<Utc> {
    fn from(StoredTime(time): StoredTime) -> Self {
        time
    }
}

/// A time as the Store holds it, read as strict RFC 3339 both from a column and from the JSON a
/// query aggregates, so both accept the same texts; a text that is not one fails with an error
/// quoting it. Parsed here rather than by rusqlite's chrono `FromSql`, which also accepts a time
/// with no offset.
#[derive(serde::Deserialize)]
#[serde(try_from = "String")]
struct StoredTime(DateTime<Utc>);

/// A stored text that is not a `StoredTime`. chrono's reason is in the Display, not a `source`:
/// serde's `try_from` keeps only the Display, and a source would print twice where the whole
/// chain is printed.
#[derive(Debug, thiserror::Error)]
#[error("{text} is not an RFC 3339 time: {reason}")]
struct InvalidStoredTime {
    text: String,
    reason: chrono::ParseError,
}

impl std::str::FromStr for StoredTime {
    type Err = InvalidStoredTime;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        DateTime::parse_from_rfc3339(text)
            .map(|time| Self(time.with_timezone(&Utc)))
            .map_err(|reason| InvalidStoredTime {
                text: text.to_owned(),
                reason,
            })
    }
}

impl ToSql for StoredTime {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::from(
            self.0.to_rfc3339_opts(SecondsFormat::Secs, true),
        ))
    }
}

impl TryFrom<String> for StoredTime {
    type Error = InvalidStoredTime;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl FromSql for StoredTime {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        from_text_column(value)
    }
}

/// The current time, which the Store stamps on each Message it creates and each Delivery it changes.
fn now() -> DateTime<Utc> {
    Utc::now()
}

/// Configures a freshly opened connection and gives its database the tables and indexes.
fn set_up(connection: &Connection) -> rusqlite::Result<()> {
    connection.busy_timeout(WRITER_WAIT)?;
    connection.pragma_update(None, "foreign_keys", true)?;
    connection.execute_batch(SCHEMA)
}

/// The Receiver a listing query is narrowed to and the Delivery states asked for, bound as the
/// query's ?2 and ?9.
struct ReceiverScope<'a> {
    /// A Message must have a Delivery for this Receiver; `None` leaves it out.
    receiver: Option<&'a Name>,
    /// The Delivery states that Delivery must be in; none leaves it out.
    states: &'a [DeliveryState],
}

impl ReceiverScope<'_> {
    /// `states` as the query's ?9 takes them: a JSON array, or NULL when there are none.
    fn states_json(&self) -> Option<Json<&[DeliveryState]>> {
        (!self.states.is_empty()).then_some(Json(self.states))
    }
}

/// Prepends the SELECT that reads a whole Message, its Receivers aggregated in position order
/// as a JSON array of `$receiver`, one per Delivery row: a Receiver name can hold a comma, so a
/// separator-joined string would not split back (snailbox-6vk). The ORDER BY inside
/// json_group_array needs SQLite 3.44 or later, which holds because rusqlite's `bundled`
/// feature (Cargo.toml) compiles in its own newer SQLite; linked against an older system SQLite
/// the query would fail to prepare. `format!` cannot build a const, so the join is `concat!`,
/// which takes literals only.
macro_rules! select_message {
    ($receiver:expr, $tail:expr) => {
        concat!(
            "SELECT messages.id, messages.sender, messages.subject, messages.body, ",
            "messages.created_at, messages.parent, ",
            "(SELECT json_group_array(",
            $receiver,
            " ORDER BY position) FROM deliveries ",
            "WHERE deliveries.seq = messages.seq) AS per_receiver ",
            $tail
        )
    };
}

/// Each Receiver as its name alone, which `list` and `inbox list` read as a `Name`.
macro_rules! receiver_names {
    () => {
        "name"
    };
}

/// Each Receiver as its Delivery, which `show` reads as a `StoredDelivery`.
macro_rules! receiver_deliveries {
    () => {
        "json_object('name', name, 'state', state, 'state_changed_at', state_changed_at)"
    };
}

// The insert comes first and the unique key alone decides whether it writes: a lookup before it
// would ask a question the constraint already answers. ON CONFLICT names only idempotency_key,
// so any other constraint still fails the insert. The query returns the new Message's seq, or
// no row when a Message is already kept under the key.
const INSERT_MESSAGE_SQL: &str = "INSERT INTO messages
         (id, idempotency_key, fingerprint, sender, subject, body, created_at, parent)
     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
     ON CONFLICT (idempotency_key) DO NOTHING
     RETURNING seq";

// ?1 is an Idempotency key the insert found taken and ?2 the new content's fingerprint. The
// query returns the id of the Message kept under the key, with whether its content is that
// content. The fingerprint covers Sender, Receivers in order, subject, body and parent, so the
// comparison is one column, with no field or Delivery read.
const FIND_BY_KEY_SQL: &str = "SELECT id, fingerprint = ?2 AS same_content
     FROM messages WHERE idempotency_key = ?1";

// ?1 is the Message's seq, ?2 its Receivers as a JSON array, ?3 the Delivery state and ?4 the
// time each new Delivery starts with; json_each's key is the index, which is the position.
// last_insert_rowid() inside the SELECT would advance with each deliveries row, so the
// Message's seq is bound.
const INSERT_DELIVERIES_SQL: &str =
    "INSERT INTO deliveries (seq, position, name, state, state_changed_at)
     SELECT ?1, key, value, ?3, ?4 FROM json_each(?2)";

// ?1 is the full ids of the Messages to mark as a JSON array and ?2 a Receiver's name; the
// query returns one id with no Delivery for that name, or no row when every Message has one.
const FIND_WITHOUT_DELIVERY_SQL: &str = "SELECT value FROM json_each(?1)
     WHERE NOT EXISTS (
         SELECT 1 FROM deliveries JOIN messages ON messages.seq = deliveries.seq
         WHERE messages.id = json_each.value AND deliveries.name = ?2)
     LIMIT 1";

// ?1 and ?2 as above, ?3 the Delivery state to set and ?4 the time it is set. The state test
// leaves a Delivery already in that state, and its change time, as it was.
const MARK_DELIVERIES_SQL: &str = "UPDATE deliveries SET state = ?3, state_changed_at = ?4
     WHERE name = ?2 AND state <> ?3
       AND seq IN (SELECT seq FROM messages WHERE id IN (SELECT value FROM json_each(?1)))";

// A prefix match written as a range on id, the form the unique index on id serves (the test
// the_prefix_range_searches_the_unique_index_on_id records its plan). id is COLLATE NOCASE,
// which folds only ASCII letters, so the range compares the prefix in either letter case, and
// U+10FFFF still sorts after every character an id holds: the range ends past every id with
// the prefix. A collation that ordered otherwise would need another upper bound.
macro_rules! id_prefix_range {
    () => {
        "FROM messages WHERE id >= ?1 AND id < ?1 || char(1114111) ORDER BY seq"
    };
}

const RESOLVE_SQL: &str = select_message!(receiver_deliveries!(), id_prefix_range!());

const RESOLVE_ID_SQL: &str = concat!("SELECT id ", id_prefix_range!());

/// The query behind `list` and `inbox list`, which differ in `$columns` and `$join`, what each
/// adds to what the query reads. ?1 Sender, ?2 Receiver, ?3 and ?4 the full ids of the --after
/// and --before Messages, ?5, ?6 and ?7 the full ids that start the --upthread, --downthread
/// and --thread filters, ?8 the limit, ?9 the Delivery states a Receiver's Delivery must be in,
/// as a JSON array; NULL leaves each out. `upthread` walks from each start to the Messages it
/// replies to and `downthread` to the Replies beneath it, each row tagged with
/// the flag it started from, so several thread flags given together each narrow the result.
/// `kept` cuts the matches to the limit from the end `$order` names, and `matched` counts
/// every match, so the caller learns how many the limit left out.
macro_rules! list_sql {
    ($order:literal, $columns:expr, $join:expr) => {
        concat!(
            "WITH RECURSIVE
             upthread(flag, id) AS (
                 SELECT 'upthread', ?5 WHERE ?5 IS NOT NULL
                 UNION SELECT 'thread', ?7 WHERE ?7 IS NOT NULL
                 UNION SELECT upthread.flag, messages.parent FROM messages
                       JOIN upthread ON messages.id = upthread.id
                       WHERE messages.parent IS NOT NULL),
             downthread(flag, id) AS (
                 SELECT 'downthread', ?6 WHERE ?6 IS NOT NULL
                 UNION SELECT 'thread', ?7 WHERE ?7 IS NOT NULL
                 UNION SELECT downthread.flag, messages.id FROM messages
                       JOIN downthread ON messages.parent = downthread.id),
             kept(seq, matched) AS (
                 SELECT seq, count(*) OVER () FROM messages
                 WHERE (?1 IS NULL OR sender = ?1)
                   AND (?2 IS NULL OR EXISTS (
                        SELECT 1 FROM deliveries
                        WHERE deliveries.seq = messages.seq AND deliveries.name = ?2
                          AND (?9 IS NULL
                               OR deliveries.state IN (SELECT value FROM json_each(?9)))))
                   AND (?3 IS NULL OR seq > (SELECT seq FROM messages WHERE id = ?3))
                   AND (?4 IS NULL OR seq < (SELECT seq FROM messages WHERE id = ?4))
                   AND (?5 IS NULL OR id IN (SELECT id FROM upthread WHERE flag = 'upthread'))
                   AND (?6 IS NULL OR id IN (SELECT id FROM downthread WHERE flag = 'downthread'))
                   AND (?7 IS NULL
                        OR id IN (SELECT id FROM upthread WHERE flag = 'thread')
                        OR id IN (SELECT id FROM downthread WHERE flag = 'thread'))
                 ORDER BY seq ",
            $order,
            " LIMIT coalesce(?8, -1)) ",
            select_message!(
                receiver_names!(),
                concat!(
                    ", kept.matched",
                    $columns,
                    " FROM kept JOIN messages ON messages.seq = kept.seq",
                    $join,
                    " ORDER BY messages.seq"
                )
            )
        )
    };
}

const LIST_OLDEST_SQL: &str = list_sql!("ASC", "", "");
const LIST_NEWEST_SQL: &str = list_sql!("DESC", "", "");

// `inbox list` also reads the one Delivery of each Message that ?2 names, which the filter on
// ?2 and ?9 has already shown is there and in a state asked for.
macro_rules! inbox_columns {
    () => {
        ", mine.name AS delivery_receiver, mine.state AS delivery_state, \
         mine.state_changed_at AS delivery_changed_at"
    };
}
macro_rules! inbox_join {
    () => {
        " JOIN deliveries AS mine ON mine.seq = messages.seq AND mine.name = ?2"
    };
}
const INBOX_LIST_OLDEST_SQL: &str = list_sql!("ASC", inbox_columns!(), inbox_join!());
const INBOX_LIST_NEWEST_SQL: &str = list_sql!("DESC", inbox_columns!(), inbox_join!());

// These tests pin the rule the Store module decides that the shared Store behaviour suite cannot
// reach: show and list refuse a stored blank subject, reporting the Store could not be read with
// the malformed value as the cause. They go through the Store trait, never the command line; the
// blank subject is written at the database because the CLI never stores one.
#[cfg(test)]
mod rule_tests {
    use snailbox::listing::Limit;
    use snailbox_store_tests::unfiltered;

    use super::*;
    use crate::test_folder::TempFolder;

    #[test]
    fn show_and_list_refuse_a_stored_blank_subject() {
        let stored_id = "abcdef01-3333-4333-8333-333333333333";
        let expected = "the subject is blank";

        for blank in ["", "  ", "\t"] {
            let folder = TempFolder::new("blank-stored-subject");
            let store = SqliteStore::open(folder.path()).expect("the Store opens");
            store
                .connection
                .execute(
                    "INSERT INTO messages
                         (id, idempotency_key, fingerprint, sender, subject, body, created_at,
                          parent)
                     VALUES (?1, 'k', zeroblob(32), 'alice', ?2, NULL, '2026-11-27T00:00:00Z',
                             NULL)",
                    [stored_id, blank],
                )
                .expect("the Message is stored");
            store
                .connection
                .execute(
                    "INSERT INTO deliveries (seq, position, name, state, state_changed_at)
                     SELECT seq, 0, 'bob', 'unread', created_at FROM messages WHERE id = ?1",
                    [stored_id],
                )
                .expect("the Delivery is stored");

            let shown = store
                .show(&stored_id[..8].parse().expect("a prefix"))
                .expect_err("show refuses");
            let listed = store
                .list(None, &unfiltered(Limit::default()))
                .expect_err("list refuses");

            for (command, error) in [("show", shown), ("list", listed)] {
                let StoreError::Unavailable { cause } = &error else {
                    panic!("{command} of {blank:?} refused for another reason: {error}");
                };
                assert_eq!(
                    cause.to_string(),
                    "the Store holds a malformed value",
                    "{command} of {blank:?}"
                );
                let reason = cause.source().expect("a malformed value says why");
                assert!(
                    reason.to_string().contains(expected),
                    "{command} of {blank:?}: {reason}"
                );
            }
        }
    }
}

// These tests pin the schema's guarantees: a Store refuses a row whose REFERENCES name nothing
// and a second Delivery for one Message and name, and matches and searches ids as the schema
// comment says. The foreign-key tests pin the guarantee, not the foreign_keys pragma
// SqliteStore::open sets: on rusqlite's `bundled` build, which defaults the pragma on, they pass
// without it too. They test at the database because the CLI never writes such a row. The
// remaining tests pin how a time and a `Json` parameter bind, that a repeated `create` is
// decided by the stored fingerprint alone, and that only an Idempotency key conflict is absorbed
// by the insert: an id kept under another key fails it.
#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_folder::TempFolder;

    fn assert_foreign_key_refused(result: rusqlite::Result<usize>) {
        let error = result.expect_err("the insert is refused");
        assert!(
            error.to_string().contains("FOREIGN KEY constraint failed"),
            "the insert failed for another reason: {error}"
        );
    }

    #[test]
    fn a_message_whose_parent_names_no_message_is_refused() {
        let folder = TempFolder::new("fk-parent");
        let store = SqliteStore::open(folder.path()).expect("the Store opens");

        let result = store.connection.execute(
            "INSERT INTO messages
                 (id, idempotency_key, fingerprint, sender, subject, body, created_at, parent)
             VALUES ('33333333-3333-4333-8333-333333333333', 'k', zeroblob(32), 'alice', 'hi', NULL,
                     '2026-11-27T00:00:00Z', 'no-such-id')",
            [],
        );

        assert_foreign_key_refused(result);
    }

    const STORED_ID: &str = "abcdef01-3333-4333-8333-333333333333";

    fn store_holding_one_message(name: &str) -> (TempFolder, SqliteStore) {
        let folder = TempFolder::new(name);
        let store = SqliteStore::open(folder.path()).expect("the Store opens");
        store
            .connection
            .execute(
                "INSERT INTO messages
                     (id, idempotency_key, fingerprint, sender, subject, body, created_at, parent)
                 VALUES (?1, 'k', zeroblob(32), 'alice', 'hi', NULL, '2026-11-27T00:00:00Z', NULL)",
                [STORED_ID],
            )
            .expect("the Message is stored");
        (folder, store)
    }

    #[test]
    fn the_id_column_matches_a_prefix_bound_as_typed_in_either_letter_case() {
        let (_folder, store) = store_holding_one_message("nocase-prefix");

        for typed in ["ABCDEF01-33", "abcdef01-33", "AbCdEf01-33"] {
            let ids: Vec<String> = store
                .connection
                .prepare(RESOLVE_ID_SQL)
                .expect("the query prepares")
                .query_map([typed], |row| row.get("id"))
                .expect("the query runs")
                .collect::<rusqlite::Result<_>>()
                .expect("the rows read");

            assert_eq!(ids, [STORED_ID], "{typed} did not match");
        }
    }

    // Under NOCASE the unique index on id is built with the column's collation, so the range
    // still searches it rather than scanning the table.
    #[test]
    fn the_prefix_range_searches_the_unique_index_on_id() {
        let (_folder, store) = store_holding_one_message("prefix-plan");

        let id_indexes: Vec<String> = store
            .connection
            .prepare(
                "SELECT list.name FROM pragma_index_list('messages') AS list
                 JOIN pragma_index_info(list.name) AS info ON info.name = 'id'",
            )
            .expect("the index lookup prepares")
            .query_map([], |row| row.get("name"))
            .expect("the index lookup runs")
            .collect::<rusqlite::Result<_>>()
            .expect("the rows read");
        assert!(!id_indexes.is_empty(), "no index on id");

        let plan: Vec<String> = store
            .connection
            .prepare(&format!("EXPLAIN QUERY PLAN {RESOLVE_ID_SQL}"))
            .expect("the plan prepares")
            .query_map(["ABCDEF01"], |row| row.get("detail"))
            .expect("the plan runs")
            .collect::<rusqlite::Result<_>>()
            .expect("the rows read");

        assert!(
            plan.iter().any(|step| step.starts_with("SEARCH messages")
                && id_indexes.iter().any(|index| step.contains(index.as_str()))),
            "the prefix range did not search the unique index on id: {plan:?}"
        );
    }

    const INSERT_DELIVERY_SQL: &str =
        "INSERT INTO deliveries (seq, position, name, state, state_changed_at)
         VALUES (?1, ?2, 'bob', 'unread', '2026-11-27T00:00:00Z')";

    #[test]
    fn a_delivery_for_a_message_that_is_not_stored_is_refused() {
        let folder = TempFolder::new("fk-delivery");
        let store = SqliteStore::open(folder.path()).expect("the Store opens");

        let result = store.connection.execute(INSERT_DELIVERY_SQL, [999, 0]);

        assert_foreign_key_refused(result);
    }

    /// A Message from alice to bob with no body.
    fn to_bob() -> NewMessage {
        NewMessage {
            sender: Name::try_from("alice".to_owned()).expect("a valid name"),
            receivers: vec![Name::try_from("bob".to_owned()).expect("a valid name")]
                .try_into()
                .expect("one Receiver is named once"),
            subject: "hi".parse().expect("the subject is not blank"),
            body: None,
            reply_to: None,
        }
    }

    #[test]
    fn a_time_is_written_as_whole_second_rfc3339_utc() {
        let folder = TempFolder::new("time-bind");
        let mut store = SqliteStore::open(folder.path()).expect("the Store opens");
        let at = DateTime::parse_from_rfc3339("2026-11-27T01:02:03.987654+09:00")
            .expect("the time parses")
            .with_timezone(&Utc);

        store
            .insert_message(
                &IdempotencyKey::random(),
                &MessageId::random(),
                None,
                &to_bob(),
                &at,
            )
            .expect("the Message is stored");

        let created_at: String = store
            .connection
            .query_row("SELECT created_at FROM messages", [], |row| {
                row.get("created_at")
            })
            .expect("the time reads as text");
        assert_eq!(created_at, "2026-11-26T16:02:03Z");
    }

    // The stored content is left as it was and only the fingerprint changed, so the refusal can
    // come from nothing but the fingerprint comparison.
    #[test]
    fn a_repeat_whose_stored_fingerprint_differs_is_refused_though_its_fields_match() {
        let folder = TempFolder::new("fingerprint-decides");
        let mut store = SqliteStore::open(folder.path()).expect("the Store opens");
        let key: IdempotencyKey = "k-1".parse().expect("the key is not blank");
        store
            .create(&key, &to_bob())
            .expect("the Message is stored");
        store
            .connection
            .execute("UPDATE messages SET fingerprint = zeroblob(32)", [])
            .expect("the fingerprint is overwritten");

        let error = store
            .create(&key, &to_bob())
            .expect_err("the repeat is refused");

        assert!(
            matches!(error, StoreError::KeyUsedForOtherContent { .. }),
            "the repeat was refused for another reason: {error}"
        );
    }

    // ON CONFLICT names only idempotency_key, so an id already kept under another key fails the
    // insert rather than being absorbed as a repeat, and the transaction writes nothing.
    #[test]
    fn an_insert_whose_id_is_kept_under_another_key_fails_and_writes_nothing() {
        let (_folder, mut store) = store_holding_one_message("id-collision");
        let taken: MessageId = STORED_ID.parse().expect("a valid id");

        let error = store
            .insert_message(&IdempotencyKey::random(), &taken, None, &to_bob(), &now())
            .err()
            .expect("the insert is refused");

        assert!(
            error
                .to_string()
                .contains("UNIQUE constraint failed: messages.id"),
            "the insert failed for another reason: {error}"
        );
        let (messages, deliveries): (i64, i64) = store
            .connection
            .query_row(
                "SELECT (SELECT count(*) FROM messages) AS messages,
                        (SELECT count(*) FROM deliveries) AS deliveries",
                [],
                |row| Ok((row.get("messages")?, row.get("deliveries")?)),
            )
            .expect("the counts read");
        assert_eq!(
            (messages, deliveries),
            (1, 0),
            "the refused insert wrote rows"
        );
    }

    #[test]
    fn a_second_delivery_for_the_same_message_and_name_is_refused() {
        let (_folder, store) = store_holding_one_message("unique-delivery");
        let seq: i64 = store
            .connection
            .query_row("SELECT seq FROM messages", [], |row| row.get("seq"))
            .expect("the Message's seq reads");
        store
            .connection
            .execute(INSERT_DELIVERY_SQL, [seq, 0])
            .expect("the first Delivery is stored");

        let error = store
            .connection
            .execute(INSERT_DELIVERY_SQL, [seq, 1])
            .expect_err("the second Delivery is refused");

        assert!(
            error
                .to_string()
                .contains("UNIQUE constraint failed: deliveries.seq, deliveries.name"),
            "the insert failed for another reason: {error}"
        );
    }

    #[test]
    fn a_value_that_does_not_serialize_fails_the_bind_instead_of_panicking() {
        let folder = TempFolder::new("json-bind");
        let store = SqliteStore::open(folder.path()).expect("the Store opens");
        // serde_json writes only string map keys, so a byte-vector key is refused.
        let unserializable = std::collections::BTreeMap::from([(vec![1_u8], 1_u8)]);

        let error = store
            .connection
            .query_row("SELECT ?1", params![Json(unserializable)], |row| {
                row.get::<_, String>(0)
            })
            .expect_err("the bind is refused");

        assert!(
            matches!(error, rusqlite::Error::ToSqlConversionFailure(_)),
            "the bind failed for another reason: {error:?}"
        );
        assert!(
            error.to_string().contains("key must be a string"),
            "the error does not say why: {error}"
        );
    }
}
