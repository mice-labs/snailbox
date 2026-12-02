//! The conversions between snailbox's core types and the generated snailbox.v1 messages: each
//! request and response of the five calls goes from a core value to its generated message and
//! back to an equal value, and a generated value no core type holds fails with a named error.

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
        body: Some("at noon".to_owned()),
        reply_to: Some(prefix("0b6f")),
    }
}

#[test]
fn a_create_request_carries_the_idempotency_key_and_the_new_message_there_and_back() {
    let key: IdempotencyKey = "retry-1".parse().expect("the key is not blank");
    let new = lunch();

    let request = CreateRequest::from((&key, &new));

    assert_eq!(request.idempotency_key, "retry-1");
    let (key_back, new_back) =
        <(IdempotencyKey, NewMessage)>::try_from(request).expect("the request is valid");
    assert_eq!(key_back, key);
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

    let request = ListRequest::from((Some(&to), &filter));

    assert_eq!(request.filter.as_ref().map(|filter| filter.limit), Some(2));
    let (to_back, filter_back) =
        <(Option<Name>, ListFilter)>::try_from(request).expect("the request is valid");
    assert_eq!(to_back, Some(to));
    assert_eq!(filter_back, filter);
}

#[test]
fn a_zero_limit_is_refused() {
    let mut request = ListRequest::from((None, &full_filter()));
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

#[test]
fn a_list_response_carries_the_messages_and_what_was_left_out_before_them_there_and_back() {
    let listing = || Listing {
        entries: vec![listed_lunch()],
        left_out: Some(LeftOut {
            count: 3,
            cursor: Cursor::Before(id(STORED_ID)),
        }),
    };

    let response = ListResponse::from(listing());

    assert_eq!(
        response.left_out.as_ref().map(|left_out| left_out.count),
        Some(3)
    );
    assert_eq!(
        Listing::try_from(response).expect("the response is valid"),
        listing()
    );
}

#[test]
fn a_list_response_carries_what_was_left_out_after_the_messages_there_and_back() {
    let listing = || Listing {
        entries: vec![listed_lunch()],
        left_out: Some(LeftOut {
            count: 1,
            cursor: Cursor::After(id(STORED_ID)),
        }),
    };

    assert_eq!(
        Listing::try_from(ListResponse::from(listing())).expect("the response is valid"),
        listing()
    );
}

#[test]
fn a_list_response_with_nothing_left_out_carries_no_left_out_there_and_back() {
    let listing = || Listing {
        entries: vec![listed_lunch()],
        left_out: None,
    };

    let response = ListResponse::from(listing());

    assert_eq!(response.left_out, None);
    assert_eq!(
        Listing::try_from(response).expect("the response is valid"),
        listing()
    );
}

#[test]
fn an_inbox_list_request_carries_the_receiver_the_states_and_the_filter_there_and_back() {
    let receiver = name("bob");
    let states = [DeliveryState::Unread, DeliveryState::Archived];
    let filter = full_filter();

    let request = InboxListRequest::from((&receiver, &states[..], &filter));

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

#[test]
fn an_inbox_list_response_carries_each_message_with_its_delivery_there_and_back() {
    let listing = || Listing {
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
    };

    assert_eq!(
        Listing::try_from(InboxListResponse::from(listing())).expect("the response is valid"),
        listing()
    );
}

#[test]
fn an_inbox_mark_request_carries_the_receiver_the_state_and_every_prefix_there_and_back() {
    let receiver = name("bob");
    let prefixes = [prefix("0b6f"), prefix("7c1d")];

    let request = InboxMarkRequest::from((&receiver, DeliveryState::Read, &prefixes[..]));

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

#[test]
fn an_empty_name_is_refused_naming_its_field() {
    let mut request =
        CreateRequest::from((&"retry-1".parse().expect("the key is not blank"), &lunch()));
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
