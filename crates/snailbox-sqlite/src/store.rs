//! The Store, kept in a SQLite database file: the Messages it keeps, and the operations
//! snailbox offers on them. How the values of the snailbox crate's message module sit in its
//! columns is the private submodule `columns`.

mod columns;

use std::path::{Path, PathBuf};
use std::time::Duration;

use chrono::{DateTime, SecondsFormat, Utc};
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};
use rusqlite::{params, Connection, OptionalExtension, Row, TransactionBehavior};
use serde::de::DeserializeOwned;
use snailbox::listing::{Cursor, LeftOut, Limit, ListEntry, Listing};
use snailbox::message::{
    Delivery, DeliveryState, IdPrefix, InboxEntry, Message, MessageId, Name, NewMessage,
    ShownMessage,
};

use crate::location::{self, LocationError};
use columns::{from_text_column, Text};

type Result<T, E = StoreError> = std::result::Result<T, E>;

const DATABASE_FILE: &str = "store.sqlite3";

// Several agents may write to one Store at once, each in its own process; SQLite lets one
// write at a time, so the others wait up to this long for the lock rather than fail. Set here
// rather than left to rusqlite's default so the guarantee does not move with the dependency.
const WRITER_WAIT: Duration = Duration::from_secs(30);

// `seq` is the Store's own sequence number (ADR 0001), assigned by the insert itself.
// AUTOINCREMENT keeps it from ever reusing a number, so a Message stored later always sorts
// later. `created_at` is RFC 3339 text in UTC, since SQLite has no date type. The indexes are
// IF NOT EXISTS, as the tables are, since Store::open runs this on every open: a database file
// missing an index gains it then; without the one on parent each Downthread step of a thread
// filter scans the table. SQLite enforces the REFERENCES clauses per connection, only where
// foreign_keys is on. Store::open sets it on each connection it opens, before any transaction,
// since inside one SQLite ignores the pragma; setting it keeps them enforced whatever the
// build default is (snailbox-8ly.1.22). A connection opened another way enforces them only if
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
// `state_changed_at` RFC 3339 text in UTC, like `created_at`.
const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS messages (
        seq        INTEGER PRIMARY KEY AUTOINCREMENT,
        id         TEXT NOT NULL UNIQUE COLLATE NOCASE,
        sender     TEXT NOT NULL,
        subject    TEXT NOT NULL,
        body       TEXT,
        created_at TEXT NOT NULL,
        parent     TEXT REFERENCES messages (id)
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

pub struct Store {
    connection: Connection,
}

/// How a Store operation failed, split by what a caller can act on. A variant's message leaves
/// out its cause, which is its `source`, so a caller printing the whole chain prints each once.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// No Message has an id starting with `prefix`, which `argument` gave.
    #[error("no Message has an id starting with {prefix}")]
    NoMessage {
        argument: IdArgument,
        prefix: IdPrefix,
    },
    /// Several Messages have an id starting with `prefix`; `ids` holds them all.
    #[error(
        "the id prefix {prefix} matches several Messages:\n{}\n\
         give more characters of the id to pick one",
        ids.iter().map(MessageId::to_string).collect::<Vec<_>>().join("\n")
    )]
    SeveralMessages {
        prefix: IdPrefix,
        ids: Vec<MessageId>,
    },
    /// The Message `id` names has no Delivery for `receiver`.
    #[error("Message {id} has no Delivery for {receiver}")]
    NoDelivery { id: MessageId, receiver: Name },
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
    /// `InboxMut::mark` could not check or write the Deliveries.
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
impl From<rusqlite::Error> for StoreError {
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

/// The arguments that name a Message by id or prefix: the `ListFilter` id fields, the Message
/// `show` prints, the Messages `inbox read`, `archive` and `unread` mark and the parent a new
/// Message replies to.
#[derive(Debug, Clone, Copy)]
pub enum IdArgument {
    After,
    Before,
    Upthread,
    Downthread,
    Thread,
    Show,
    Mark,
    ReplyTo,
}

impl Store {
    /// Opens the Store in `folder`, creating the folder and database on first use.
    pub fn open(folder: &Path) -> Result<Self> {
        location::ensure_folder(folder)?;
        let path = folder.join(DATABASE_FILE);
        location::ensure_private_file(&path)?;
        let connection =
            Connection::open(&path).map_err(|source| StoreError::Open { path, source })?;
        set_up(&connection).map_err(StoreError::SetUp)?;
        Ok(Self { connection })
    }

    /// Stores `new` with a fresh id and the current time, and returns the id.
    pub fn create(&mut self, new: &NewMessage) -> Result<MessageId> {
        let parent = self.full_id_of(&new.reply_to, IdArgument::ReplyTo)?;
        let id = MessageId::random();
        self.insert_message(&id, parent.as_ref(), new, &now())
            .map_err(StoreError::StoreMessage)?;
        Ok(id)
    }

    /// Opens a write transaction. Immediate makes the lock point explicit: the write lock is
    /// taken at BEGIN, where a busy writer waits out WRITER_WAIT.
    fn begin_write(&mut self) -> rusqlite::Result<rusqlite::Transaction<'_>> {
        self.connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
    }

    /// Writes the Message `new` under `id` and its Deliveries in one transaction.
    fn insert_message(
        &mut self,
        id: &MessageId,
        parent: Option<&MessageId>,
        new: &NewMessage,
        created_at: &DateTime<Utc>,
    ) -> rusqlite::Result<()> {
        let transaction = self.begin_write()?;
        transaction.execute(
            "INSERT INTO messages (id, sender, subject, body, created_at, parent)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                Text(id),
                Text(&new.sender),
                Text(&new.subject),
                new.body,
                StoredTime(*created_at),
                parent.map(Text)
            ],
        )?;
        let seq = transaction.last_insert_rowid();
        // Receivers serialize as an array of strings, which serde_json writes to a String
        // without fail: it errs only on a map key that is not a string or an impl that errs.
        let receivers = serde_json::to_string(&new.receivers).expect("a list of names serializes");
        transaction.execute(
            INSERT_DELIVERIES_SQL,
            params![
                seq,
                receivers,
                Text(DeliveryState::Unread),
                StoredTime(*created_at)
            ],
        )?;
        transaction.commit()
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
        // As in `insert_message`: an array of strings serializes to a String without fail.
        let ids_json = serde_json::to_string(ids).expect("a list of ids serializes");
        let without_delivery: Option<MessageId> = transaction
            .query_row(
                FIND_WITHOUT_DELIVERY_SQL,
                params![ids_json, Text(receiver)],
                |row| row.text("value"),
            )
            .optional()?;
        if let Some(id) = without_delivery {
            return Ok(MarkOutcome::NoDelivery(id));
        }
        transaction.execute(
            MARK_DELIVERIES_SQL,
            params![
                ids_json,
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
        let mut statement = self.connection.prepare(RESOLVE_SQL)?;
        let matches = statement
            .query_and_then([prefix.as_str()], ShownMessage::from_row)?
            .collect::<Result<Vec<_>>>()?;
        one_of(prefix, argument, matches)
    }

    /// `resolve` for the id alone, read by `RESOLVE_ID_SQL`, which loads no Message body or
    /// Receiver.
    fn resolve_id(&self, prefix: &IdPrefix, argument: IdArgument) -> Result<MessageId> {
        let mut statement = self.connection.prepare(RESOLVE_ID_SQL)?;
        let ids = statement
            .query_map([prefix.as_str()], |row| row.text("id"))?
            .collect::<rusqlite::Result<Vec<MessageId>>>()?;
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

    /// The Message whose id is, or is the only one to start with, `prefix`; fails when no
    /// Message does or several do. It reads each Receiver's Delivery and writes nothing.
    pub fn show(&self, prefix: &IdPrefix) -> Result<ShownMessage> {
        self.resolve(prefix, IdArgument::Show)
    }

    /// `receiver`'s Inbox in this Store, to list; it borrows the Store shared and writes nothing.
    pub fn inbox<'a>(&'a self, receiver: &'a Name) -> Inbox<'a> {
        Inbox {
            store: self,
            receiver,
        }
    }

    /// `receiver`'s Inbox in this Store, to mark; it borrows the Store mutably because marking
    /// writes.
    pub fn inbox_mut<'a>(&'a mut self, receiver: &'a Name) -> InboxMut<'a> {
        InboxMut {
            store: self,
            receiver,
        }
    }

    /// The Messages matching `filter` that have `to` among their Receivers when `to` is given,
    /// in the order this Store stored them, oldest first (ADR 0001); creation time plays no part
    /// in the order. When the limit cuts the matches, the oldest are kept if `after` is given
    /// and the newest otherwise, and the listing says what was left out and where to continue.
    pub fn list(&self, to: Option<&Name>, filter: &ListFilter) -> Result<Listing> {
        self.list_entries(
            [LIST_OLDEST_SQL, LIST_NEWEST_SQL],
            &ReceiverScope {
                receiver: to,
                states: &[],
            },
            filter,
        )
    }

    /// Runs the listing query in `sql` (`[oldest, newest]`, by the end the limit keeps), narrowed
    /// to `scope`, and reads each row as an `E`.
    fn list_entries<E: ListEntry + FromRow>(
        &self,
        sql: [&str; 2],
        scope: &ReceiverScope,
        filter: &ListFilter,
    ) -> Result<Listing<E>> {
        let after = self.full_id_of(&filter.after, IdArgument::After)?;
        let before = self.full_id_of(&filter.before, IdArgument::Before)?;
        let upthread = self.full_id_of(&filter.upthread, IdArgument::Upthread)?;
        let downthread = self.full_id_of(&filter.downthread, IdArgument::Downthread)?;
        let thread = self.full_id_of(&filter.thread, IdArgument::Thread)?;
        let paging_forward = after.is_some();
        let [oldest, newest] = sql;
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

/// Of a Receiver: all of that Receiver's Deliveries in the Store.
///
/// `Store::inbox` hands out an Inbox for one Receiver, which only reads.
pub struct Inbox<'a> {
    store: &'a Store,
    receiver: &'a Name,
}

impl Inbox<'_> {
    /// The Messages with a Delivery for this Receiver that match `filter`, each with that
    /// Delivery's state and the time it last changed, ordered, limited and cut as `Store::list`
    /// does. A Delivery whose state is not among `states` is passed over before the limit
    /// applies; no `states` passes over none.
    pub fn list(
        &self,
        states: &[DeliveryState],
        filter: &ListFilter,
    ) -> Result<Listing<InboxEntry>> {
        self.store.list_entries(
            [INBOX_LIST_OLDEST_SQL, INBOX_LIST_NEWEST_SQL],
            &ReceiverScope {
                receiver: Some(self.receiver),
                states,
            },
            filter,
        )
    }
}

/// A Receiver's Inbox held through a mutable borrow of the Store, for marking; it has no list.
/// `Store::inbox_mut` hands it out.
pub struct InboxMut<'a> {
    store: &'a mut Store,
    receiver: &'a Name,
}

impl InboxMut<'_> {
    /// Sets this Receiver's Delivery of each Message `prefixes` name to `state`, all or none:
    /// every prefix is resolved and every Message checked for a Delivery to this Receiver before
    /// one transaction writes. A Delivery already in `state` keeps its change time.
    pub fn mark(&mut self, state: DeliveryState, prefixes: &[IdPrefix]) -> Result<()> {
        let receiver = self.receiver;
        let ids = prefixes
            .iter()
            .map(|prefix| self.store.resolve_id(prefix, IdArgument::Mark))
            .collect::<Result<Vec<_>>>()?;
        let outcome = self
            .store
            .write_marks(receiver, &ids, state, &now())
            .map_err(StoreError::MarkDeliveries)?;
        match outcome {
            MarkOutcome::NoDelivery(id) => Err(StoreError::NoDelivery {
                id,
                receiver: receiver.clone(),
            }),
            MarkOutcome::Marked => Ok(()),
        }
    }
}

/// What `Store::write_marks` did.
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
    fn from_row(row: &Row<'_>) -> Result<Self>;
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
    fn from_row(row: &Row<'_>) -> Result<Self> {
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
    fn from_row(row: &Row<'_>) -> Result<Self> {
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

/// A column holding JSON that a query aggregates, read as `T`; JSON that does not read as `T`
/// fails with an error quoting the stored text and saying why.
struct Json<T>(T);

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
    fn states_json(&self) -> Option<String> {
        (!self.states.is_empty())
            .then(|| serde_json::to_string(self.states).expect("a list of states serializes"))
    }
}

/// Which Messages `list` and `inbox list` return; a field left `None` does not narrow the result.
pub struct ListFilter {
    /// Matches a Message whose Sender is this name.
    pub from: Option<Name>,
    /// Matches only Messages this Store stored after the Message with this id or prefix.
    pub after: Option<IdPrefix>,
    /// Matches only Messages this Store stored before the Message with this id or prefix.
    pub before: Option<IdPrefix>,
    /// Matches only the Message with this id or prefix and the Messages it replies to, at any
    /// depth.
    pub upthread: Option<IdPrefix>,
    /// Matches only the Message with this id or prefix and the Replies beneath it, at any
    /// depth.
    pub downthread: Option<IdPrefix>,
    /// Matches only the Message with this id or prefix with everything upthread and downthread
    /// of it.
    pub thread: Option<IdPrefix>,
    /// The most Messages to return.
    pub limit: Limit,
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

#[cfg(test)]
mod test_folder {
    use std::path::Path;

    /// A folder under the temp directory for one test's Store, removed on drop.
    pub struct TempFolder(std::path::PathBuf);

    impl TempFolder {
        pub fn new(name: &str) -> Self {
            let folder =
                std::env::temp_dir().join(format!("snailbox-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&folder);
            Self(folder)
        }

        pub fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempFolder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

#[cfg(test)]
mod test_filter {
    use super::{Limit, ListFilter};

    /// A filter that names no Message and keeps `limit`.
    pub fn unfiltered(limit: Limit) -> ListFilter {
        ListFilter {
            from: None,
            after: None,
            before: None,
            upthread: None,
            downthread: None,
            thread: None,
            limit,
        }
    }
}

// These tests pin the rules the Store module decides: a listing returns the most recent Messages
// up to the limit it is given (Limit's default of 50 is decided in snailbox::listing), and show and
// list refuse a stored blank subject. They go through the module's public types, never the
// command line; the blank subject is written at the database because the CLI never stores one.
#[cfg(test)]
mod rule_tests {
    use super::test_filter::unfiltered;
    use super::test_folder::TempFolder;
    use super::*;

    fn name(text: &str) -> Name {
        text.parse().expect("the name is not blank")
    }

    fn store_messages(store: &mut Store, count: usize) -> Vec<String> {
        (0..count)
            .map(|_| {
                store
                    .create(&NewMessage {
                        sender: name("alice"),
                        receivers: vec![name("bob")]
                            .try_into()
                            .expect("one Receiver is named once"),
                        subject: "hi".parse().expect("the subject is not blank"),
                        body: None,
                        reply_to: None,
                    })
                    .expect("the Message is stored")
                    .to_string()
            })
            .collect()
    }

    #[test]
    fn a_listing_keeps_the_most_recent_messages_up_to_its_limit() {
        let folder = TempFolder::new("limit-cut");
        let mut store = Store::open(folder.path()).expect("the Store opens");
        let stored = store_messages(&mut store, 5);
        let limit: Limit = "3".parse().expect("3 is a limit");

        let listing = store.list(None, &unfiltered(limit)).expect("lists");

        let listed: Vec<String> = listing
            .entries
            .iter()
            .map(|entry| entry.as_ref().to_string())
            .collect();
        assert_eq!(listed, stored[2..]);
        assert_eq!(listing.left_out.expect("two were left out").count, 2);
    }

    #[test]
    fn show_and_list_refuse_a_stored_blank_subject() {
        let stored_id = "abcdef01-3333-4333-8333-333333333333";
        let expected = "the subject is blank";

        for blank in ["", "  ", "\t"] {
            let folder = TempFolder::new("blank-stored-subject");
            let store = Store::open(folder.path()).expect("the Store opens");
            store
                .connection
                .execute(
                    "INSERT INTO messages (id, sender, subject, body, created_at, parent)
                     VALUES (?1, 'alice', ?2, NULL, '2026-11-27T00:00:00Z', NULL)",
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
                .err()
                .expect("show refuses");
            let listed = store
                .list(None, &unfiltered(Limit::default()))
                .err()
                .expect("list refuses");

            for (command, error) in [("show", shown), ("list", listed)] {
                let StoreError::Malformed { cause } = &error else {
                    panic!("{command} of {blank:?} refused for another reason: {error}");
                };
                assert!(
                    cause.to_string().contains(expected),
                    "{command} of {blank:?}: {cause}"
                );
            }
        }
    }
}

// These tests pin the schema's guarantees: a Store refuses a row whose REFERENCES name nothing
// and a second Delivery for one Message and name, and matches and searches ids as the schema
// comment says. The foreign-key tests pin the guarantee, not the foreign_keys pragma
// Store::open sets: on rusqlite's `bundled` build, which defaults the pragma on, they pass
// without it too. They test at the database because the CLI never writes such a row.
#[cfg(test)]
mod tests {
    use super::test_filter::unfiltered;
    use super::test_folder::TempFolder;
    use super::*;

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
        let store = Store::open(folder.path()).expect("the Store opens");

        let result = store.connection.execute(
            "INSERT INTO messages (id, sender, subject, body, created_at, parent)
             VALUES ('33333333-3333-4333-8333-333333333333', 'alice', 'hi', NULL,
                     '2026-11-27T00:00:00Z', 'no-such-id')",
            [],
        );

        assert_foreign_key_refused(result);
    }

    const STORED_ID: &str = "abcdef01-3333-4333-8333-333333333333";

    fn store_holding_one_message(name: &str) -> (TempFolder, Store) {
        let folder = TempFolder::new(name);
        let store = Store::open(folder.path()).expect("the Store opens");
        store
            .connection
            .execute(
                "INSERT INTO messages (id, sender, subject, body, created_at, parent)
                 VALUES (?1, 'alice', 'hi', NULL, '2026-11-27T00:00:00Z', NULL)",
                [STORED_ID],
            )
            .expect("the Message is stored");
        (folder, store)
    }

    #[test]
    fn an_inbox_lists_through_a_shared_borrow_of_the_store() {
        let (_folder, store) = store_holding_one_message("inbox-shared");
        store
            .connection
            .execute(
                "INSERT INTO deliveries (seq, position, name, state, state_changed_at)
                 SELECT seq, 0, 'bob', 'unread', created_at FROM messages WHERE id = ?1",
                [STORED_ID],
            )
            .expect("the Delivery is stored");
        let receiver = Name::try_from("bob".to_owned()).expect("a valid name");

        let listing = store
            .inbox(&receiver)
            .list(&[], &unfiltered(Limit::default()))
            .expect("the Inbox lists");

        let listed: Vec<String> = listing
            .entries
            .iter()
            .map(|entry| entry.as_ref().to_string())
            .collect();
        assert_eq!(listed, [STORED_ID]);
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
        let store = Store::open(folder.path()).expect("the Store opens");

        let result = store.connection.execute(INSERT_DELIVERY_SQL, [999, 0]);

        assert_foreign_key_refused(result);
    }

    #[test]
    fn a_time_is_written_as_whole_second_rfc3339_utc() {
        let folder = TempFolder::new("time-bind");
        let mut store = Store::open(folder.path()).expect("the Store opens");
        let at = DateTime::parse_from_rfc3339("2026-11-27T01:02:03.987654+09:00")
            .expect("the time parses")
            .with_timezone(&Utc);
        let new = NewMessage {
            sender: Name::try_from("alice".to_owned()).expect("a valid name"),
            receivers: vec![Name::try_from("bob".to_owned()).expect("a valid name")]
                .try_into()
                .expect("one Receiver is named once"),
            subject: "hi".parse().expect("the subject is not blank"),
            body: None,
            reply_to: None,
        };

        store
            .insert_message(&MessageId::random(), None, &new, &at)
            .expect("the Message is stored");

        let created_at: String = store
            .connection
            .query_row("SELECT created_at FROM messages", [], |row| {
                row.get("created_at")
            })
            .expect("the time reads as text");
        assert_eq!(created_at, "2026-11-26T16:02:03Z");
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
}
