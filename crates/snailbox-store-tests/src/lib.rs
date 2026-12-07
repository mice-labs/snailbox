//! What every real Store does, written once against the `Store` trait so that each implementation
//! runs the same tests. These are not run against a fake Store, which holds no Messages and would
//! fail them; command logic is tested on the fake in the CLI crate. An implementation's test
//! module calls `store_behaviour_tests!` with an expression that gives a fresh, empty Store (see
//! the macro), and the macro defines one `#[test]` per behaviour here. Behaviours that belong to
//! one implementation's storage, such as its schema or its time text, stay with that
//! implementation. A Store crate takes this crate in its `[dev-dependencies]` only, so nothing
//! here reaches a build that is not a test (snailbox-8qt.1.8).

use snailbox::idempotency_key::IdempotencyKey;
use snailbox::listing::Limit;
use snailbox::message::{DeliveryState, IdPrefix, MessageId, Name, NewMessage, Receivers};
use snailbox::store::{IdArgument, ListFilter, Store, StoreError};

/// Defines a `#[test]` per behaviour of `snailbox_store_tests` in the module it is called in.
/// `$fresh` is an expression evaluated once per test to a pair `(keep_alive, store)`: `store` is
/// a new Store holding no Message, and `keep_alive` is whatever must outlive it (a temporary
/// folder, say; `()` when nothing does).
#[macro_export]
macro_rules! store_behaviour_tests {
    ($fresh:expr) => {
        $crate::store_behaviour_tests!(@each $fresh;
            a_created_message_is_shown_in_full,
            a_message_is_shown_by_a_prefix_of_its_id,
            a_reply_shows_the_message_it_replies_to,
            a_reply_to_no_message_is_refused,
            showing_an_id_no_message_starts_with_is_refused,
            showing_a_prefix_several_messages_start_with_is_refused,
            list_refuses_a_filter_prefix_several_messages_start_with,
            inbox_mark_refuses_a_prefix_several_messages_start_with_and_marks_none,
            list_returns_messages_oldest_first,
            list_narrows_by_receiver_and_sender,
            list_keeps_the_newest_up_to_its_limit,
            list_pages_forward_from_after,
            list_pages_backward_from_before,
            list_upthread_gives_the_message_and_the_messages_it_replies_to,
            list_downthread_gives_the_message_and_the_replies_beneath_it,
            list_thread_gives_upthread_and_downthread_but_not_other_branches,
            list_refuses_a_filter_prefix_no_message_starts_with,
            inbox_list_returns_the_receivers_deliveries_with_their_state,
            inbox_list_passes_over_states_not_asked_for,
            inbox_mark_sets_the_state_of_each_delivery,
            inbox_mark_refuses_a_prefix_no_message_starts_with_and_marks_none,
            inbox_mark_refuses_a_message_with_no_delivery_and_marks_none,
            creating_again_with_the_same_key_and_content_gives_the_stored_id_and_stores_one,
            creating_with_a_key_kept_for_other_content_is_refused_and_stores_nothing,
            the_same_content_under_two_keys_is_stored_twice,
        );
    };
    (@each $fresh:expr; $($behaviour:ident),+ $(,)?) => {
        $(
            #[test]
            fn $behaviour() {
                let (_keep_alive, mut store) = $fresh;
                $crate::$behaviour(&mut store);
            }
        )+
    };
}

fn name(text: &str) -> Name {
    text.parse().expect("the name is not blank")
}

fn prefix(text: &str) -> IdPrefix {
    text.parse().expect("the prefix is valid")
}

fn full_prefix(id: &MessageId) -> IdPrefix {
    prefix(&id.to_string())
}

fn names(texts: &[&str]) -> Receivers {
    texts
        .iter()
        .map(|text| name(text))
        .collect::<Vec<_>>()
        .try_into()
        .expect("each Receiver is named once")
}

fn send<S: Store>(
    store: &mut S,
    sender: &str,
    receivers: &[&str],
    reply_to: Option<&MessageId>,
) -> MessageId {
    store
        .create(
            &IdempotencyKey::random(),
            &NewMessage {
                sender: name(sender),
                receivers: names(receivers),
                subject: "hi".parse().expect("the subject is not blank"),
                body: None,
                reply_to: reply_to.map(full_prefix),
            },
        )
        .expect("the Message is stored")
}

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

fn ids<E: AsRef<MessageId>>(entries: &[E]) -> Vec<String> {
    entries
        .iter()
        .map(|entry| entry.as_ref().to_string())
        .collect()
}

fn id_texts(ids: &[&MessageId]) -> Vec<String> {
    ids.iter().map(|id| id.to_string()).collect()
}

fn limit(count: &str) -> Limit {
    count.parse().expect("the limit is valid")
}

fn assert_no_message(error: StoreError, expected: fn(&IdArgument) -> bool, context: &str) {
    match error {
        StoreError::NoMessage { argument, .. } if expected(&argument) => {}
        other => panic!("{context}: refused for another reason: {other}"),
    }
}

pub fn a_created_message_is_shown_in_full<S: Store>(store: &mut S) {
    let id = store
        .create(&IdempotencyKey::random(), &lunch(None))
        .expect("the Message is stored");

    let shown = store.show(&full_prefix(&id)).expect("the Message is shown");

    assert_eq!(shown.id.to_string(), id.to_string());
    assert_eq!(shown.sender, name("alice"));
    assert_eq!(shown.subject.as_str(), "lunch");
    assert_eq!(shown.body.as_deref(), Some("noon?"));
    assert!(shown.parent.is_none());
    let deliveries: Vec<(&str, &str)> = shown
        .per_receiver
        .iter()
        .map(|delivery| (delivery.receiver.as_str(), delivery.state.as_str()))
        .collect();
    assert_eq!(deliveries, [("bob", "unread"), ("carol", "unread")]);
}

pub fn a_message_is_shown_by_a_prefix_of_its_id<S: Store>(store: &mut S) {
    let id = send(store, "alice", &["bob"], None);
    let short = id.to_string()[..8].to_owned();

    let shown = store.show(&prefix(&short)).expect("the prefix names it");

    assert_eq!(shown.id.to_string(), id.to_string());
}

pub fn a_reply_shows_the_message_it_replies_to<S: Store>(store: &mut S) {
    let parent = send(store, "alice", &["bob"], None);
    let reply = send(store, "bob", &["alice"], Some(&parent));

    let shown = store
        .show(&full_prefix(&reply))
        .expect("the reply is shown");

    assert_eq!(
        shown.parent.expect("a reply has a parent").to_string(),
        parent.to_string()
    );
}

pub fn a_reply_to_no_message_is_refused<S: Store>(store: &mut S) {
    let new = NewMessage {
        sender: name("alice"),
        receivers: vec![name("bob")]
            .try_into()
            .expect("each Receiver is named once"),
        subject: "hi".parse().expect("the subject is not blank"),
        body: None,
        reply_to: Some(prefix("abcdef")),
    };

    let error = store
        .create(&IdempotencyKey::random(), &new)
        .expect_err("there is nothing to reply to");

    assert_no_message(error, |a| matches!(a, IdArgument::ReplyTo), "create");
}

pub fn showing_an_id_no_message_starts_with_is_refused<S: Store>(store: &mut S) {
    send(store, "alice", &["bob"], None);
    // A UUID has no `z`, so no id starts with it.
    let error = store
        .show(&prefix("z"))
        .expect_err("no Message starts with z");

    assert_no_message(error, |a| matches!(a, IdArgument::Show), "show");
}

/// Stores 17 Messages to alice's receiver bob and returns a first hex digit that several of their
/// ids start with, as a prefix, with the ids that do. An id starts with one of 16 hex digits, so
/// among 17 Messages two share the first.
fn a_prefix_several_messages_start_with<S: Store>(store: &mut S) -> (IdPrefix, Vec<String>) {
    let stored: Vec<MessageId> = (0..17)
        .map(|_| send(store, "alice", &["bob"], None))
        .collect();
    let shared = stored
        .iter()
        .map(|id| id.to_string()[..1].to_owned())
        .find(|first| {
            stored
                .iter()
                .filter(|id| id.to_string().starts_with(first.as_str()))
                .count()
                > 1
        })
        .expect("17 ids share a first digit");
    let mut expected: Vec<String> = stored
        .iter()
        .map(MessageId::to_string)
        .filter(|id| id.starts_with(&shared))
        .collect();
    expected.sort();
    (prefix(&shared), expected)
}

fn assert_several_messages(error: StoreError, expected: &[String]) {
    let StoreError::SeveralMessages { ids, .. } = error else {
        panic!("refused for another reason: {error}");
    };
    let mut listed: Vec<String> = ids.iter().map(MessageId::to_string).collect();
    listed.sort();
    assert_eq!(listed, expected);
}

pub fn showing_a_prefix_several_messages_start_with_is_refused<S: Store>(store: &mut S) {
    let (shared, expected) = a_prefix_several_messages_start_with(store);

    let error = store.show(&shared).expect_err("the prefix is shared");

    assert_several_messages(error, &expected);
}

pub fn list_refuses_a_filter_prefix_several_messages_start_with<S: Store>(store: &mut S) {
    let (shared, expected) = a_prefix_several_messages_start_with(store);
    let setters: [fn(&mut ListFilter, IdPrefix); 5] = [
        |f, p| f.after = Some(p),
        |f, p| f.before = Some(p),
        |f, p| f.upthread = Some(p),
        |f, p| f.downthread = Some(p),
        |f, p| f.thread = Some(p),
    ];

    for set in setters {
        let mut filter = unfiltered(Limit::default());
        set(&mut filter, shared.clone());

        let error = store.list(None, &filter).expect_err("the prefix is shared");

        assert_several_messages(error, &expected);
    }
}

pub fn inbox_mark_refuses_a_prefix_several_messages_start_with_and_marks_none<S: Store>(
    store: &mut S,
) {
    let (shared, expected) = a_prefix_several_messages_start_with(store);
    let bob = name("bob");

    let error = store
        .inbox_mut(&bob)
        .mark(DeliveryState::Read, &[shared])
        .expect_err("the prefix is shared");

    assert_several_messages(error, &expected);
    let listing = store
        .inbox(&bob)
        .list(&[DeliveryState::Unread], &unfiltered(limit("50")))
        .expect("the Inbox lists");
    assert_eq!(listing.entries.len(), 17);
}

pub fn list_returns_messages_oldest_first<S: Store>(store: &mut S) {
    let first = send(store, "alice", &["bob"], None);
    let second = send(store, "bob", &["alice"], None);
    let third = send(store, "alice", &["bob"], None);

    let listing = store
        .list(None, &unfiltered(Limit::default()))
        .expect("the Store lists");

    assert_eq!(ids(&listing.entries), id_texts(&[&first, &second, &third]));
    assert!(listing.left_out.is_none());
}

pub fn list_narrows_by_receiver_and_sender<S: Store>(store: &mut S) {
    let to_bob = send(store, "alice", &["bob"], None);
    let to_carol = send(store, "alice", &["carol"], None);
    let from_dave = send(store, "dave", &["bob", "carol"], None);

    let to = store
        .list(Some(&name("carol")), &unfiltered(Limit::default()))
        .expect("the Store lists");
    let mut from_filter = unfiltered(Limit::default());
    from_filter.from = Some(name("alice"));
    let from = store.list(None, &from_filter).expect("the Store lists");

    assert_eq!(ids(&to.entries), id_texts(&[&to_carol, &from_dave]));
    assert_eq!(ids(&from.entries), id_texts(&[&to_bob, &to_carol]));
}

pub fn list_keeps_the_newest_up_to_its_limit<S: Store>(store: &mut S) {
    let sent: Vec<MessageId> = (0..5)
        .map(|_| send(store, "alice", &["bob"], None))
        .collect();

    let listing = store
        .list(None, &unfiltered(limit("3")))
        .expect("the Store lists");

    assert_eq!(
        ids(&listing.entries),
        id_texts(&[&sent[2], &sent[3], &sent[4]])
    );
    assert_eq!(listing.left_out.expect("two were left out").count, 2);
}

pub fn list_pages_forward_from_after<S: Store>(store: &mut S) {
    let sent: Vec<MessageId> = (0..5)
        .map(|_| send(store, "alice", &["bob"], None))
        .collect();
    let mut filter = unfiltered(limit("2"));
    filter.after = Some(full_prefix(&sent[0]));

    let listing = store.list(None, &filter).expect("the Store lists");

    assert_eq!(ids(&listing.entries), id_texts(&[&sent[1], &sent[2]]));
    assert_eq!(listing.left_out.expect("two were left out").count, 2);
}

pub fn list_pages_backward_from_before<S: Store>(store: &mut S) {
    let sent: Vec<MessageId> = (0..5)
        .map(|_| send(store, "alice", &["bob"], None))
        .collect();
    let mut filter = unfiltered(limit("2"));
    filter.before = Some(full_prefix(&sent[4]));

    let newest_page = store.list(None, &filter).expect("the Store lists");
    filter.before = Some(full_prefix(&sent[2]));
    let older_page = store.list(None, &filter).expect("the Store lists");

    assert_eq!(ids(&newest_page.entries), id_texts(&[&sent[2], &sent[3]]));
    assert_eq!(newest_page.left_out.expect("two were left out").count, 2);
    assert_eq!(ids(&older_page.entries), id_texts(&[&sent[0], &sent[1]]));
    assert!(older_page.left_out.is_none());
}

/// The ids of the Messages `messages_with_replies` stores in one Thread: `root`, `answer` (a
/// Reply to `root`), `answer_to_answer` (a Reply to `answer`) and `other_branch` (a second Reply
/// to `root`).
struct Replies {
    root: MessageId,
    answer: MessageId,
    answer_to_answer: MessageId,
    other_branch: MessageId,
}

/// Stores `root`, `answer`, `answer_to_answer` and `other_branch`, in that order, then a Message
/// in no Thread with them (its id is not returned), so a listing that wrongly includes it fails
/// the exact id comparison.
fn messages_with_replies<S: Store>(store: &mut S) -> Replies {
    let root = send(store, "alice", &["bob"], None);
    let answer = send(store, "bob", &["alice"], Some(&root));
    let answer_to_answer = send(store, "alice", &["bob"], Some(&answer));
    let other_branch = send(store, "carol", &["alice"], Some(&root));
    send(store, "dave", &["bob"], None);
    Replies {
        root,
        answer,
        answer_to_answer,
        other_branch,
    }
}

pub fn list_upthread_gives_the_message_and_the_messages_it_replies_to<S: Store>(store: &mut S) {
    let c = messages_with_replies(store);
    let mut filter = unfiltered(Limit::default());
    filter.upthread = Some(full_prefix(&c.answer_to_answer));

    let listing = store.list(None, &filter).expect("the Store lists");

    assert_eq!(
        ids(&listing.entries),
        id_texts(&[&c.root, &c.answer, &c.answer_to_answer])
    );
}

pub fn list_downthread_gives_the_message_and_the_replies_beneath_it<S: Store>(store: &mut S) {
    let c = messages_with_replies(store);
    let mut from_answer = unfiltered(Limit::default());
    from_answer.downthread = Some(full_prefix(&c.answer));
    let mut from_root = unfiltered(Limit::default());
    from_root.downthread = Some(full_prefix(&c.root));

    let beneath_answer = store.list(None, &from_answer).expect("the Store lists");
    let beneath_root = store.list(None, &from_root).expect("the Store lists");

    assert_eq!(
        ids(&beneath_answer.entries),
        id_texts(&[&c.answer, &c.answer_to_answer])
    );
    assert_eq!(
        ids(&beneath_root.entries),
        id_texts(&[&c.root, &c.answer, &c.answer_to_answer, &c.other_branch])
    );
}

pub fn list_thread_gives_upthread_and_downthread_but_not_other_branches<S: Store>(store: &mut S) {
    let c = messages_with_replies(store);
    let mut filter = unfiltered(Limit::default());
    filter.thread = Some(full_prefix(&c.answer));

    let listing = store.list(None, &filter).expect("the Store lists");

    assert_eq!(
        ids(&listing.entries),
        id_texts(&[&c.root, &c.answer, &c.answer_to_answer])
    );
}

pub fn list_refuses_a_filter_prefix_no_message_starts_with<S: Store>(store: &mut S) {
    send(store, "alice", &["bob"], None);
    type Set = fn(&mut ListFilter, IdPrefix);
    type Is = fn(&IdArgument) -> bool;
    let cases: [(Set, Is); 5] = [
        (|f, p| f.after = Some(p), |a| matches!(a, IdArgument::After)),
        (
            |f, p| f.before = Some(p),
            |a| matches!(a, IdArgument::Before),
        ),
        (
            |f, p| f.upthread = Some(p),
            |a| matches!(a, IdArgument::Upthread),
        ),
        (
            |f, p| f.downthread = Some(p),
            |a| matches!(a, IdArgument::Downthread),
        ),
        (
            |f, p| f.thread = Some(p),
            |a| matches!(a, IdArgument::Thread),
        ),
    ];

    for (set, is_expected) in cases {
        let mut filter = unfiltered(Limit::default());
        set(&mut filter, prefix("z"));

        let error = store
            .list(None, &filter)
            .expect_err("no Message starts with z");

        assert_no_message(error, is_expected, "list");
    }
}

pub fn inbox_list_returns_the_receivers_deliveries_with_their_state<S: Store>(store: &mut S) {
    let to_bob = send(store, "alice", &["bob"], None);
    send(store, "alice", &["carol"], None);
    let to_both = send(store, "alice", &["carol", "bob"], None);
    let bob = name("bob");

    let listing = store
        .inbox(&bob)
        .list(&[], &unfiltered(Limit::default()))
        .expect("the Inbox lists");

    assert_eq!(ids(&listing.entries), id_texts(&[&to_bob, &to_both]));
    for entry in &listing.entries {
        assert_eq!(entry.delivery.receiver, bob);
        assert_eq!(entry.delivery.state.as_str(), "unread");
    }
}

pub fn inbox_list_passes_over_states_not_asked_for<S: Store>(store: &mut S) {
    let first = send(store, "alice", &["bob"], None);
    let second = send(store, "alice", &["bob"], None);
    let third = send(store, "alice", &["bob"], None);
    let bob = name("bob");
    store
        .inbox_mut(&bob)
        .mark(DeliveryState::Read, &[full_prefix(&second)])
        .expect("the Delivery is marked");
    store
        .inbox_mut(&bob)
        .mark(DeliveryState::Archived, &[full_prefix(&third)])
        .expect("the Delivery is marked");

    let list = |states: &[DeliveryState], limit: Limit| {
        store
            .inbox(&bob)
            .list(states, &unfiltered(limit))
            .expect("the Inbox lists")
    };
    let unread = list(&[DeliveryState::Unread], Limit::default());
    let read_or_archived = list(
        &[DeliveryState::Read, DeliveryState::Archived],
        Limit::default(),
    );
    // The states narrow before the limit applies, so a limit of 1 keeps the one unread Delivery
    // rather than the newest of all three.
    let limited = list(&[DeliveryState::Unread], limit("1"));

    assert_eq!(ids(&unread.entries), id_texts(&[&first]));
    assert_eq!(ids(&read_or_archived.entries), id_texts(&[&second, &third]));
    assert_eq!(ids(&limited.entries), id_texts(&[&first]));
    assert!(limited.left_out.is_none());
}

pub fn inbox_mark_sets_the_state_of_each_delivery<S: Store>(store: &mut S) {
    let first = send(store, "alice", &["bob", "carol"], None);
    let second = send(store, "alice", &["bob"], None);
    let bob = name("bob");

    store
        .inbox_mut(&bob)
        .mark(
            DeliveryState::Archived,
            &[prefix(&first.to_string()[..8]), full_prefix(&second)],
        )
        .expect("the Deliveries are marked");

    let shown = store
        .show(&full_prefix(&first))
        .expect("the Message is shown");
    let states: Vec<(&str, &str)> = shown
        .per_receiver
        .iter()
        .map(|delivery| (delivery.receiver.as_str(), delivery.state.as_str()))
        .collect();
    assert_eq!(states, [("bob", "archived"), ("carol", "unread")]);
    let listing = store
        .inbox(&bob)
        .list(&[DeliveryState::Archived], &unfiltered(Limit::default()))
        .expect("the Inbox lists");
    assert_eq!(ids(&listing.entries), id_texts(&[&first, &second]));
}

pub fn inbox_mark_refuses_a_prefix_no_message_starts_with_and_marks_none<S: Store>(store: &mut S) {
    let id = send(store, "alice", &["bob"], None);
    let bob = name("bob");

    let error = store
        .inbox_mut(&bob)
        .mark(DeliveryState::Read, &[full_prefix(&id), prefix("z")])
        .expect_err("no Message starts with z");

    assert_no_message(error, |a| matches!(a, IdArgument::Mark), "inbox mark");
    let shown = store.show(&full_prefix(&id)).expect("the Message is shown");
    assert_eq!(shown.per_receiver[0].state.as_str(), "unread");
}

pub fn inbox_mark_refuses_a_message_with_no_delivery_and_marks_none<S: Store>(store: &mut S) {
    let to_bob = send(store, "alice", &["bob"], None);
    let to_carol = send(store, "alice", &["carol"], None);
    let bob = name("bob");

    let error = store
        .inbox_mut(&bob)
        .mark(
            DeliveryState::Read,
            &[full_prefix(&to_bob), full_prefix(&to_carol)],
        )
        .expect_err("carol's Message has no Delivery for bob");

    let StoreError::NoDelivery { id, receiver } = error else {
        panic!("refused for another reason: {error}");
    };
    assert_eq!(id.to_string(), to_carol.to_string());
    assert_eq!(receiver, bob);
    let shown = store
        .show(&full_prefix(&to_bob))
        .expect("the Message is shown");
    assert_eq!(shown.per_receiver[0].state.as_str(), "unread");
}

fn key(text: &str) -> IdempotencyKey {
    text.parse().expect("the key is not blank")
}

/// A Message from alice to bob and carol, with a body, replying to `reply_to` when given.
fn lunch(reply_to: Option<&MessageId>) -> NewMessage {
    NewMessage {
        sender: name("alice"),
        receivers: names(&["bob", "carol"]),
        subject: "lunch".parse().expect("the subject is not blank"),
        body: Some("noon?".parse().expect("the body is not empty")),
        reply_to: reply_to.map(full_prefix),
    }
}

fn stored_ids<S: Store>(store: &S) -> Vec<String> {
    ids(&store
        .list(None, &unfiltered(Limit::default()))
        .expect("the Store lists")
        .entries)
}

pub fn creating_again_with_the_same_key_and_content_gives_the_stored_id_and_stores_one<S: Store>(
    store: &mut S,
) {
    let parent = send(store, "dave", &["alice"], None);
    let first = store
        .create(&key("k-1"), &lunch(Some(&parent)))
        .expect("the Message is stored");

    let again = store
        .create(&key("k-1"), &lunch(Some(&parent)))
        .expect("the repeat gives the stored Message");

    assert_eq!(again.to_string(), first.to_string());
    assert_eq!(stored_ids(store), id_texts(&[&parent, &first]));
}

pub fn creating_with_a_key_kept_for_other_content_is_refused_and_stores_nothing<S: Store>(
    store: &mut S,
) {
    let parent = send(store, "dave", &["alice"], None);
    let other_parent = send(store, "dave", &["alice"], None);
    let first = store
        .create(&key("k-1"), &lunch(Some(&parent)))
        .expect("the Message is stored");
    type Change = fn(&mut NewMessage);
    let changes: [(&str, Change); 7] = [
        ("Sender", |m| m.sender = name("erin")),
        ("Receivers", |m| m.receivers = names(&["bob"])),
        ("Receiver order", |m| m.receivers = names(&["carol", "bob"])),
        ("subject", |m| {
            m.subject = "dinner".parse().expect("not blank")
        }),
        ("body", |m| {
            m.body = Some("one?".parse().expect("the body is not empty"))
        }),
        ("no body", |m| m.body = None),
        ("no parent", |m| m.reply_to = None),
    ];
    let mut other = |change: &str, new: &NewMessage| {
        let error = store
            .create(&key("k-1"), new)
            .expect_err("the key is kept for other content");
        let StoreError::KeyUsedForOtherContent { key } = error else {
            panic!("{change}: refused for another reason: {error}");
        };
        assert_eq!(key.to_string(), "k-1", "{change}");
    };

    for (change, apply) in changes {
        let mut new = lunch(Some(&parent));
        apply(&mut new);
        other(change, &new);
    }
    other("parent", &lunch(Some(&other_parent)));

    assert_eq!(
        stored_ids(store),
        id_texts(&[&parent, &other_parent, &first])
    );
}

pub fn the_same_content_under_two_keys_is_stored_twice<S: Store>(store: &mut S) {
    let first = store
        .create(&key("k-1"), &lunch(None))
        .expect("the Message is stored");

    let second = store
        .create(&key("k-2"), &lunch(None))
        .expect("the Message is stored again");

    assert_eq!(stored_ids(store), id_texts(&[&first, &second]));
}
