//! Conversions between snailbox's core types and the generated snailbox.v1 messages: `From` from
//! a core value to its message, and `TryFrom` back, which fails with a `FromWireError` when the
//! message holds what no core value can. A request a client builds from several core values is
//! a named constructor on its message, so each input's role is named at the call site; the
//! server reads those requests back as tuples.

use chrono::{DateTime, Utc};
use prost_types::Timestamp;
use snailbox::idempotency_key::{BlankKey, IdempotencyKey};
use snailbox::listing::{Cursor, InvalidLimit, LeftOut, Limit, Listing};
use snailbox::message::{
    Delivery, DeliveryState, IdPrefix, InboxEntry, InvalidValue, ListedMessage, MessageId, Name,
    NewMessage, Receivers, ShownMessage,
};
use snailbox::store::{IdArgument, ListFilter};

use crate::v1;

/// Why a generated message is not a core value.
#[derive(Debug, thiserror::Error)]
pub enum FromWireError {
    /// The field's text or list is not the core value it carries; the core type's refusal is
    /// the cause.
    #[error("the {field} field holds no valid value")]
    InvalidValue {
        field: &'static str,
        #[source]
        cause: InvalidValue,
    },
    /// The idempotency_key field is blank, which no Idempotency key is.
    #[error("the idempotency_key field holds no valid Idempotency key")]
    InvalidKey(#[source] BlankKey),
    /// A message field every core value needs was left unset.
    #[error("the {0} field is missing")]
    MissingField(&'static str),
    /// The number is no Delivery state snailbox knows, `DELIVERY_STATE_UNSPECIFIED` included.
    #[error("{0} is not a Delivery state")]
    UnknownDeliveryState(i32),
    /// The number is no id argument snailbox knows, `ID_ARGUMENT_UNSPECIFIED` and a number
    /// outside the `IdArgument` enum included.
    #[error("{0} is not an id argument")]
    UnknownIdArgument(i32),
    /// The field's timestamp is outside the times a core value holds, or its nanoseconds are
    /// negative or a second or more.
    #[error("the {field} field holds no valid time")]
    InvalidTime { field: &'static str },
    /// The limit field's count is no Limit; the core type's refusal is the cause.
    #[error("the limit field holds no valid Limit")]
    InvalidLimit(#[source] InvalidLimit),
    /// The field's count does not fit in this machine's `usize`, which only a target whose
    /// `usize` is narrower than 64 bits can meet.
    #[error("the {field} field holds {count}, more than this machine can count")]
    TooLarge { field: &'static str, count: u64 },
}

/// The core value `field` holds, parsed by the core type's `FromStr`.
// A function: the error names `field`, which no `TryFrom` impl can take, and `T` is an uncovered
// type parameter, so the orphan rule allows no `TryFrom<&str> for T` impl either.
pub(crate) fn parse<T>(field: &'static str, text: &str) -> Result<T, FromWireError>
where
    T: std::str::FromStr<Err = InvalidValue>,
{
    text.parse()
        .map_err(|cause| FromWireError::InvalidValue { field, cause })
}

/// The core value `field` holds when it is set.
// A function: the error names `field`, which no `TryFrom` impl can take, and `Option` is not
// `#[fundamental]`, so `Option<&str>` and `Option<T>` are foreign whatever `T` is and the orphan
// rule allows no impl between them either.
fn parse_optional<T>(field: &'static str, text: Option<&str>) -> Result<Option<T>, FromWireError>
where
    T: std::str::FromStr<Err = InvalidValue>,
{
    text.map(|text| parse(field, text)).transpose()
}

/// Each core value the texts of `field` hold, in order.
// A function: the error names `field`, which no `TryFrom` impl can take, and `[String]` and
// `Vec<T>` are foreign whatever `T` is, so the orphan rule allows no impl between them either.
pub(crate) fn parse_each<T>(field: &'static str, texts: &[String]) -> Result<Vec<T>, FromWireError>
where
    T: std::str::FromStr<Err = InvalidValue>,
{
    texts.iter().map(|text| parse(field, text)).collect()
}

// A function: `[T]` and `Vec<String>` are foreign whatever `T` is, so the orphan rule allows no
// impl between them.
fn texts<T: ToString>(values: &[T]) -> Vec<String> {
    values.iter().map(T::to_string).collect()
}

/// The wire timestamp of a core time. chrono writes a leap second as nanoseconds of a second or
/// more, which this passes through unchanged, so such a time gives a timestamp outside protobuf's
/// range that `core_time` refuses with `InvalidTime`. The times snailbox makes come from
/// `Utc::now`, whose sub-second part, read from `SystemTime`, is always under a second, so a leap
/// second reaches here only in a time built or parsed some other way.
// A function: `DateTime<Utc>` and `Timestamp` are both foreign, so the orphan rule allows no impl.
fn wire_time(time: DateTime<Utc>) -> Timestamp {
    Timestamp {
        seconds: time.timestamp(),
        nanos: i32::try_from(time.timestamp_subsec_nanos())
            .expect("chrono's nanoseconds, under two seconds' worth, fit in an i32"),
    }
}

/// The time `field` holds, which every core value that has the field needs.
// A function: the error names `field`, which no `TryFrom` impl can take, and `Option<Timestamp>`
// and `DateTime<Utc>` are both foreign, so the orphan rule allows no impl between them either.
fn core_time(
    field: &'static str,
    timestamp: Option<Timestamp>,
) -> Result<DateTime<Utc>, FromWireError> {
    let timestamp = timestamp.ok_or(FromWireError::MissingField(field))?;
    u32::try_from(timestamp.nanos)
        .ok()
        .filter(|nanos| *nanos < 1_000_000_000)
        .and_then(|nanos| DateTime::from_timestamp(timestamp.seconds, nanos))
        .ok_or(FromWireError::InvalidTime { field })
}

// A function: `usize` and `u64` are both foreign, so the orphan rule allows no impl.
fn wire_count(count: usize) -> u64 {
    u64::try_from(count).expect("a usize fits in a u64 on every platform Rust supports")
}

// A function: the error names `field`, which no `TryFrom` impl can take, and `u64` and `usize`
// are both foreign, so the orphan rule allows no impl between them either.
fn core_count(field: &'static str, count: u64) -> Result<usize, FromWireError> {
    usize::try_from(count).map_err(|_| FromWireError::TooLarge { field, count })
}

impl From<&ListFilter> for v1::ListFilter {
    fn from(filter: &ListFilter) -> Self {
        Self {
            from: filter.from.as_ref().map(Name::to_string),
            after: filter.after.as_ref().map(IdPrefix::to_string),
            before: filter.before.as_ref().map(IdPrefix::to_string),
            upthread: filter.upthread.as_ref().map(IdPrefix::to_string),
            downthread: filter.downthread.as_ref().map(IdPrefix::to_string),
            thread: filter.thread.as_ref().map(IdPrefix::to_string),
            limit: wire_count(filter.limit.count()),
        }
    }
}

impl TryFrom<v1::ListFilter> for ListFilter {
    type Error = FromWireError;

    fn try_from(filter: v1::ListFilter) -> Result<Self, Self::Error> {
        Ok(Self {
            from: parse_optional("from", filter.from.as_deref())?,
            after: parse_optional("after", filter.after.as_deref())?,
            before: parse_optional("before", filter.before.as_deref())?,
            upthread: parse_optional("upthread", filter.upthread.as_deref())?,
            downthread: parse_optional("downthread", filter.downthread.as_deref())?,
            thread: parse_optional("thread", filter.thread.as_deref())?,
            limit: Limit::try_from(core_count("limit", filter.limit)?)
                .map_err(FromWireError::InvalidLimit)?,
        })
    }
}

/// The filter a list request needs.
// A function: `Option` is not `#[fundamental]`, so `Option<v1::ListFilter>` is foreign though
// `v1::ListFilter` is this crate's, and with `ListFilter` foreign too the orphan rule allows no
// impl.
fn required_filter(filter: Option<v1::ListFilter>) -> Result<ListFilter, FromWireError> {
    filter
        .ok_or(FromWireError::MissingField("filter"))?
        .try_into()
}

impl v1::ListRequest {
    /// The request for `Store::list` with `to` and `filter`; what it lists is as that method
    /// says.
    pub fn new(to: Option<&Name>, filter: &ListFilter) -> Self {
        Self {
            to: to.map(Name::to_string),
            filter: Some(filter.into()),
        }
    }
}

impl TryFrom<v1::ListRequest> for (Option<Name>, ListFilter) {
    type Error = FromWireError;

    fn try_from(request: v1::ListRequest) -> Result<Self, Self::Error> {
        Ok((
            parse_optional("to", request.to.as_deref())?,
            required_filter(request.filter)?,
        ))
    }
}

// A function: `i32` and `DeliveryState` are both foreign, so the orphan rule allows no impl.
fn delivery_state(number: i32) -> Result<DeliveryState, FromWireError> {
    v1::DeliveryState::try_from(number)
        .map_err(|_| FromWireError::UnknownDeliveryState(number))?
        .try_into()
}

// A function for the same reason as `delivery_state`.
pub(crate) fn id_argument(number: i32) -> Result<IdArgument, FromWireError> {
    v1::IdArgument::try_from(number)
        .map_err(|_| FromWireError::UnknownIdArgument(number))?
        .try_into()
}

impl From<IdArgument> for v1::IdArgument {
    fn from(argument: IdArgument) -> Self {
        match argument {
            IdArgument::After => Self::After,
            IdArgument::Before => Self::Before,
            IdArgument::Upthread => Self::Upthread,
            IdArgument::Downthread => Self::Downthread,
            IdArgument::Thread => Self::Thread,
            IdArgument::ReplyTo => Self::ReplyTo,
            IdArgument::Show => Self::Show,
            IdArgument::Mark => Self::Mark,
        }
    }
}

impl TryFrom<v1::IdArgument> for IdArgument {
    type Error = FromWireError;

    fn try_from(argument: v1::IdArgument) -> Result<Self, Self::Error> {
        match argument {
            v1::IdArgument::Unspecified => Err(FromWireError::UnknownIdArgument(argument.into())),
            v1::IdArgument::After => Ok(Self::After),
            v1::IdArgument::Before => Ok(Self::Before),
            v1::IdArgument::Upthread => Ok(Self::Upthread),
            v1::IdArgument::Downthread => Ok(Self::Downthread),
            v1::IdArgument::Thread => Ok(Self::Thread),
            v1::IdArgument::ReplyTo => Ok(Self::ReplyTo),
            v1::IdArgument::Show => Ok(Self::Show),
            v1::IdArgument::Mark => Ok(Self::Mark),
        }
    }
}

impl From<DeliveryState> for v1::DeliveryState {
    fn from(state: DeliveryState) -> Self {
        match state {
            DeliveryState::Unread => Self::Unread,
            DeliveryState::Read => Self::Read,
            DeliveryState::Archived => Self::Archived,
        }
    }
}

impl TryFrom<v1::DeliveryState> for DeliveryState {
    type Error = FromWireError;

    fn try_from(state: v1::DeliveryState) -> Result<Self, Self::Error> {
        match state {
            v1::DeliveryState::Unspecified => {
                Err(FromWireError::UnknownDeliveryState(state.into()))
            }
            v1::DeliveryState::Unread => Ok(Self::Unread),
            v1::DeliveryState::Read => Ok(Self::Read),
            v1::DeliveryState::Archived => Ok(Self::Archived),
        }
    }
}

impl From<&Delivery> for v1::Delivery {
    fn from(delivery: &Delivery) -> Self {
        Self {
            receiver: delivery.receiver.to_string(),
            state: v1::DeliveryState::from(delivery.state).into(),
            state_changed_at: Some(wire_time(delivery.state_changed_at)),
        }
    }
}

impl TryFrom<v1::Delivery> for Delivery {
    type Error = FromWireError;

    fn try_from(delivery: v1::Delivery) -> Result<Self, Self::Error> {
        Ok(Self {
            receiver: parse("receiver", &delivery.receiver)?,
            state: delivery_state(delivery.state)?,
            state_changed_at: core_time("state_changed_at", delivery.state_changed_at)?,
        })
    }
}

impl From<ShownMessage> for v1::ShownMessage {
    fn from(message: ShownMessage) -> Self {
        Self {
            id: message.id.to_string(),
            sender: message.sender.to_string(),
            deliveries: message
                .per_receiver
                .iter()
                .map(v1::Delivery::from)
                .collect(),
            subject: message.subject.to_string(),
            body: message.body,
            parent: message.parent.as_ref().map(MessageId::to_string),
            created_at: Some(wire_time(message.created_at)),
        }
    }
}

impl TryFrom<v1::ShownMessage> for ShownMessage {
    type Error = FromWireError;

    fn try_from(message: v1::ShownMessage) -> Result<Self, Self::Error> {
        Ok(Self {
            id: parse("id", &message.id)?,
            sender: parse("sender", &message.sender)?,
            per_receiver: try_each(message.deliveries)?,
            subject: parse("subject", &message.subject)?,
            body: message.body,
            parent: parse_optional("parent", message.parent.as_deref())?,
            created_at: core_time("created_at", message.created_at)?,
        })
    }
}

impl From<ShownMessage> for v1::ShowResponse {
    fn from(message: ShownMessage) -> Self {
        Self {
            message: Some(message.into()),
        }
    }
}

impl TryFrom<v1::ShowResponse> for ShownMessage {
    type Error = FromWireError;

    fn try_from(response: v1::ShowResponse) -> Result<Self, Self::Error> {
        response
            .message
            .ok_or(FromWireError::MissingField("message"))?
            .try_into()
    }
}

/// Each core value the messages hold, in order.
// A function: `Vec<M>` and `Vec<T>` are foreign whatever `M` and `T` are, so the orphan rule
// allows no impl between them.
fn try_each<T, M>(messages: Vec<M>) -> Result<Vec<T>, FromWireError>
where
    T: TryFrom<M, Error = FromWireError>,
{
    messages.into_iter().map(T::try_from).collect()
}

impl From<ListedMessage> for v1::ListedMessage {
    fn from(message: ListedMessage) -> Self {
        Self {
            id: message.id.to_string(),
            sender: message.sender.to_string(),
            receivers: texts(&message.per_receiver),
            subject: message.subject.to_string(),
            body: message.body,
            parent: message.parent.as_ref().map(MessageId::to_string),
            created_at: Some(wire_time(message.created_at)),
        }
    }
}

impl TryFrom<v1::ListedMessage> for ListedMessage {
    type Error = FromWireError;

    fn try_from(message: v1::ListedMessage) -> Result<Self, Self::Error> {
        Ok(Self {
            id: parse("id", &message.id)?,
            sender: parse("sender", &message.sender)?,
            per_receiver: parse_each("receivers", &message.receivers)?,
            subject: parse("subject", &message.subject)?,
            body: message.body,
            parent: parse_optional("parent", message.parent.as_deref())?,
            created_at: core_time("created_at", message.created_at)?,
        })
    }
}

impl From<InboxEntry> for v1::InboxEntry {
    fn from(entry: InboxEntry) -> Self {
        Self {
            delivery: Some((&entry.delivery).into()),
            message: Some(entry.message.into()),
        }
    }
}

impl TryFrom<v1::InboxEntry> for InboxEntry {
    type Error = FromWireError;

    fn try_from(entry: v1::InboxEntry) -> Result<Self, Self::Error> {
        Ok(Self {
            message: entry
                .message
                .ok_or(FromWireError::MissingField("message"))?
                .try_into()?,
            delivery: entry
                .delivery
                .ok_or(FromWireError::MissingField("delivery"))?
                .try_into()?,
        })
    }
}

impl From<Cursor> for v1::left_out::Cursor {
    fn from(cursor: Cursor) -> Self {
        match cursor {
            Cursor::Before(id) => Self::Before(id.to_string()),
            Cursor::After(id) => Self::After(id.to_string()),
        }
    }
}

impl TryFrom<v1::left_out::Cursor> for Cursor {
    type Error = FromWireError;

    fn try_from(cursor: v1::left_out::Cursor) -> Result<Self, Self::Error> {
        Ok(match cursor {
            v1::left_out::Cursor::Before(id) => Self::Before(parse("before", &id)?),
            v1::left_out::Cursor::After(id) => Self::After(parse("after", &id)?),
        })
    }
}

impl From<LeftOut> for v1::LeftOut {
    fn from(left_out: LeftOut) -> Self {
        Self {
            count: wire_count(left_out.count),
            cursor: Some(left_out.cursor.into()),
        }
    }
}

impl TryFrom<v1::LeftOut> for LeftOut {
    type Error = FromWireError;

    fn try_from(left_out: v1::LeftOut) -> Result<Self, Self::Error> {
        Ok(Self {
            cursor: left_out
                .cursor
                .ok_or(FromWireError::MissingField("cursor"))?
                .try_into()?,
            count: core_count("count", left_out.count)?,
        })
    }
}

impl From<Listing> for v1::ListResponse {
    fn from(listing: Listing) -> Self {
        Self {
            messages: listing.entries.into_iter().map(Into::into).collect(),
            left_out: listing.left_out.map(Into::into),
        }
    }
}

impl TryFrom<v1::ListResponse> for Listing {
    type Error = FromWireError;

    fn try_from(response: v1::ListResponse) -> Result<Self, Self::Error> {
        Ok(Self {
            entries: try_each(response.messages)?,
            left_out: response.left_out.map(TryInto::try_into).transpose()?,
        })
    }
}

impl v1::InboxListRequest {
    /// The request for `Store::inbox_list` with `receiver`, `states` and `filter`; what it lists
    /// is as that method says.
    pub fn new(receiver: &Name, states: &[DeliveryState], filter: &ListFilter) -> Self {
        Self {
            receiver: receiver.to_string(),
            states: states
                .iter()
                .map(|state| v1::DeliveryState::from(*state).into())
                .collect(),
            filter: Some(filter.into()),
        }
    }
}

impl TryFrom<v1::InboxListRequest> for (Name, Vec<DeliveryState>, ListFilter) {
    type Error = FromWireError;

    fn try_from(request: v1::InboxListRequest) -> Result<Self, Self::Error> {
        Ok((
            parse("receiver", &request.receiver)?,
            request
                .states
                .into_iter()
                .map(delivery_state)
                .collect::<Result<_, _>>()?,
            required_filter(request.filter)?,
        ))
    }
}

impl From<Listing<InboxEntry>> for v1::InboxListResponse {
    fn from(listing: Listing<InboxEntry>) -> Self {
        Self {
            entries: listing.entries.into_iter().map(Into::into).collect(),
            left_out: listing.left_out.map(Into::into),
        }
    }
}

impl TryFrom<v1::InboxListResponse> for Listing<InboxEntry> {
    type Error = FromWireError;

    fn try_from(response: v1::InboxListResponse) -> Result<Self, Self::Error> {
        Ok(Self {
            entries: try_each(response.entries)?,
            left_out: response.left_out.map(TryInto::try_into).transpose()?,
        })
    }
}

impl v1::InboxMarkRequest {
    /// The request for `Store::inbox_mark` with `receiver`, `state` and `prefixes`; what it marks,
    /// and when it marks none, is as that method says.
    pub fn new(receiver: &Name, state: DeliveryState, prefixes: &[IdPrefix]) -> Self {
        Self {
            receiver: receiver.to_string(),
            state: v1::DeliveryState::from(state).into(),
            prefixes: texts(prefixes),
        }
    }
}

impl TryFrom<v1::InboxMarkRequest> for (Name, DeliveryState, Vec<IdPrefix>) {
    type Error = FromWireError;

    fn try_from(request: v1::InboxMarkRequest) -> Result<Self, Self::Error> {
        Ok((
            parse("receiver", &request.receiver)?,
            delivery_state(request.state)?,
            parse_each("prefixes", &request.prefixes)?,
        ))
    }
}

impl From<()> for v1::InboxMarkResponse {
    fn from((): ()) -> Self {
        Self {}
    }
}

impl From<v1::InboxMarkResponse> for () {
    fn from(_: v1::InboxMarkResponse) -> Self {}
}

impl From<MessageId> for v1::CreateResponse {
    fn from(id: MessageId) -> Self {
        Self { id: id.to_string() }
    }
}

impl TryFrom<v1::CreateResponse> for MessageId {
    type Error = FromWireError;

    fn try_from(response: v1::CreateResponse) -> Result<Self, Self::Error> {
        parse("id", &response.id)
    }
}

impl From<&IdPrefix> for v1::ShowRequest {
    fn from(prefix: &IdPrefix) -> Self {
        Self {
            prefix: prefix.to_string(),
        }
    }
}

impl TryFrom<v1::ShowRequest> for IdPrefix {
    type Error = FromWireError;

    fn try_from(request: v1::ShowRequest) -> Result<Self, Self::Error> {
        parse("prefix", &request.prefix)
    }
}

impl From<&NewMessage> for v1::NewMessage {
    fn from(new: &NewMessage) -> Self {
        Self {
            sender: new.sender.to_string(),
            receivers: texts(new.receivers.as_slice()),
            subject: new.subject.to_string(),
            body: new.body.as_ref().map(|body| body.as_str().to_owned()),
            reply_to: new.reply_to.as_ref().map(IdPrefix::to_string),
        }
    }
}

impl TryFrom<v1::NewMessage> for NewMessage {
    type Error = FromWireError;

    fn try_from(new: v1::NewMessage) -> Result<Self, Self::Error> {
        let receivers = Receivers::try_from(parse_each::<Name>("receivers", &new.receivers)?)
            .map_err(|cause| FromWireError::InvalidValue {
                field: "receivers",
                cause,
            })?;
        Ok(Self {
            sender: parse("sender", &new.sender)?,
            receivers,
            subject: parse("subject", &new.subject)?,
            body: parse_optional("body", new.body.as_deref())?,
            reply_to: parse_optional("reply_to", new.reply_to.as_deref())?,
        })
    }
}

impl v1::CreateRequest {
    /// The request for `Store::create` with `key` and `new`; sent again with the same key, it is
    /// answered as that method says for a key the Store already keeps.
    pub fn new(key: &IdempotencyKey, new: &NewMessage) -> Self {
        Self {
            idempotency_key: key.to_string(),
            message: Some(new.into()),
        }
    }
}

impl TryFrom<v1::CreateRequest> for (IdempotencyKey, NewMessage) {
    type Error = FromWireError;

    fn try_from(request: v1::CreateRequest) -> Result<Self, Self::Error> {
        let key = request
            .idempotency_key
            .parse()
            .map_err(FromWireError::InvalidKey)?;
        let new = request
            .message
            .ok_or(FromWireError::MissingField("message"))?;
        Ok((key, new.try_into()?))
    }
}
