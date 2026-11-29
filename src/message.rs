//! A Message, its id, its Receivers and their Deliveries (`DeliveryState`, `Delivery`, and the
//! `InboxEntry` that pairs a Message with one Receiver's Delivery), and the forms they print in:
//! `show`'s text and JSON, `list`'s one-line text and the JSON object `list --json` holds per
//! Message, and the line and JSON object `inbox list` prints per entry. Its values (`Name`,
//! `Subject`, `Body`, `IdPrefix`, `MessageId`, `DeliveryState`, `Receivers`) each refuse a text
//! or list they cannot hold with an `InvalidValue`.

use std::collections::HashSet;
use std::fmt;

use chrono::{DateTime, Local, SecondsFormat, Utc};
use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};
use serde::{Deserialize, Serialize, Serializer};
use uuid::Uuid;

use crate::listing::ListEntry;

/// Why a text or list is not one of this module's values.
#[derive(Debug, thiserror::Error)]
pub enum InvalidValue {
    #[error("the name is blank; give a name")]
    BlankName,
    #[error("the subject is blank; give a subject")]
    BlankSubject,
    #[error("an id prefix cannot be empty")]
    EmptyIdPrefix,
    #[error("{0} is not a Delivery state")]
    NotADeliveryState(String),
    /// Transparent, so its text is uuid's own, which a malformed stored id is reported with.
    #[error(transparent)]
    NotAMessageId(#[from] uuid::Error),
    #[error("the body is empty; give a body or leave the body out")]
    EmptyBody,
    /// A new Message's Receivers include this name more than once.
    #[error("{0} is named more than once among the Receivers")]
    RepeatedReceiver(Name),
}

/// A Message's id: a random UUID version 4 that snailbox generates (ADR 0001).
#[derive(Clone, Debug)]
pub struct MessageId(Uuid);

impl MessageId {
    pub fn random() -> Self {
        Self(Uuid::new_v4())
    }

    /// The first eight characters of the id, which `list` prints.
    pub fn short(&self) -> String {
        self.to_string()[..8].to_owned()
    }
}

impl fmt::Display for MessageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.hyphenated().fmt(f)
    }
}

impl std::str::FromStr for MessageId {
    type Err = InvalidValue;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        Ok(Self(Uuid::parse_str(text)?))
    }
}

impl Serialize for MessageId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl ToSql for MessageId {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::from(self.to_string()))
    }
}

impl FromSql for MessageId {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        value
            .as_str()?
            .parse()
            .map_err(|error: InvalidValue| FromSqlError::Other(error.into()))
    }
}

/// The start of a Message's id as a person types it: a whole id or any non-empty prefix of
/// one. It holds the text as typed, which errors echo and queries bind unchanged: the Store's
/// id column is COLLATE NOCASE, so it matches whatever the letter case typed.
#[derive(Clone, Debug)]
pub struct IdPrefix(String);

impl IdPrefix {
    /// The text as typed, to bind in a query against the Store's id column.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for IdPrefix {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::str::FromStr for IdPrefix {
    type Err = InvalidValue;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text.is_empty() {
            Err(InvalidValue::EmptyIdPrefix)
        } else {
            Ok(Self(text.to_string()))
        }
    }
}

/// A Sender's or Receiver's name, which must hold something other than whitespace. Reading
/// one from the Store or from JSON applies the same rule. With `serde_json` it serializes as
/// its bare text, because serde_json writes a newtype struct as its field (another format may
/// wrap it), and `#[serde(transparent)]` cannot be combined with `try_from`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String")]
pub struct Name(String);

impl Name {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Name {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Whether `text` is empty or only whitespace, the test a Name and a Subject both refuse on.
fn is_blank(text: &str) -> bool {
    text.trim().is_empty()
}

impl std::str::FromStr for Name {
    type Err = InvalidValue;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if is_blank(text) {
            return Err(InvalidValue::BlankName);
        }
        Ok(Self(text.to_owned()))
    }
}

impl TryFrom<String> for Name {
    type Error = InvalidValue;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl ToSql for Name {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        self.0.to_sql()
    }
}

/// A text column read as `T`, the error `T` gives for a text it refuses becoming the column's
/// conversion error, which the Store reports as a malformed value.
pub(crate) fn from_text_column<T>(value: ValueRef<'_>) -> FromSqlResult<T>
where
    T: TryFrom<String>,
    T::Error: Into<Box<dyn std::error::Error + Send + Sync>>,
{
    String::column_result(value)?
        .try_into()
        .map_err(|error: T::Error| FromSqlError::Other(error.into()))
}

impl FromSql for Name {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        from_text_column(value)
    }
}

/// The subject of a Message, which must hold something other than whitespace. Reading a stored
/// Message applies the same rule, so a `show` or `list` that reads a blank stored subject fails,
/// saying the Store holds a malformed value.
#[derive(Clone, Debug)]
pub struct Subject(String);

impl Subject {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Subject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Serialize for Subject {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.0)
    }
}

impl std::str::FromStr for Subject {
    type Err = InvalidValue;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if is_blank(text) {
            return Err(InvalidValue::BlankSubject);
        }
        Ok(Self(text.to_owned()))
    }
}

impl TryFrom<String> for Subject {
    type Error = InvalidValue;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl ToSql for Subject {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        self.0.to_sql()
    }
}

impl FromSql for Subject {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        from_text_column(value)
    }
}

/// A `--body` text, which must not be empty: a stored empty body would differ from a Message
/// with no body. Any other text is kept as given, whitespace included.
#[derive(Clone, Debug)]
pub struct Body(String);

impl std::str::FromStr for Body {
    type Err = InvalidValue;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text.is_empty() {
            return Err(InvalidValue::EmptyBody);
        }
        Ok(Self(text.to_owned()))
    }
}

impl From<Body> for String {
    fn from(Body(text): Body) -> Self {
        text
    }
}

/// A new Message's Receivers in the order given, each named once; building one from names that
/// repeat fails with `InvalidValue::RepeatedReceiver` holding the first name given twice.
#[derive(Serialize)]
#[serde(transparent)]
pub struct Receivers(Vec<Name>);

impl TryFrom<Vec<Name>> for Receivers {
    type Error = InvalidValue;

    fn try_from(mut names: Vec<Name>) -> Result<Self, Self::Error> {
        let mut seen = HashSet::with_capacity(names.len());
        let repeated = names.iter().position(|name| !seen.insert(name));
        match repeated {
            Some(index) => Err(InvalidValue::RepeatedReceiver(names.swap_remove(index))),
            None => Ok(Self(names)),
        }
    }
}

/// What a creator supplies for a new Message; the Store adds the id and creation time.
pub struct NewMessage {
    pub sender: Name,
    pub receivers: Receivers,
    pub subject: Subject,
    pub body: Option<String>,
    /// The id, or a unique prefix of it, of the Message this one replies to.
    pub reply_to: Option<IdPrefix>,
}

/// Where a Delivery stands for its Receiver. It is kept, read and printed as the text
/// `as_str` gives.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(try_from = "String")]
pub enum DeliveryState {
    Unread,
    Read,
    Archived,
}

impl DeliveryState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Unread => "unread",
            Self::Read => "read",
            Self::Archived => "archived",
        }
    }
}

impl std::str::FromStr for DeliveryState {
    type Err = InvalidValue;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        match text {
            "unread" => Ok(Self::Unread),
            "read" => Ok(Self::Read),
            "archived" => Ok(Self::Archived),
            _ => Err(InvalidValue::NotADeliveryState(text.to_owned())),
        }
    }
}

impl TryFrom<String> for DeliveryState {
    type Error = InvalidValue;

    fn try_from(text: String) -> Result<Self, Self::Error> {
        text.parse()
    }
}

impl ToSql for DeliveryState {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::from(self.as_str()))
    }
}

impl FromSql for DeliveryState {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        from_text_column(value)
    }
}

/// A Message as it stands for one of its Receivers.
pub struct Delivery {
    pub receiver: Name,
    pub state: DeliveryState,
    pub state_changed_at: DateTime<Utc>,
}

/// A Message with the Delivery of it that `inbox list` found for one Receiver.
pub struct InboxEntry {
    pub message: ListedMessage,
    pub delivery: Delivery,
}

/// A stored Message, with one `R` per Receiver in the order they were given: a `ListedMessage`
/// or a `ShownMessage`.
pub struct Message<R> {
    pub id: MessageId,
    pub sender: Name,
    pub per_receiver: Vec<R>,
    pub subject: Subject,
    pub body: Option<String>,
    pub parent: Option<MessageId>,
    pub created_at: DateTime<Utc>,
}

/// A Message with only its Receivers' names, as `list` and `inbox list` read it.
pub type ListedMessage = Message<Name>;

/// A Message with each Receiver's Delivery, as `show` reads it.
pub type ShownMessage = Message<Delivery>;

/// `text` with each tab, carriage return and line feed replaced by a space; `to_list_line` uses it.
fn one_line(text: &str) -> String {
    text.replace(['\t', '\r', '\n'], " ")
}

/// `time` in the local time zone, which chrono reads from `TZ` or else the system setting.
fn local_time(time: DateTime<Utc>) -> impl fmt::Display {
    time.with_timezone(&Local).format("%Y-%m-%d %H:%M:%S %:z")
}

fn rfc3339_utc(time: DateTime<Utc>) -> String {
    time.to_rfc3339_opts(SecondsFormat::Secs, true)
}

impl<R> Message<R> {
    /// The fields `show --json` and `list --json` both print, with `to` the Receivers' names.
    fn header_json_value(&self, to: &[&Name]) -> serde_json::Value {
        serde_json::json!({
            "id": self.id,
            "from": self.sender,
            "to": to,
            "subject": self.subject,
            "created_at": rfc3339_utc(self.created_at),
        })
    }
}

impl ShownMessage {
    /// Header lines (with a `Parent:` line after `Subject:` for a Reply), then a blank line and
    /// the body when there is one. `To:` holds one line per Receiver with its Delivery state
    /// and the time that state was set. Times are in the local time zone.
    pub fn to_text(&self) -> String {
        let parent = self
            .parent
            .as_ref()
            .map(|parent| format!("Parent:   {parent}\n"))
            .unwrap_or_default();
        let to = self
            .per_receiver
            .iter()
            .map(|delivery| {
                format!(
                    "{} ({} since {})",
                    delivery.receiver,
                    delivery.state.as_str(),
                    local_time(delivery.state_changed_at)
                )
            })
            .collect::<Vec<_>>()
            .join("\n          ");
        let mut text = format!(
            "Id:       {}\nFrom:     {}\nTo:       {to}\nSubject:  {}\n{parent}Created:  {}\n",
            self.id,
            self.sender,
            self.subject,
            local_time(self.created_at),
        );
        if let Some(body) = &self.body {
            text.push('\n');
            text.push_str(body);
            text.push('\n');
        }
        text
    }

    /// One JSON object: the fields of `list --json`, `body` and `parent` (null when absent),
    /// and `deliveries`, one object per Receiver with `to`, `state` and `state_changed_at`.
    /// Times are RFC 3339 in UTC.
    pub fn to_json(&self) -> String {
        let names: Vec<&Name> = self.per_receiver.iter().map(|d| &d.receiver).collect();
        let mut value = self.header_json_value(&names);
        value["body"] = serde_json::json!(self.body);
        value["parent"] = serde_json::json!(self.parent);
        value["deliveries"] = self
            .per_receiver
            .iter()
            .map(|delivery| {
                serde_json::json!({
                    "to": delivery.receiver,
                    "state": delivery.state.as_str(),
                    "state_changed_at": rfc3339_utc(delivery.state_changed_at),
                })
            })
            .collect();
        value.to_string()
    }
}

impl ListEntry for ListedMessage {
    fn id(&self) -> &MessageId {
        &self.id
    }

    /// One line for `list`: the first eight characters of the id, the creation time, the
    /// Sender, the Receivers joined by commas and the subject, separated by tabs. A tab or line
    /// break inside the Sender, a Receiver or the subject prints as a space, so the line keeps
    /// its five fields.
    fn to_list_line(&self) -> String {
        let receivers: Vec<String> = self
            .per_receiver
            .iter()
            .map(|r| one_line(r.as_str()))
            .collect();
        format!(
            "{}\t{}\t{}\t{}\t{}",
            self.id.short(),
            local_time(self.created_at),
            one_line(self.sender.as_str()),
            receivers.join(","),
            one_line(self.subject.as_str())
        )
    }

    /// The object `list --json` holds per Message: the fields of `to_list_line`, with the full
    /// id and an RFC 3339 UTC `created_at`, and no `body`, `parent` or Delivery state.
    fn to_list_json_value(&self) -> serde_json::Value {
        self.header_json_value(&self.per_receiver.iter().collect::<Vec<_>>())
    }
}

impl ListEntry for InboxEntry {
    fn id(&self) -> &MessageId {
        &self.message.id
    }

    /// The line `list` prints for the Message, then the Delivery state and the time it last
    /// changed, in the local time zone, as two more tab-separated fields.
    fn to_list_line(&self) -> String {
        format!(
            "{}\t{}\t{}",
            self.message.to_list_line(),
            self.delivery.state.as_str(),
            local_time(self.delivery.state_changed_at)
        )
    }

    /// The object `list --json` holds for the Message, with `state` and `state_changed_at`
    /// (RFC 3339 UTC).
    fn to_list_json_value(&self) -> serde_json::Value {
        let mut value = self.message.to_list_json_value();
        value["state"] = serde_json::json!(self.delivery.state.as_str());
        value["state_changed_at"] = serde_json::json!(rfc3339_utc(self.delivery.state_changed_at));
        value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blank_name_is_refused() {
        for blank in ["", "  ", " \t"] {
            let error = blank.parse::<Name>().expect_err("a blank name is refused");

            assert!(matches!(error, InvalidValue::BlankName), "for {blank:?}");
            assert_eq!(
                error.to_string(),
                "the name is blank; give a name",
                "for {blank:?}"
            );
        }
    }

    #[test]
    fn a_blank_subject_is_refused() {
        let error = " "
            .parse::<Subject>()
            .expect_err("a blank subject is refused");

        assert!(matches!(error, InvalidValue::BlankSubject));
        assert_eq!(error.to_string(), "the subject is blank; give a subject");
    }

    #[test]
    fn an_empty_id_prefix_is_refused() {
        let error = ""
            .parse::<IdPrefix>()
            .expect_err("an empty prefix is refused");

        assert!(matches!(error, InvalidValue::EmptyIdPrefix));
        assert_eq!(error.to_string(), "an id prefix cannot be empty");
    }

    #[test]
    fn a_text_that_is_not_a_delivery_state_is_refused() {
        let error = "seen"
            .parse::<DeliveryState>()
            .expect_err("seen is not a state");

        assert!(matches!(&error, InvalidValue::NotADeliveryState(text) if text == "seen"));
        assert_eq!(error.to_string(), "seen is not a Delivery state");
    }

    #[test]
    fn a_text_that_is_not_a_message_id_says_what_uuid_refused() {
        let error = "not-an-id"
            .parse::<MessageId>()
            .expect_err("not-an-id is not a UUID");

        let refusal = uuid::Uuid::parse_str("not-an-id").expect_err("not-an-id is not a UUID");
        assert!(matches!(error, InvalidValue::NotAMessageId(_)));
        assert_eq!(error.to_string(), refusal.to_string());
    }

    #[test]
    fn an_empty_body_is_refused() {
        let error = "".parse::<Body>().expect_err("an empty body is refused");

        assert!(matches!(error, InvalidValue::EmptyBody));
        assert_eq!(
            error.to_string(),
            "the body is empty; give a body or leave the body out"
        );
    }

    #[test]
    fn a_body_is_kept_as_given() {
        let body: Body = " \n".parse().expect("the body is not empty");

        assert_eq!(String::from(body), " \n");
    }

    #[test]
    fn a_blank_name_is_refused_when_read_from_json() {
        let error = serde_json::from_str::<Vec<Name>>(r#"["bob", " "]"#)
            .expect_err("a blank name is refused");

        assert!(
            error.to_string().contains("the name is blank; give a name"),
            "refused for another reason: {error}"
        );
    }

    #[test]
    fn a_blank_name_is_refused_when_read_from_the_store() {
        let connection = rusqlite::Connection::open_in_memory().expect("opens");

        let error = connection
            .query_row("SELECT ' '", [], |row| row.get::<_, Name>(0))
            .expect_err("a blank name is refused");

        assert!(
            error.to_string().contains("the name is blank; give a name"),
            "refused for another reason: {error}"
        );
    }

    #[test]
    fn names_and_ids_round_trip_through_the_store_and_json() {
        let id = MessageId::random();
        let name: Name = "alice".parse().expect("the name is not blank");
        let connection = rusqlite::Connection::open_in_memory().expect("opens");

        let (read_id, read_name): (MessageId, Name) = connection
            .query_row("SELECT ?1, ?2", rusqlite::params![id, name], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .expect("reads back");

        assert_eq!(read_id.to_string(), id.to_string());
        assert_eq!(read_name.as_str(), "alice");
        assert_eq!(
            serde_json::to_string(&(&id, &name)).expect("serializes"),
            format!(r#"["{id}","alice"]"#)
        );
    }

    #[test]
    fn receivers_that_repeat_a_name_fail_with_the_first_name_given_twice() {
        let names = ["bob", "carol", "carol", "bob"]
            .map(|text| text.parse::<Name>().expect("the name is not blank"));

        let error = Receivers::try_from(Vec::from(names))
            .err()
            .expect("a repeated name is refused");

        assert!(matches!(&error, InvalidValue::RepeatedReceiver(name) if name.as_str() == "carol"));
        assert_eq!(
            error.to_string(),
            "carol is named more than once among the Receivers"
        );
    }

    #[test]
    fn a_name_is_kept_as_given() {
        let name: Name = " alice ".parse().expect("the name is not blank");

        assert_eq!(name.as_str(), " alice ");
    }

    #[test]
    fn each_delivery_state_parses_back_from_its_text() {
        for state in [
            DeliveryState::Unread,
            DeliveryState::Read,
            DeliveryState::Archived,
        ] {
            let parsed: DeliveryState = state.as_str().parse().expect("the text names a state");

            assert_eq!(parsed.as_str(), state.as_str());
        }
    }
}
