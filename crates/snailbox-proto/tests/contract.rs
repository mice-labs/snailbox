//! The snailbox.v1 contract as a client and a server built from the generated code see it: each
//! call is made through the generated client against a fake Store served by the generated server,
//! in process with no network, so a test passes only when the request and the answer cross the
//! generated encoding intact.

use std::future::Future;
use std::sync::{Arc, Mutex};

use prost::Message as _;
use prost_types::Timestamp;
use snailbox_proto::v1::left_out::Cursor;
use snailbox_proto::v1::store_client::StoreClient;
use snailbox_proto::v1::store_failure::Failure;
use snailbox_proto::v1::store_server::{Store, StoreServer};
use snailbox_proto::v1::{
    CreateRequest, CreateResponse, Delivery, DeliveryState, IdArgument, InboxEntry,
    InboxListRequest, InboxListResponse, InboxMarkRequest, InboxMarkResponse,
    KeyUsedForOtherContent, LeftOut, ListFilter, ListRequest, ListResponse, ListedMessage,
    NewMessage, NoDelivery, NoMessage, SeveralMessages, ShowRequest, ShowResponse, ShownMessage,
    StoreFailure,
};
use tonic::{Code, Request, Response, Status};

const STORED_ID: &str = "0b6f4a52-3c1e-4d8a-9f7b-2e5c6d7a8b9c";

/// 2026-12-01T12:00:00Z.
fn created_at() -> Timestamp {
    Timestamp {
        seconds: 1_796_126_400,
        nanos: 0,
    }
}

/// 2026-12-01T13:00:00Z.
fn state_changed_at() -> Timestamp {
    Timestamp {
        seconds: 1_796_130_000,
        nanos: 0,
    }
}

fn read_delivery() -> Delivery {
    Delivery {
        receiver: "bob".to_owned(),
        state: DeliveryState::Read.into(),
        state_changed_at: Some(state_changed_at()),
    }
}

fn shown_message() -> ShownMessage {
    ShownMessage {
        id: STORED_ID.to_owned(),
        sender: "alice".to_owned(),
        deliveries: vec![read_delivery()],
        subject: "lunch".to_owned(),
        body: Some("at noon".to_owned()),
        parent: None,
        created_at: Some(created_at()),
    }
}

fn listed_message() -> ListedMessage {
    ListedMessage {
        id: STORED_ID.to_owned(),
        sender: "alice".to_owned(),
        receivers: vec!["bob".to_owned()],
        subject: "lunch".to_owned(),
        body: None,
        parent: Some("7c1d9e2f-0a4b-4c6d-8e1f-3a5b7c9d1e2f".to_owned()),
        created_at: Some(created_at()),
    }
}

fn left_out_after() -> LeftOut {
    LeftOut {
        count: 3,
        cursor: Some(Cursor::After(STORED_ID.to_owned())),
    }
}

/// A filter with every field set, so a field the encoding dropped would show.
fn full_filter() -> ListFilter {
    ListFilter {
        from: Some("alice".to_owned()),
        after: Some("0b6f".to_owned()),
        before: Some("7c1d".to_owned()),
        upthread: Some("1a2b".to_owned()),
        downthread: Some("3c4d".to_owned()),
        thread: Some("5e6f".to_owned()),
        limit: 2,
    }
}

/// A Store that records the last request of each call it was sent and answers with fixed values.
#[derive(Default)]
struct FakeStore {
    created: Mutex<Option<CreateRequest>>,
    shown: Mutex<Option<ShowRequest>>,
    listed: Mutex<Option<ListRequest>>,
    inbox_listed: Mutex<Option<InboxListRequest>>,
    marked: Mutex<Option<InboxMarkRequest>>,
    /// When set, Show fails with this in its status details instead of answering.
    show_fails_with: Option<StoreFailure>,
}

fn record<T>(slot: &Mutex<Option<T>>, request: Request<T>) {
    *slot.lock().expect("no test thread panicked") = Some(request.into_inner());
}

fn recorded<T>(slot: &Mutex<Option<T>>) -> T {
    slot.lock()
        .expect("no test thread panicked")
        .take()
        .expect("the server received the request")
}

#[tonic::async_trait]
impl Store for FakeStore {
    async fn create(
        &self,
        request: Request<CreateRequest>,
    ) -> Result<Response<CreateResponse>, Status> {
        record(&self.created, request);
        Ok(Response::new(CreateResponse {
            id: STORED_ID.to_owned(),
        }))
    }

    async fn show(&self, request: Request<ShowRequest>) -> Result<Response<ShowResponse>, Status> {
        record(&self.shown, request);
        if let Some(failure) = &self.show_fails_with {
            return Err(Status::with_details(
                Code::NotFound,
                "the fake Store fails",
                failure.encode_to_vec().into(),
            ));
        }
        Ok(Response::new(ShowResponse {
            message: Some(shown_message()),
        }))
    }

    async fn list(&self, request: Request<ListRequest>) -> Result<Response<ListResponse>, Status> {
        record(&self.listed, request);
        Ok(Response::new(ListResponse {
            messages: vec![listed_message()],
            left_out: Some(left_out_after()),
        }))
    }

    async fn inbox_list(
        &self,
        request: Request<InboxListRequest>,
    ) -> Result<Response<InboxListResponse>, Status> {
        record(&self.inbox_listed, request);
        Ok(Response::new(InboxListResponse {
            entries: vec![InboxEntry {
                message: Some(listed_message()),
                delivery: Some(read_delivery()),
            }],
            left_out: None,
        }))
    }

    async fn inbox_mark(
        &self,
        request: Request<InboxMarkRequest>,
    ) -> Result<Response<InboxMarkResponse>, Status> {
        record(&self.marked, request);
        Ok(Response::new(InboxMarkResponse {}))
    }
}

/// A client whose calls reach `store` through the generated server, in process.
fn client_of(store: &Arc<FakeStore>) -> StoreClient<StoreServer<FakeStore>> {
    StoreClient::new(StoreServer::from_arc(Arc::clone(store)))
}

fn block_on<F: Future>(call: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .expect("a current-thread runtime builds")
        .block_on(call)
}

#[test]
fn create_carries_the_idempotency_key_and_the_new_message_and_answers_with_the_id() {
    let store = Arc::new(FakeStore::default());
    let new = NewMessage {
        sender: "alice".to_owned(),
        receivers: vec!["bob".to_owned(), "carol".to_owned()],
        subject: "lunch".to_owned(),
        body: Some("at noon".to_owned()),
        reply_to: Some("0b6f".to_owned()),
    };

    let answer = block_on(client_of(&store).create(CreateRequest {
        idempotency_key: "retry-1".to_owned(),
        message: Some(new.clone()),
    }))
    .expect("the fake Store stores it");

    assert_eq!(answer.into_inner().id, STORED_ID);
    let sent = recorded(&store.created);
    assert_eq!(sent.idempotency_key, "retry-1");
    assert_eq!(sent.message, Some(new));
}

#[test]
fn show_answers_with_the_message_its_deliveries_and_the_times_the_store_assigned() {
    let store = Arc::new(FakeStore::default());

    let answer = block_on(client_of(&store).show(ShowRequest {
        prefix: "0b6f".to_owned(),
    }))
    .expect("the fake Store has the Message");

    assert_eq!(answer.into_inner().message, Some(shown_message()));
    assert_eq!(recorded(&store.shown).prefix, "0b6f");
}

#[test]
fn list_carries_the_receiver_and_the_filter_and_answers_with_the_messages_and_what_was_left_out() {
    let store = Arc::new(FakeStore::default());
    let request = ListRequest {
        to: Some("bob".to_owned()),
        filter: Some(full_filter()),
    };

    let answer = block_on(client_of(&store).list(request.clone()))
        .expect("the fake Store lists")
        .into_inner();

    assert_eq!(answer.messages, vec![listed_message()]);
    assert_eq!(answer.left_out, Some(left_out_after()));
    assert_eq!(recorded(&store.listed), request);
}

#[test]
fn inbox_list_carries_the_receiver_the_states_and_the_filter_and_answers_with_each_delivery() {
    let store = Arc::new(FakeStore::default());
    let request = InboxListRequest {
        receiver: "bob".to_owned(),
        states: vec![DeliveryState::Unread.into(), DeliveryState::Read.into()],
        filter: Some(full_filter()),
    };

    let answer = block_on(client_of(&store).inbox_list(request.clone()))
        .expect("the fake Store lists the Inbox")
        .into_inner();

    assert_eq!(
        answer.entries,
        vec![InboxEntry {
            message: Some(listed_message()),
            delivery: Some(read_delivery()),
        }]
    );
    assert_eq!(answer.left_out, None);
    assert_eq!(recorded(&store.inbox_listed), request);
}

#[test]
fn inbox_mark_carries_the_receiver_the_state_and_every_prefix() {
    let store = Arc::new(FakeStore::default());
    let request = InboxMarkRequest {
        receiver: "bob".to_owned(),
        state: DeliveryState::Archived.into(),
        prefixes: vec!["0b6f".to_owned(), "7c1d".to_owned()],
    };

    block_on(client_of(&store).inbox_mark(request.clone())).expect("the fake Store marks");

    assert_eq!(recorded(&store.marked), request);
}

/// Fails a Show with `failure` encoded in the status details, and returns the StoreFailure the
/// client decodes from the details it receives.
fn failure_received(failure: StoreFailure) -> StoreFailure {
    let store = Arc::new(FakeStore {
        show_fails_with: Some(failure),
        ..FakeStore::default()
    });

    let status = block_on(client_of(&store).show(ShowRequest {
        prefix: "0b6f".to_owned(),
    }))
    .expect_err("the fake Store fails the Show");

    StoreFailure::decode(status.details()).expect("the details hold a StoreFailure")
}

#[test]
fn no_message_crosses_with_the_argument_and_the_prefix() {
    let failure = StoreFailure {
        failure: Some(Failure::NoMessage(NoMessage {
            argument: IdArgument::ReplyTo.into(),
            prefix: "0b6f".to_owned(),
        })),
    };

    assert_eq!(failure_received(failure.clone()), failure);
}

#[test]
fn several_messages_crosses_with_the_prefix_and_every_matching_id() {
    let failure = StoreFailure {
        failure: Some(Failure::SeveralMessages(SeveralMessages {
            prefix: "0b".to_owned(),
            ids: vec![
                STORED_ID.to_owned(),
                "0b1d9e2f-0a4b-4c6d-8e1f-3a5b7c9d1e2f".to_owned(),
            ],
        })),
    };

    assert_eq!(failure_received(failure.clone()), failure);
}

#[test]
fn no_delivery_crosses_with_the_message_id_and_the_receiver() {
    let failure = StoreFailure {
        failure: Some(Failure::NoDelivery(NoDelivery {
            id: STORED_ID.to_owned(),
            receiver: "dave".to_owned(),
        })),
    };

    assert_eq!(failure_received(failure.clone()), failure);
}

#[test]
fn key_used_for_other_content_crosses_with_the_idempotency_key() {
    let failure = StoreFailure {
        failure: Some(Failure::KeyUsedForOtherContent(KeyUsedForOtherContent {
            idempotency_key: "retry-1".to_owned(),
        })),
    };

    assert_eq!(failure_received(failure.clone()), failure);
}
