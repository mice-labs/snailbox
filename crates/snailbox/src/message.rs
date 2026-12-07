//! A Message, its id, its Receivers and their Deliveries (`DeliveryState`, `Delivery`, and the
//! `InboxEntry` that pairs a Message with one Receiver's Delivery), and the forms they print in,
//! each written by the type's `Display` (text) and `Serialize` (JSON): `show`'s text and JSON,
//! `list`'s one-line text and the JSON object `list --json` holds per Message, and the line and
//! JSON object `inbox list` prints per entry. Its values (`Name`, `Subject`, `Body`, `IdPrefix`,
//! `MessageId`, `DeliveryState`, `Receivers`) each refuse a text or list they cannot hold with
//! an `InvalidValue`.

use std::collections::HashSet;
use std::fmt;

use chrono::{DateTime, Local, Utc};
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
    /// The text is not a UUID; uuid's refusal is the cause.
    #[error("the text is not a Message id")]
    NotAMessageId(#[from] uuid::Error),
    #[error("the body is empty; give a body or leave the body out")]
    EmptyBody,
    /// A new Message's Receivers include this name more than once.
    #[error("{0} is named more than once among the Receivers")]
    RepeatedReceiver(Name),
}

/// A Message's id: a random UUID version 4 that snailbox generates (ADR 0001).
#[derive(Clone, Debug, PartialEq)]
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

// The standard library has no blanket `impl<T> AsRef<T> for T`, so code generic over "has a
// Message id" needs this impl to take a bare id.
impl AsRef<MessageId> for MessageId {
    fn as_ref(&self) -> &MessageId {
        self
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

/// The start of a Message's id as a person types it: a whole id or any non-empty prefix of
/// one. It holds the text as typed, which errors echo and queries bind unchanged: the Store's
/// id column is COLLATE NOCASE, so it matches whatever the letter case typed.
#[derive(Clone, Debug, PartialEq)]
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
/// one from the Store or from JSON applies the same rule. It serializes as its bare text.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Deserialize)]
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

impl Serialize for Name {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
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

/// The subject of a Message, which must hold something other than whitespace. Reading a stored
/// Message applies the same rule, so a `show` or `list` that reads a blank stored subject fails,
/// saying the Store holds a malformed value.
#[derive(Clone, Debug, PartialEq)]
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
        serializer.collect_str(self)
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

/// A new Message's body, which must not be empty: a stored empty body would differ from a
/// Message with no body. Any other text is kept as given, whitespace included.
#[derive(Clone, Debug, PartialEq)]
pub struct Body(String);

impl Body {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::str::FromStr for Body {
    type Err = InvalidValue;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text.is_empty() {
            return Err(InvalidValue::EmptyBody);
        }
        Ok(Self(text.to_owned()))
    }
}

impl fmt::Display for Body {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A new Message's Receivers in the order given, each named once; building one from names that
/// repeat fails with `InvalidValue::RepeatedReceiver` holding the first name given twice.
#[derive(Debug, PartialEq, Serialize)]
#[serde(transparent)]
pub struct Receivers(Vec<Name>);

impl Receivers {
    pub fn as_slice(&self) -> &[Name] {
        &self.0
    }
}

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
#[derive(Debug, PartialEq)]
pub struct NewMessage {
    pub sender: Name,
    pub receivers: Receivers,
    pub subject: Subject,
    pub body: Option<Body>,
    /// The id, or a unique prefix of it, of the Message this one replies to.
    pub reply_to: Option<IdPrefix>,
}

/// Where a Delivery stands for its Receiver. It is kept, read and printed as the text
/// `as_str` gives.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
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

impl fmt::Display for DeliveryState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl Serialize for DeliveryState {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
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

/// A Message as it stands for one of its Receivers.
#[derive(Debug, PartialEq)]
pub struct Delivery {
    pub receiver: Name,
    pub state: DeliveryState,
    pub state_changed_at: DateTime<Utc>,
}

impl fmt::Display for Delivery {
    /// The Receiver, then the Delivery state and the time that state was set, as `show` lists
    /// it. The time is in the machine's local time zone, which chrono reads from `TZ` or else
    /// the system setting.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} ({} since {})",
            self.receiver,
            self.state,
            local_time(self.state_changed_at)
        )
    }
}

impl Serialize for Delivery {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.as_output().serialize(serializer)
    }
}

/// A Message with the Delivery of it that `inbox list` found for one Receiver.
#[derive(Debug, PartialEq)]
pub struct InboxEntry {
    pub message: ListedMessage,
    pub delivery: Delivery,
}

/// A stored Message, with one `R` per Receiver in the order they were given: a `ListedMessage`
/// or a `ShownMessage`.
#[derive(Debug, PartialEq)]
pub struct Message<R> {
    pub id: MessageId,
    pub sender: Name,
    pub per_receiver: Vec<R>,
    pub subject: Subject,
    pub body: Option<String>,
    pub parent: Option<MessageId>,
    pub created_at: DateTime<Utc>,
}

/// A Message lends out its own id, never its parent's.
impl<R> AsRef<MessageId> for Message<R> {
    fn as_ref(&self) -> &MessageId {
        &self.id
    }
}

/// A Message with only its Receivers' names, as `list` and `inbox list` read it.
pub type ListedMessage = Message<Name>;

/// A Message with each Receiver's Delivery, as `show` reads it.
pub type ShownMessage = Message<Delivery>;

/// `text` with each tab, carriage return and line feed replaced by a space; a Message's list line
/// uses it.
fn one_line(text: &str) -> String {
    text.replace(['\t', '\r', '\n'], " ")
}

/// `time` in the local time zone, which chrono reads from `TZ` or else the system setting.
fn local_time(time: DateTime<Utc>) -> impl fmt::Display {
    time.with_timezone(&Local).format("%Y-%m-%d %H:%M:%S %:z")
}

/// `time` as RFC 3339 in UTC, at whole seconds: snailbox stores whole seconds, so nothing is
/// dropped from a time it wrote, but a hand-edited Store time with a fraction prints without it.
fn rfc3339_utc(time: DateTime<Utc>) -> impl fmt::Display {
    time.format("%Y-%m-%dT%H:%M:%SZ")
}

fn serialize_rfc3339_utc<S: Serializer>(
    time: &DateTime<Utc>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.collect_str(&rfc3339_utc(*time))
}

// The output structs below declare their fields in alphabetical order, which is the key order
// printed, since a struct writes its fields as declared; snailbox-cli's tests/json_key_order.rs
// pins it. The fields they share are written out in each rather than flattened from a common
// struct, because `#[serde(flatten)]` writes the flattened fields in one block and would break
// the order.

/// What `show --json` prints for one Receiver's Delivery. Times are RFC 3339 in UTC.
#[derive(Serialize)]
struct DeliveryOutput<'a> {
    state: DeliveryState,
    #[serde(serialize_with = "serialize_rfc3339_utc")]
    state_changed_at: DateTime<Utc>,
    to: &'a Name,
}

/// What `show --json` prints: the fields of `list --json`, `body` and `parent` (null when
/// absent), and `deliveries`, one object per Receiver. Times are RFC 3339 in UTC.
#[derive(Serialize)]
struct ShownMessageOutput<'a> {
    body: Option<&'a str>,
    #[serde(serialize_with = "serialize_rfc3339_utc")]
    created_at: DateTime<Utc>,
    deliveries: &'a [Delivery],
    from: &'a Name,
    id: &'a MessageId,
    parent: Option<&'a MessageId>,
    subject: &'a Subject,
    to: Vec<&'a Name>,
}

/// What `list --json` prints per Message: the fields of its list line, with the full id and an
/// RFC 3339 UTC `created_at`, and no `body`, `parent` or Delivery state.
#[derive(Serialize)]
struct ListedMessageOutput<'a> {
    #[serde(serialize_with = "serialize_rfc3339_utc")]
    created_at: DateTime<Utc>,
    from: &'a Name,
    id: &'a MessageId,
    subject: &'a Subject,
    to: &'a [Name],
}

/// What `inbox list --json` prints per entry: `list --json`'s fields, with `state` and
/// `state_changed_at` (RFC 3339 UTC); the entry's own Receiver (the `--as` name) appears only
/// among `to`, with no field of its own.
#[derive(Serialize)]
struct InboxEntryOutput<'a> {
    #[serde(serialize_with = "serialize_rfc3339_utc")]
    created_at: DateTime<Utc>,
    from: &'a Name,
    id: &'a MessageId,
    state: DeliveryState,
    #[serde(serialize_with = "serialize_rfc3339_utc")]
    state_changed_at: DateTime<Utc>,
    subject: &'a Subject,
    to: &'a [Name],
}

impl Delivery {
    fn as_output(&self) -> DeliveryOutput<'_> {
        DeliveryOutput {
            state: self.state,
            state_changed_at: self.state_changed_at,
            to: &self.receiver,
        }
    }
}

impl ShownMessage {
    fn as_output(&self) -> ShownMessageOutput<'_> {
        ShownMessageOutput {
            body: self.body.as_deref(),
            created_at: self.created_at,
            deliveries: &self.per_receiver,
            from: &self.sender,
            id: &self.id,
            parent: self.parent.as_ref(),
            subject: &self.subject,
            to: self
                .per_receiver
                .iter()
                .map(|delivery| &delivery.receiver)
                .collect(),
        }
    }
}

impl ListedMessage {
    fn as_output(&self) -> ListedMessageOutput<'_> {
        ListedMessageOutput {
            created_at: self.created_at,
            from: &self.sender,
            id: &self.id,
            subject: &self.subject,
            to: &self.per_receiver,
        }
    }
}

impl InboxEntry {
    fn as_output(&self) -> InboxEntryOutput<'_> {
        let message = &self.message;
        InboxEntryOutput {
            created_at: message.created_at,
            from: &message.sender,
            id: &message.id,
            state: self.delivery.state,
            state_changed_at: self.delivery.state_changed_at,
            subject: &message.subject,
            to: &message.per_receiver,
        }
    }
}

impl fmt::Display for ShownMessage {
    /// Header lines (with a `Parent:` line after `Subject:` for a Reply), then a blank line and
    /// the body when there is one, each line ending in a line feed. `To:` holds one line per
    /// Delivery, as its `Display` writes it. Times are in the machine's local time zone, which
    /// chrono reads from `TZ` or else the system setting.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let to = self
            .per_receiver
            .iter()
            .map(Delivery::to_string)
            .collect::<Vec<_>>()
            .join("\n          ");
        write!(
            f,
            "Id:       {}\nFrom:     {}\nTo:       {to}\nSubject:  {}\n",
            self.id, self.sender, self.subject
        )?;
        if let Some(parent) = &self.parent {
            writeln!(f, "Parent:   {parent}")?;
        }
        writeln!(f, "Created:  {}", local_time(self.created_at))?;
        if let Some(body) = &self.body {
            write!(f, "\n{body}\n")?;
        }
        Ok(())
    }
}

impl Serialize for ShownMessage {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.as_output().serialize(serializer)
    }
}

impl ListEntry for ListedMessage {}

impl fmt::Display for ListedMessage {
    /// One line for `list`, without its line feed: the first eight characters of the id, the
    /// creation time in the machine's local time zone (from `TZ` or else the system setting),
    /// the Sender, the Receivers joined by commas and the subject, separated by tabs. A tab or
    /// line break inside the Sender, a Receiver or the subject prints as a space, so the line
    /// keeps its five fields.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let receivers: Vec<String> = self
            .per_receiver
            .iter()
            .map(|r| one_line(r.as_str()))
            .collect();
        write!(
            f,
            "{}\t{}\t{}\t{}\t{}",
            self.id.short(),
            local_time(self.created_at),
            one_line(self.sender.as_str()),
            receivers.join(","),
            one_line(self.subject.as_str())
        )
    }
}

impl Serialize for ListedMessage {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.as_output().serialize(serializer)
    }
}

impl AsRef<MessageId> for InboxEntry {
    fn as_ref(&self) -> &MessageId {
        self.message.as_ref()
    }
}

impl ListEntry for InboxEntry {}

impl fmt::Display for InboxEntry {
    /// The line `list` prints for the Message, then the Delivery state and the time it last
    /// changed, as two more tab-separated fields. Times are in the machine's local time zone,
    /// which chrono reads from `TZ` or else the system setting.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}\t{}\t{}",
            self.message,
            self.delivery.state,
            local_time(self.delivery.state_changed_at)
        )
    }
}

impl Serialize for InboxEntry {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.as_output().serialize(serializer)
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
    fn a_text_that_is_not_a_message_id_says_so_and_names_what_uuid_refused() {
        let error = "not-an-id"
            .parse::<MessageId>()
            .expect_err("not-an-id is not a UUID");

        let refusal = uuid::Uuid::parse_str("not-an-id").expect_err("not-an-id is not a UUID");
        assert!(matches!(error, InvalidValue::NotAMessageId(_)));
        assert_eq!(error.to_string(), "the text is not a Message id");
        let reason = std::error::Error::source(&error).expect("uuid's refusal is the cause");
        assert_eq!(reason.to_string(), refusal.to_string());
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

        assert_eq!(body.as_str(), " \n");
    }

    #[test]
    fn a_body_displays_as_the_text_it_holds() {
        let body: Body = " \n".parse().expect("the body is not empty");

        assert_eq!(body.to_string(), " \n");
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
    fn names_and_ids_serialize_to_json_as_their_text() {
        let id = MessageId::random();
        let name: Name = "alice".parse().expect("the name is not blank");

        assert_eq!(
            serde_json::to_string(&(&id, &name)).expect("serializes"),
            format!(r#"["{id}","alice"]"#)
        );
    }

    #[test]
    fn receivers_that_repeat_a_name_fail_with_the_first_name_given_twice() {
        let names = ["bob", "carol", "carol", "bob"]
            .map(|text| text.parse::<Name>().expect("the name is not blank"));

        let error = Receivers::try_from(Vec::from(names)).expect_err("a repeated name is refused");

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

    #[test]
    fn each_delivery_state_serializes_to_and_parses_from_json_as_its_text() {
        for state in [
            DeliveryState::Unread,
            DeliveryState::Read,
            DeliveryState::Archived,
        ] {
            let json = serde_json::to_string(&state).expect("serializes");
            assert_eq!(json, format!(r#""{}""#, state.as_str()));

            let parsed: DeliveryState = serde_json::from_str(&json).expect("parses back");
            assert_eq!(parsed.as_str(), state.as_str());
        }
    }

    #[test]
    fn a_delivery_serializes_its_time_as_whole_second_rfc3339_in_utc() {
        let delivery = Delivery {
            receiver: "bob".parse().expect("the name is not blank"),
            state: DeliveryState::Read,
            state_changed_at: DateTime::parse_from_rfc3339("2026-01-02T03:04:05.678+09:00")
                .expect("the text is RFC 3339")
                .with_timezone(&Utc),
        };

        assert_eq!(
            serde_json::to_string(&delivery).expect("serializes"),
            r#"{"state":"read","state_changed_at":"2026-01-01T18:04:05Z","to":"bob"}"#
        );
    }
}
