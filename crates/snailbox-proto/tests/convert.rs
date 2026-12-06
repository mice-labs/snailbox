//! The conversions between snailbox's core types and the generated snailbox.v1 messages: each
//! request and response of the five calls goes from a core value to its generated message and
//! back to an equal value, and each case below of a generated value a core type refuses fails
//! with its named error, one case per test. `TooLarge` has no case: on a 64-bit target every
//! wire count fits in a `usize`.

use chrono::{DateTime, TimeZone, Utc};
use snailbox::idempotency_key::IdempotencyKey;
use snailbox::listing::{Cursor, InvalidLimit, LeftOut, Limit, Listing};
use snailbox::message::{
    Delivery, DeliveryState, IdPrefix, InboxEntry, InvalidValue, ListedMessage, Message, MessageId,
    Name, NewMessage, Receivers, ShownMessage,
};
use snailbox::store::ListFilter;
use snailbox_proto::convert::FromWireError;
use snailbox_proto::v1::{
    self, CreateRequest, CreateResponse, InboxListRequest, InboxListResponse, InboxMarkRequest,
    InboxMarkResponse, ListRequest, ListResponse, ShowRequest, ShowResponse,
};

const STORED_ID: &str = "0b6f4a52-3c1e-4d8a-9f7b-2e5c6d7a8b9c";
const PARENT_ID: &str = "7c1d9e2f-0a4b-4c6d-8e1f-3a5b7c9d1e2f";

fn id(text: &str) -> MessageId {
    text.parse().expect("the text is a Message id")
}

/// 2026-12-01T12:00:00Z.
fn created_at() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 1, 12, 0, 0)
        .single()
        .expect("a valid time")
}

/// 2026-12-01T13:00:00.250Z, with a fraction so a dropped one would show.
fn state_changed_at() -> DateTime<Utc> {
    created_at() + chrono::Duration::milliseconds(3_600_250)
}

fn shown_lunch() -> ShownMessage {
    Message {
        id: id(STORED_ID),
        sender: name("alice"),
        per_receiver: vec![
            Delivery {
                receiver: name("bob"),
                state: DeliveryState::Read,
                state_changed_at: state_changed_at(),
            },
            Delivery {
                receiver: name("carol"),
                state: DeliveryState::Archived,
                state_changed_at: created_at(),
            },
        ],
        subject: "lunch".parse().expect("the subject is not blank"),
        body: Some("at noon".to_owned()),
        parent: Some(id(PARENT_ID)),
        created_at: created_at(),
    }
}

fn prefix(text: &str) -> IdPrefix {
    text.parse().expect("the prefix is not empty")
}

fn name(text: &str) -> Name {
    text.parse().expect("the name is not blank")
}

fn lunch() -> NewMessage {
    NewMessage {
        sender: name("alice"),
        receivers: Receivers::try_from(vec![name("bob"), name("carol")])
            .expect("no Receiver is named twice"),
        subject: "lunch".parse().expect("the subject is not blank"),
        body: Some("at noon".parse().expect("the body is not empty")),
        reply_to: Some(prefix("0b6f")),
    }
}

#[test]
fn a_create_request_carries_the_idempotency_key_and_the_new_message_there_and_back() {
    let key: IdempotencyKey = "retry-1".parse().expect("the key is not blank");
    let new = lunch();

    let request = CreateRequest::new(&key, &new);

    assert_eq!(request.idempotency_key, "retry-1");
    let (key_back, new_back) =
        <(IdempotencyKey, NewMessage)>::try_from(request).expect("the request is valid");
    assert_eq!(key_back, key);
    assert_eq!(new_back, new);
}

#[test]
fn a_create_request_with_no_body_and_no_reply_to_carries_neither_there_and_back() {
    let key: IdempotencyKey = "retry-1".parse().expect("the key is not blank");
    let new = NewMessage {
        body: None,
        reply_to: None,
        ..lunch()
    };

    let request = CreateRequest::new(&key, &new);

    let message = request.message.as_ref().expect("the message is set");
    assert_eq!((&message.body, &message.reply_to), (&None, &None));
    let (_, new_back) =
        <(IdempotencyKey, NewMessage)>::try_from(request).expect("the request is valid");
    assert_eq!(new_back, new);
}

#[test]
fn a_show_request_carries_the_prefix_there_and_back() {
    let sent = prefix("0b6f");

    let request = ShowRequest::from(&sent);

    assert_eq!(request.prefix, "0b6f");
    assert_eq!(
        IdPrefix::try_from(request).expect("the prefix is not empty"),
        sent
    );
}

/// A filter with every field set, so a field the conversion dropped would show.
fn full_filter() -> ListFilter {
    ListFilter {
        from: Some(name("alice")),
        after: Some(prefix("0b6f")),
        before: Some(prefix("7c1d")),
        upthread: Some(prefix("1a2b")),
        downthread: Some(prefix("3c4d")),
        thread: Some(prefix("5e6f")),
        limit: Limit::try_from(2).expect("2 is a Limit"),
    }
}

#[test]
fn a_list_request_carries_the_receiver_and_every_filter_field_there_and_back() {
    let to = name("bob");
    let filter = full_filter();

    let request = ListRequest::new(Some(&to), &filter);

    assert_eq!(request.filter.as_ref().map(|filter| filter.limit), Some(2));
    let (to_back, filter_back) =
        <(Option<Name>, ListFilter)>::try_from(request).expect("the request is valid");
    assert_eq!(to_back, Some(to));
    assert_eq!(filter_back, filter);
}

/// A filter with no field set but its Limit, so a `None` the conversion filled would show.
fn empty_filter() -> ListFilter {
    ListFilter {
        from: None,
        after: None,
        before: None,
        upthread: None,
        downthread: None,
        thread: None,
        limit: Limit::try_from(2).expect("2 is a Limit"),
    }
}

#[test]
fn a_list_request_with_no_receiver_and_an_empty_filter_carries_no_field_there_and_back() {
    let filter = empty_filter();

    let request = ListRequest::new(None, &filter);

    assert_eq!(request.to, None);
    assert_eq!(
        request.filter,
        Some(v1::ListFilter {
            from: None,
            after: None,
            before: None,
            upthread: None,
            downthread: None,
            thread: None,
            limit: 2,
        })
    );
    let (to_back, filter_back) =
        <(Option<Name>, ListFilter)>::try_from(request).expect("the request is valid");
    assert_eq!(to_back, None);
    assert_eq!(filter_back, filter);
}

#[test]
fn a_zero_limit_is_refused() {
    let mut request = ListRequest::new(None, &full_filter());
    request.filter.as_mut().expect("the filter is set").limit = 0;

    let error = <(Option<Name>, ListFilter)>::try_from(request).expect_err("0 is no Limit");

    assert!(matches!(
        error,
        FromWireError::InvalidLimit(InvalidLimit::Zero)
    ));
    assert_eq!(error.to_string(), "the limit field holds no valid Limit");
}

fn listed_lunch() -> ListedMessage {
    Message {
        id: id(STORED_ID),
        sender: name("alice"),
        per_receiver: vec![name("bob"), name("carol")],
        subject: "lunch".parse().expect("the subject is not blank"),
        body: None,
        parent: Some(id(PARENT_ID)),
        created_at: created_at(),
    }
}

fn listing_left_out_before() -> Listing {
    Listing {
        entries: vec![listed_lunch()],
        left_out: Some(LeftOut {
            count: 3,
            cursor: Cursor::Before(id(STORED_ID)),
        }),
    }
}

#[test]
fn a_list_response_carries_the_messages_and_what_was_left_out_before_them_there_and_back() {
    let response = ListResponse::from(listing_left_out_before());

    assert_eq!(
        response.left_out.as_ref().map(|left_out| left_out.count),
        Some(3)
    );
    assert_eq!(
        Listing::try_from(response).expect("the response is valid"),
        listing_left_out_before()
    );
}

fn listing_left_out_after() -> Listing {
    Listing {
        entries: vec![listed_lunch()],
        left_out: Some(LeftOut {
            count: 1,
            cursor: Cursor::After(id(STORED_ID)),
        }),
    }
}

#[test]
fn a_list_response_carries_what_was_left_out_after_the_messages_there_and_back() {
    assert_eq!(
        Listing::try_from(ListResponse::from(listing_left_out_after()))
            .expect("the response is valid"),
        listing_left_out_after()
    );
}

fn listing_with_nothing_left_out() -> Listing {
    Listing {
        entries: vec![listed_lunch()],
        left_out: None,
    }
}

#[test]
fn a_list_response_with_nothing_left_out_carries_no_left_out_there_and_back() {
    let response = ListResponse::from(listing_with_nothing_left_out());

    assert_eq!(response.left_out, None);
    assert_eq!(
        Listing::try_from(response).expect("the response is valid"),
        listing_with_nothing_left_out()
    );
}

#[test]
fn an_inbox_list_request_carries_the_receiver_the_states_and_the_filter_there_and_back() {
    let receiver = name("bob");
    let states = [DeliveryState::Unread, DeliveryState::Archived];
    let filter = full_filter();

    let request = InboxListRequest::new(&receiver, &states[..], &filter);

    assert_eq!(
        request.states,
        vec![
            v1::DeliveryState::Unread as i32,
            v1::DeliveryState::Archived as i32
        ]
    );
    let (receiver_back, states_back, filter_back) =
        <(Name, Vec<DeliveryState>, ListFilter)>::try_from(request).expect("the request is valid");
    assert_eq!(receiver_back, receiver);
    assert_eq!(states_back, states);
    assert_eq!(filter_back, filter);
}

fn inbox_listing() -> Listing<InboxEntry> {
    Listing {
        entries: vec![InboxEntry {
            message: listed_lunch(),
            delivery: Delivery {
                receiver: name("bob"),
                state: DeliveryState::Unread,
                state_changed_at: state_changed_at(),
            },
        }],
        left_out: Some(LeftOut {
            count: 2,
            cursor: Cursor::After(id(STORED_ID)),
        }),
    }
}

fn inbox_list_response() -> InboxListResponse {
    InboxListResponse::from(inbox_listing())
}

#[test]
fn an_inbox_list_response_carries_each_message_with_its_delivery_there_and_back() {
    assert_eq!(
        Listing::try_from(inbox_list_response()).expect("the response is valid"),
        inbox_listing()
    );
}

#[test]
fn an_inbox_mark_request_carries_the_receiver_the_state_and_every_prefix_there_and_back() {
    let receiver = name("bob");
    let prefixes = [prefix("0b6f"), prefix("7c1d")];

    let request = InboxMarkRequest::new(&receiver, DeliveryState::Read, &prefixes[..]);

    assert_eq!(request.state, v1::DeliveryState::Read as i32);
    let (receiver_back, state_back, prefixes_back) =
        <(Name, DeliveryState, Vec<IdPrefix>)>::try_from(request).expect("the request is valid");
    assert_eq!(receiver_back, receiver);
    assert_eq!(state_back, DeliveryState::Read);
    assert_eq!(prefixes_back, prefixes);
}

#[test]
fn an_inbox_mark_response_carries_nothing_there_and_back() {
    let response = InboxMarkResponse::from(());

    assert_eq!(response, InboxMarkResponse {});
    let (): () = response.into();
}

#[test]
fn a_create_response_carries_the_id_there_and_back() {
    let response = CreateResponse::from(id(STORED_ID));

    assert_eq!(response.id, STORED_ID);
    assert_eq!(
        MessageId::try_from(response).expect("the id is valid"),
        id(STORED_ID)
    );
}

#[test]
fn a_show_response_carries_the_message_its_deliveries_and_their_times_there_and_back() {
    let response = ShowResponse::from(shown_lunch());

    let message = response.message.as_ref().expect("the message is set");
    assert_eq!(
        message.created_at.map(|time| time.seconds),
        Some(1_796_126_400)
    );
    assert_eq!(message.deliveries[0].state, v1::DeliveryState::Read as i32);
    assert_eq!(
        ShownMessage::try_from(response).expect("the response is valid"),
        shown_lunch()
    );
}

fn shown_lunch_with_no_body_and_no_parent() -> ShownMessage {
    ShownMessage {
        body: None,
        parent: None,
        ..shown_lunch()
    }
}

#[test]
fn a_show_response_for_a_message_with_no_body_and_no_parent_carries_neither_there_and_back() {
    let response = ShowResponse::from(shown_lunch_with_no_body_and_no_parent());

    let message = response.message.as_ref().expect("the message is set");
    assert_eq!((&message.body, &message.parent), (&None, &None));
    assert_eq!(
        ShownMessage::try_from(response).expect("the response is valid"),
        shown_lunch_with_no_body_and_no_parent()
    );
}

#[test]
fn a_malformed_message_id_is_refused_naming_its_field() {
    let error = MessageId::try_from(CreateResponse {
        id: "not-an-id".to_owned(),
    })
    .expect_err("not-an-id is not a Message id");

    assert!(matches!(
        error,
        FromWireError::InvalidValue {
            field: "id",
            cause: InvalidValue::NotAMessageId(_)
        }
    ));
    assert_eq!(error.to_string(), "the id field holds no valid value");
}

fn create_request() -> CreateRequest {
    CreateRequest::new(&"retry-1".parse().expect("the key is not blank"), &lunch())
}

#[test]
fn an_empty_name_is_refused_naming_its_field() {
    let mut request = create_request();
    request.message.as_mut().expect("the message is set").sender = String::new();

    let error =
        <(IdempotencyKey, NewMessage)>::try_from(request).expect_err("an empty Sender is refused");

    assert!(matches!(
        error,
        FromWireError::InvalidValue {
            field: "sender",
            cause: InvalidValue::BlankName
        }
    ));
    assert_eq!(error.to_string(), "the sender field holds no valid value");
}

#[test]
fn an_empty_body_is_refused_naming_its_field() {
    let mut request = create_request();
    request.message.as_mut().expect("the message is set").body = Some(String::new());

    let error =
        <(IdempotencyKey, NewMessage)>::try_from(request).expect_err("an empty body is refused");

    assert!(matches!(
        error,
        FromWireError::InvalidValue {
            field: "body",
            cause: InvalidValue::EmptyBody
        }
    ));
    assert_eq!(error.to_string(), "the body field holds no valid value");
}

#[test]
fn an_unknown_delivery_state_is_refused_with_its_number() {
    let mut response = ShowResponse::from(shown_lunch());
    response
        .message
        .as_mut()
        .expect("the message is set")
        .deliveries[0]
        .state = 9;

    let error = ShownMessage::try_from(response).expect_err("9 is no Delivery state");

    assert!(matches!(error, FromWireError::UnknownDeliveryState(9)));
    assert_eq!(error.to_string(), "9 is not a Delivery state");
}

#[test]
fn an_unspecified_delivery_state_is_refused_with_its_number() {
    let mut request = InboxMarkRequest::new(&name("bob"), DeliveryState::Read, &[][..]);
    request.state = v1::DeliveryState::Unspecified as i32;

    let error = <(Name, DeliveryState, Vec<IdPrefix>)>::try_from(request)
        .expect_err("DELIVERY_STATE_UNSPECIFIED is no Delivery state");

    assert!(matches!(error, FromWireError::UnknownDeliveryState(0)));
    assert_eq!(error.to_string(), "0 is not a Delivery state");
}

#[test]
fn a_blank_idempotency_key_is_refused() {
    let mut request = create_request();
    request.idempotency_key = "  ".to_owned();

    let error =
        <(IdempotencyKey, NewMessage)>::try_from(request).expect_err("a blank key is refused");

    assert!(matches!(error, FromWireError::InvalidKey(_)));
    assert_eq!(
        error.to_string(),
        "the idempotency_key field holds no valid Idempotency key"
    );
}

#[test]
fn a_receiver_named_twice_is_refused_naming_the_receivers_field() {
    let mut request = create_request();
    request
        .message
        .as_mut()
        .expect("the message is set")
        .receivers = vec!["bob".to_owned(), "bob".to_owned()];

    let error = <(IdempotencyKey, NewMessage)>::try_from(request)
        .expect_err("a repeated Receiver is refused");

    assert!(matches!(
        &error,
        FromWireError::InvalidValue {
            field: "receivers",
            cause: InvalidValue::RepeatedReceiver(name)
        } if name.as_str() == "bob"
    ));
    assert_eq!(
        error.to_string(),
        "the receivers field holds no valid value"
    );
}

#[test]
fn a_create_request_without_its_message_is_refused() {
    let mut request = create_request();
    request.message = None;

    let error = <(IdempotencyKey, NewMessage)>::try_from(request)
        .expect_err("a request with no message is refused");

    assert!(matches!(error, FromWireError::MissingField("message")));
    assert_eq!(error.to_string(), "the message field is missing");
}

#[test]
fn a_list_request_without_its_filter_is_refused() {
    let mut request = ListRequest::new(None, &full_filter());
    request.filter = None;

    let error = <(Option<Name>, ListFilter)>::try_from(request)
        .expect_err("a request with no filter is refused");

    assert!(matches!(error, FromWireError::MissingField("filter")));
    assert_eq!(error.to_string(), "the filter field is missing");
}

#[test]
fn a_show_response_without_its_message_is_refused() {
    let error = ShownMessage::try_from(ShowResponse { message: None })
        .expect_err("a response with no message is refused");

    assert!(matches!(error, FromWireError::MissingField("message")));
    assert_eq!(error.to_string(), "the message field is missing");
}

#[test]
fn a_message_without_its_creation_time_is_refused() {
    let mut response = ShowResponse::from(shown_lunch());
    response
        .message
        .as_mut()
        .expect("the message is set")
        .created_at = None;

    let error = ShownMessage::try_from(response).expect_err("a message with no time is refused");

    assert!(matches!(error, FromWireError::MissingField("created_at")));
    assert_eq!(error.to_string(), "the created_at field is missing");
}

#[test]
fn an_inbox_entry_without_its_message_is_refused() {
    let mut response = inbox_list_response();
    response.entries[0].message = None;

    let error =
        Listing::<InboxEntry>::try_from(response).expect_err("an entry with no message is refused");

    assert!(matches!(error, FromWireError::MissingField("message")));
    assert_eq!(error.to_string(), "the message field is missing");
}

#[test]
fn an_inbox_entry_without_its_delivery_is_refused() {
    let mut response = inbox_list_response();
    response.entries[0].delivery = None;

    let error = Listing::<InboxEntry>::try_from(response)
        .expect_err("an entry with no delivery is refused");

    assert!(matches!(error, FromWireError::MissingField("delivery")));
    assert_eq!(error.to_string(), "the delivery field is missing");
}

#[test]
fn what_was_left_out_without_its_cursor_is_refused() {
    let mut response = inbox_list_response();
    response
        .left_out
        .as_mut()
        .expect("something is left out")
        .cursor = None;

    let error = Listing::<InboxEntry>::try_from(response)
        .expect_err("what was left out with no cursor is refused");

    assert!(matches!(error, FromWireError::MissingField("cursor")));
    assert_eq!(error.to_string(), "the cursor field is missing");
}

#[test]
fn a_cursor_carries_its_side_and_its_id_there_and_back() {
    for side in [Cursor::Before, Cursor::After] {
        assert_eq!(
            Cursor::try_from(v1::left_out::Cursor::from(side(id(STORED_ID))))
                .expect("the cursor is valid"),
            side(id(STORED_ID))
        );
    }
}

#[test]
fn a_cursor_before_a_malformed_id_is_refused_naming_the_before_field() {
    let error = Cursor::try_from(v1::left_out::Cursor::Before("not-an-id".to_owned()))
        .expect_err("not-an-id is not a Message id");

    assert!(matches!(
        error,
        FromWireError::InvalidValue {
            field: "before",
            cause: InvalidValue::NotAMessageId(_)
        }
    ));
    assert_eq!(error.to_string(), "the before field holds no valid value");
}

#[test]
fn a_cursor_after_a_malformed_id_is_refused_naming_the_after_field() {
    let error = Cursor::try_from(v1::left_out::Cursor::After("not-an-id".to_owned()))
        .expect_err("not-an-id is not a Message id");

    assert!(matches!(
        error,
        FromWireError::InvalidValue {
            field: "after",
            cause: InvalidValue::NotAMessageId(_)
        }
    ));
    assert_eq!(error.to_string(), "the after field holds no valid value");
}

/// The time is 11:59:59, the one second of a minute where chrono itself takes a second of
/// nanoseconds as a leap second, so only the conversion's own check refuses it.
#[test]
fn a_time_with_a_second_or_more_of_nanoseconds_is_refused_naming_its_field() {
    let mut response = ShowResponse::from(shown_lunch());
    let time = response
        .message
        .as_mut()
        .expect("the message is set")
        .created_at
        .as_mut()
        .expect("the time is set");
    time.seconds -= 1;
    time.nanos = 1_000_000_000;

    let error =
        ShownMessage::try_from(response).expect_err("a second of nanoseconds is no valid time");

    assert!(matches!(
        error,
        FromWireError::InvalidTime {
            field: "created_at"
        }
    ));
    assert_eq!(
        error.to_string(),
        "the created_at field holds no valid time"
    );
}
