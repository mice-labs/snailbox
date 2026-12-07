//! The operations every Store offers, whatever keeps its Messages, and how they fail.

use crate::idempotency_key::IdempotencyKey;
use crate::listing::{Limit, Listing};
use crate::message::{
    DeliveryState, IdPrefix, InboxEntry, MessageId, Name, NewMessage, ShownMessage,
};

type Result<T, E = StoreError> = std::result::Result<T, E>;

/// A Store: what `create`, `show`, `list`, `inbox_list` and `inbox_mark` do, kept wherever the
/// implementation keeps it. Each operation that takes an id prefix resolves it itself (ADR 0001). The operations are
/// synchronous, and the writes take the Store mutably (ADR 0003).
pub trait Store {
    /// Stores `new` with a fresh id and the current time under `key`, and returns the id. A
    /// Store keeps at most one Message per key: when `key` is already kept with the same
    /// content (Sender, Receivers in order, subject, body and parent), it stores nothing and
    /// returns that Message's id; with any other content it stores nothing and fails with
    /// `KeyUsedForOtherContent`. The Store checks the key and stores the Message as one step, so
    /// creates racing with one key store one Message and all return its id.
    fn create(&mut self, key: &IdempotencyKey, new: &NewMessage) -> Result<MessageId>;

    /// The Message whose id is, or is the only one to start with, `prefix`; fails when no
    /// Message does or several do. It reads each Receiver's Delivery and writes nothing.
    fn show(&self, prefix: &IdPrefix) -> Result<ShownMessage>;

    /// The Messages matching `filter` that have `to` among their Receivers when `to` is given,
    /// in the order this Store stored them, oldest first (ADR 0001); creation time plays no part
    /// in the order. When the limit cuts the matches, the oldest are kept if `after` is given
    /// and the newest otherwise, and the listing says what was left out and where to continue.
    fn list(&self, to: Option<&Name>, filter: &ListFilter) -> Result<Listing>;

    /// The Messages with a Delivery for `receiver` that match `filter`, each with that
    /// Delivery's state and the time it last changed, ordered, limited and cut as `list` does.
    /// A Delivery whose state is not among `states` is passed over before the limit applies; no
    /// `states` passes over none.
    fn inbox_list(
        &self,
        receiver: &Name,
        states: &[DeliveryState],
        filter: &ListFilter,
    ) -> Result<Listing<InboxEntry>>;

    /// Sets `receiver`'s Delivery of each Message `prefixes` name to `state`, all or none: every
    /// prefix is resolved and every Message checked for a Delivery to `receiver` before
    /// anything is written. A Delivery already in `state` keeps its change time.
    fn inbox_mark(
        &mut self,
        receiver: &Name,
        state: DeliveryState,
        prefixes: &[IdPrefix],
    ) -> Result<()>;

    /// `receiver`'s Inbox in this Store, to list; it borrows the Store shared and writes nothing.
    ///
    /// Implementations do not override this; the handle reaches the Store through `inbox_list`.
    /// It takes `Self: Sized`, as `Iterator::take` does, so the handle keeps the concrete Store
    /// type and `Store` stays dyn-compatible; a `dyn Store` has no `inbox`.
    fn inbox<'a>(&'a self, receiver: &'a Name) -> Inbox<'a, Self>
    where
        Self: Sized,
    {
        Inbox {
            store: self,
            receiver,
        }
    }

    /// `receiver`'s Inbox in this Store, to mark; it borrows the Store mutably because marking
    /// writes.
    ///
    /// Implementations do not override this; the handle reaches the Store through `inbox_mark`.
    /// It takes `Self: Sized` as `inbox` does, so a `dyn Store` has no `inbox_mut`.
    fn inbox_mut<'a>(&'a mut self, receiver: &'a Name) -> InboxMut<'a, Self>
    where
        Self: Sized,
    {
        InboxMut {
            store: self,
            receiver,
        }
    }
}

/// Of a Receiver: all of that Receiver's Deliveries in the Store.
///
/// `Store::inbox` hands out an Inbox for one Receiver, which only reads.
pub struct Inbox<'a, S> {
    store: &'a S,
    receiver: &'a Name,
}

impl<S: Store> Inbox<'_, S> {
    /// This Receiver's Deliveries, as `Store::inbox_list` lists them.
    pub fn list(
        &self,
        states: &[DeliveryState],
        filter: &ListFilter,
    ) -> Result<Listing<InboxEntry>> {
        self.store.inbox_list(self.receiver, states, filter)
    }
}

/// A Receiver's Inbox held through a mutable borrow of the Store, for marking; it has no list.
/// `Store::inbox_mut` hands it out.
pub struct InboxMut<'a, S> {
    store: &'a mut S,
    receiver: &'a Name,
}

impl<S: Store> InboxMut<'_, S> {
    /// Marks this Receiver's Deliveries, as `Store::inbox_mark` marks them.
    pub fn mark(&mut self, state: DeliveryState, prefixes: &[IdPrefix]) -> Result<()> {
        self.store.inbox_mark(self.receiver, state, prefixes)
    }
}

/// How a Store operation failed, split by what a caller can act on. A variant's message leaves
/// out its cause, which is its `source`, so a caller printing the whole chain prints each once.
///
/// More variants may be added without a breaking release, so a match outside this crate needs
/// a wildcard arm (snailbox-hx35); one naming every variant without it does not compile. The
/// example below pins that only while it names every variant, so a new variant is added to it:
///
/// ```compile_fail,E0004
/// use snailbox::store::StoreError;
///
/// fn kind(error: &StoreError) -> &'static str {
///     match error {
///         StoreError::NoMessage { .. } => "no message",
///         StoreError::SeveralMessages { .. } => "several messages",
///         StoreError::NoDelivery { .. } => "no delivery",
///         StoreError::KeyUsedForOtherContent { .. } => "key used for other content",
///         StoreError::Unavailable { .. } => "unavailable",
///         StoreError::OutcomeUnknown { .. } => "outcome unknown",
///     }
/// }
/// ```
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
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
    /// `create` was given `key`, which the Store already keeps for a Message with other
    /// content; nothing was stored.
    #[error(
        "the Idempotency key {key} was already used to create a different Message; \
         give a new key, or none"
    )]
    KeyUsedForOtherContent { key: IdempotencyKey },
    /// The Store could not be reached, read or written; `cause` is the implementation's own
    /// error, which says why.
    #[error("cannot reach, read or write the Store")]
    Unavailable {
        #[source]
        cause: Box<dyn std::error::Error + Send + Sync>,
    },
    /// `create` ended with no answer from the Store, with only `UNAVAILABLE` answers that a
    /// proxy may have sent after forwarding the call, or with an answer that cannot be read, so
    /// whether it stored the Message is unknown. Creating again with the same Idempotency key
    /// stores the Message at most once. The caller holds that key, so the error does not carry
    /// it. `cause` is the implementation's own error, which says why no usable answer arrived;
    /// each implementation documents what it holds, the RPC Store in `snailbox-tonic`.
    #[error(
        "the Store gave no usable answer (none, only UNAVAILABLE ones, or one that could not be \
         read), so whether the Message was stored is unknown"
    )]
    OutcomeUnknown {
        #[source]
        cause: Box<dyn std::error::Error + Send + Sync>,
    },
}

/// The arguments that name a Message by id or prefix: the `ListFilter` id fields, the Message
/// `show` prints, the Messages `inbox read`, `archive` and `unread` mark and the parent a new
/// Message replies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

/// Which Messages `list` and `inbox list` return; a field left `None` does not narrow the result.
#[derive(Debug, PartialEq)]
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

/// The listing ids a `ListFilter` was given, each resolved to a full Message id; a field the
/// filter left `None` is `None`.
#[derive(Debug, PartialEq)]
pub struct ListIds {
    /// The full id of the Message `ListFilter::after` names.
    pub after: Option<MessageId>,
    /// The full id of the Message `ListFilter::before` names.
    pub before: Option<MessageId>,
    /// The full id of the Message `ListFilter::upthread` names.
    pub upthread: Option<MessageId>,
    /// The full id of the Message `ListFilter::downthread` names.
    pub downthread: Option<MessageId>,
    /// The full id of the Message `ListFilter::thread` names.
    pub thread: Option<MessageId>,
}

impl ListFilter {
    /// Resolves each id field this filter was given with `resolve`, in field order (`after`,
    /// `before`, `upthread`, `downthread`, `thread`), and returns the first error. `resolve`
    /// gets the field's `IdArgument` with its id or prefix; a field left `None` is not
    /// resolved. This is the one place non-test code pairs a filter id field with its
    /// `IdArgument`; it serves the SQLite Store and the CLI's fake Store.
    pub fn resolve_ids(
        &self,
        mut resolve: impl FnMut(IdArgument, &IdPrefix) -> Result<MessageId, StoreError>,
    ) -> Result<ListIds, StoreError> {
        // Destructured without `..`, so a field added to `ListFilter` fails to compile here
        // until it is resolved below or set aside with `_`. A field set aside is not resolved
        // as an id argument by either Store.
        let Self {
            from: _,
            after,
            before,
            upthread,
            downthread,
            thread,
            limit: _,
        } = self;
        let mut resolve_field = |argument, prefix: &Option<IdPrefix>| {
            prefix
                .as_ref()
                .map(|prefix| resolve(argument, prefix))
                .transpose()
        };
        Ok(ListIds {
            after: resolve_field(IdArgument::After, after)?,
            before: resolve_field(IdArgument::Before, before)?,
            upthread: resolve_field(IdArgument::Upthread, upthread)?,
            downthread: resolve_field(IdArgument::Downthread, downthread)?,
            thread: resolve_field(IdArgument::Thread, thread)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::listing::Limit;

    #[test]
    fn a_store_can_be_held_as_a_trait_object() {
        // A compile-time check: this fails to build if Store stops being dyn-compatible.
        let _: Option<&dyn Store> = None;
    }

    #[test]
    fn an_unavailable_store_says_it_could_not_be_reached_read_or_written() {
        let error = StoreError::Unavailable {
            cause: "the disk is full".into(),
        };

        assert_eq!(error.to_string(), "cannot reach, read or write the Store");
    }

    #[test]
    fn an_unknown_outcome_says_the_message_may_or_may_not_be_stored() {
        let error = StoreError::OutcomeUnknown {
            cause: "the connection dropped".into(),
        };

        assert_eq!(
            error.to_string(),
            "the Store gave no usable answer (none, only UNAVAILABLE ones, or one that could \
             not be read), so whether the Message was stored is unknown"
        );
    }

    fn prefix(text: &str) -> IdPrefix {
        text.parse().expect("the test prefix is not empty")
    }

    fn filter_given(set: impl FnOnce(&mut ListFilter)) -> ListFilter {
        let mut filter = ListFilter {
            from: None,
            after: None,
            before: None,
            upthread: None,
            downthread: None,
            thread: None,
            limit: Limit::default(),
        };
        set(&mut filter);
        filter
    }

    const ID_A: &str = "0b6f2c1e-0000-4000-8000-000000000001";
    const ID_B: &str = "1c2d3e4f-0000-4000-8000-000000000002";
    const ID_C: &str = "9e8d7c6b-0000-4000-8000-000000000003";

    fn id(text: &str) -> MessageId {
        text.parse().expect("the test id is a valid Message id")
    }

    /// Resolves each prefix to the id it spells, recording the calls made.
    fn resolve_recording(
        filter: &ListFilter,
        calls: &mut Vec<(IdArgument, String)>,
    ) -> Result<ListIds, StoreError> {
        filter.resolve_ids(|argument, prefix| {
            calls.push((argument, prefix.to_string()));
            Ok(id(&prefix.to_string()))
        })
    }

    #[test]
    fn resolve_ids_puts_each_id_field_given_alone_in_its_own_field() {
        type Set = fn(&mut ListFilter, IdPrefix);
        type Get = fn(ListIds) -> Option<MessageId>;
        let cases: [(Set, Get, IdArgument); 5] = [
            (|f, p| f.after = Some(p), |i| i.after, IdArgument::After),
            (|f, p| f.before = Some(p), |i| i.before, IdArgument::Before),
            (
                |f, p| f.upthread = Some(p),
                |i| i.upthread,
                IdArgument::Upthread,
            ),
            (
                |f, p| f.downthread = Some(p),
                |i| i.downthread,
                IdArgument::Downthread,
            ),
            (|f, p| f.thread = Some(p), |i| i.thread, IdArgument::Thread),
        ];
        for (set, get, argument) in cases {
            let filter = filter_given(|f| set(f, prefix(ID_A)));
            let mut calls = Vec::new();

            let ids = resolve_recording(&filter, &mut calls).expect("every id resolves");

            assert_eq!(calls, [(argument, ID_A.to_owned())], "{argument:?} alone");
            assert_eq!(get(ids), Some(id(ID_A)), "{argument:?} alone");
        }
    }

    #[test]
    fn resolve_ids_resolves_several_given_fields_in_field_order() {
        let filter = filter_given(|f| {
            f.thread = Some(prefix(ID_C));
            f.after = Some(prefix(ID_A));
            f.downthread = Some(prefix(ID_B));
        });
        let mut calls = Vec::new();

        let ids = resolve_recording(&filter, &mut calls).expect("every id resolves");

        assert_eq!(
            calls,
            [
                (IdArgument::After, ID_A.to_owned()),
                (IdArgument::Downthread, ID_B.to_owned()),
                (IdArgument::Thread, ID_C.to_owned()),
            ]
        );
        assert_eq!(
            ids,
            ListIds {
                after: Some(id(ID_A)),
                before: None,
                upthread: None,
                downthread: Some(id(ID_B)),
                thread: Some(id(ID_C)),
            }
        );
    }

    #[test]
    fn resolve_ids_resolves_nothing_when_no_id_field_is_given() {
        let mut calls = Vec::new();

        let ids = resolve_recording(&filter_given(|_| {}), &mut calls).expect("nothing to resolve");

        assert!(calls.is_empty());
        assert_eq!(
            ids,
            ListIds {
                after: None,
                before: None,
                upthread: None,
                downthread: None,
                thread: None,
            }
        );
    }

    #[test]
    fn resolve_ids_stops_at_the_first_error_in_field_order() {
        let filter = filter_given(|f| {
            f.after = Some(prefix(ID_A));
            f.before = Some(prefix(ID_B));
            f.thread = Some(prefix(ID_C));
        });
        let mut calls = Vec::new();

        let error = filter
            .resolve_ids(|argument, prefix| {
                calls.push(argument);
                Err(StoreError::NoMessage {
                    argument,
                    prefix: prefix.clone(),
                })
            })
            .expect_err("the first id fails");

        assert_eq!(calls, [IdArgument::After]);
        assert!(matches!(
            error,
            StoreError::NoMessage {
                argument: IdArgument::After,
                ..
            }
        ));
    }
}
