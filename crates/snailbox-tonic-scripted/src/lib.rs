//! A snailbox.v1 service for tests, built from the generated server stubs: it answers each call
//! with the answer a test scripted for it (an unimplemented status when it scripted none) and
//! records every request it receives, keeping no Messages of its own. A test can cue it to drop
//! the connection a call arrives on instead of answering, to wait before answering, or to answer
//! one call with an Unavailable status. It listens on a port of 127.0.0.1 the system picks, so a
//! test reaches it at `address()` from its own process or from a `snailbox` command it runs. A
//! crate takes this one in its `[dev-dependencies]` only, so nothing here reaches a build that is
//! not a test.

mod connection;

use std::collections::VecDeque;
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use connection::{Cuttable, Cutter};
use snailbox_proto::v1::store_server::{Store, StoreServer};
use snailbox_proto::v1::{
    CreateRequest, CreateResponse, InboxListRequest, InboxListResponse, InboxMarkRequest,
    InboxMarkResponse, ListRequest, ListResponse, ShowRequest, ShowResponse,
};
use tokio::sync::oneshot;
use tokio_stream::wrappers::TcpListenerStream;
use tokio_stream::StreamExt as _;
use tonic::metadata::MetadataMap;
use tonic::transport::Server;
use tonic::{Request, Response, Status};

/// A request as the service received it: its metadata, where credentials would travel, its
/// message and when it arrived.
#[derive(Debug, Clone)]
pub struct Received<T> {
    pub metadata: MetadataMap,
    pub message: T,
    pub received_at: Instant,
}

/// What the service does with one call before, or instead of, answering it.
#[derive(Debug, Clone, Copy)]
pub enum Cue {
    /// Shut down the connection the call arrived on and never answer it.
    DropConnection,
    /// Wait this long, then answer.
    Delay(Duration),
    /// Answer with an Unavailable status instead of the scripted answer, as a busy server or a
    /// proxy with no server to forward to does.
    Unavailable,
}

/// The answer a call gives every time it is made until the test scripts another, or `None`
/// when the test scripted none, and the cues the next calls take, oldest first.
struct Scripted<Req, Resp> {
    answer: Mutex<Option<Result<Resp, Status>>>,
    cues: Mutex<VecDeque<Cue>>,
    received: Mutex<Vec<Received<Req>>>,
}

impl<Req, Resp> Default for Scripted<Req, Resp> {
    fn default() -> Self {
        Self {
            answer: Mutex::new(None),
            cues: Mutex::new(VecDeque::new()),
            received: Mutex::new(Vec::new()),
        }
    }
}

impl<Req: Clone, Resp: Clone> Scripted<Req, Resp> {
    fn answer_with(&self, answer: Result<Resp, Status>) {
        *self
            .answer
            .lock()
            .expect("no thread panicked holding the answer") = Some(answer);
    }

    fn cue(&self, cue: Cue) {
        self.cues
            .lock()
            .expect("no thread panicked holding the cues")
            .push_back(cue);
    }

    fn received(&self) -> Vec<Received<Req>> {
        self.received
            .lock()
            .expect("no thread panicked holding the requests")
            .clone()
    }

    async fn answer(&self, request: Request<Req>) -> Result<Response<Resp>, Status> {
        let (metadata, extensions, message) = request.into_parts();
        self.received
            .lock()
            .expect("no thread panicked holding the requests")
            .push(Received {
                metadata,
                message,
                received_at: Instant::now(),
            });
        let cue = self
            .cues
            .lock()
            .expect("no thread panicked holding the cues")
            .pop_front();
        match cue {
            Some(Cue::DropConnection) => {
                extensions
                    .get::<Cutter>()
                    .expect("every connection the service accepts can be cut")
                    .cut();
                // The server drops this call with its connection.
                std::future::pending::<()>().await;
            }
            Some(Cue::Delay(delay)) => tokio::time::sleep(delay).await,
            Some(Cue::Unavailable) => return Err(Status::unavailable("the test cued Unavailable")),
            None => {}
        }
        self.answer
            .lock()
            .expect("no thread panicked holding the answer")
            .clone()
            .unwrap_or_else(|| Err(Status::unimplemented("the test scripted no answer")))
            .map(Response::new)
    }
}

#[derive(Default)]
struct Script {
    create: Scripted<CreateRequest, CreateResponse>,
    show: Scripted<ShowRequest, ShowResponse>,
    list: Scripted<ListRequest, ListResponse>,
    inbox_list: Scripted<InboxListRequest, InboxListResponse>,
    inbox_mark: Scripted<InboxMarkRequest, InboxMarkResponse>,
}

#[tonic::async_trait]
impl Store for Script {
    async fn create(
        &self,
        request: Request<CreateRequest>,
    ) -> Result<Response<CreateResponse>, Status> {
        self.create.answer(request).await
    }

    async fn show(&self, request: Request<ShowRequest>) -> Result<Response<ShowResponse>, Status> {
        self.show.answer(request).await
    }

    async fn list(&self, request: Request<ListRequest>) -> Result<Response<ListResponse>, Status> {
        self.list.answer(request).await
    }

    async fn inbox_list(
        &self,
        request: Request<InboxListRequest>,
    ) -> Result<Response<InboxListResponse>, Status> {
        self.inbox_list.answer(request).await
    }

    async fn inbox_mark(
        &self,
        request: Request<InboxMarkRequest>,
    ) -> Result<Response<InboxMarkResponse>, Status> {
        self.inbox_mark.answer(request).await
    }
}

/// The running service. Dropping it stops the service and waits for its thread to end.
pub struct ScriptedService {
    address: String,
    script: Arc<Script>,
    stop: Option<oneshot::Sender<()>>,
    serving: Option<JoinHandle<()>>,
}

impl ScriptedService {
    /// Starts the service on its own thread. It accepts connections as soon as this returns,
    /// because the port is bound before the thread starts.
    pub fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port of 127.0.0.1 is free");
        listener
            .set_nonblocking(true)
            .expect("the listener can be made non-blocking");
        let address = format!(
            "http://{}",
            listener
                .local_addr()
                .expect("a bound listener has an address")
        );
        let script = Arc::new(Script::default());
        let served = Arc::clone(&script);
        let (stop, stopped) = oneshot::channel();
        let serving = std::thread::spawn(move || serve(listener, served, stopped));
        Self {
            address,
            script,
            stop: Some(stop),
            serving: Some(serving),
        }
    }

    /// The service's address, `http://127.0.0.1:<port>`.
    pub fn address(&self) -> &str {
        &self.address
    }

    /// Makes every Create answer with `answer` from now on.
    pub fn answer_create(&self, answer: Result<CreateResponse, Status>) {
        self.script.create.answer_with(answer);
    }

    /// Makes every Show answer with `answer` from now on.
    pub fn answer_show(&self, answer: Result<ShowResponse, Status>) {
        self.script.show.answer_with(answer);
    }

    /// Makes every List answer with `answer` from now on.
    pub fn answer_list(&self, answer: Result<ListResponse, Status>) {
        self.script.list.answer_with(answer);
    }

    /// Makes every InboxList answer with `answer` from now on.
    pub fn answer_inbox_list(&self, answer: Result<InboxListResponse, Status>) {
        self.script.inbox_list.answer_with(answer);
    }

    /// Makes every InboxMark answer with `answer` from now on.
    pub fn answer_inbox_mark(&self, answer: Result<InboxMarkResponse, Status>) {
        self.script.inbox_mark.answer_with(answer);
    }

    /// Makes the next Create, after those taking a cue given before this one, take `cue`.
    pub fn cue_create(&self, cue: Cue) {
        self.script.create.cue(cue);
    }

    /// Makes the next Show, after those taking a cue given before this one, take `cue`.
    pub fn cue_show(&self, cue: Cue) {
        self.script.show.cue(cue);
    }

    /// Each List request received so far, oldest first.
    pub fn lists_received(&self) -> Vec<Received<ListRequest>> {
        self.script.list.received()
    }

    /// Each InboxList request received so far, oldest first.
    pub fn inbox_lists_received(&self) -> Vec<Received<InboxListRequest>> {
        self.script.inbox_list.received()
    }

    /// Each InboxMark request received so far, oldest first.
    pub fn inbox_marks_received(&self) -> Vec<Received<InboxMarkRequest>> {
        self.script.inbox_mark.received()
    }

    /// Each Create request received so far, oldest first.
    pub fn creates_received(&self) -> Vec<Received<CreateRequest>> {
        self.script.create.received()
    }

    /// Each Show request received so far, oldest first.
    pub fn shows_received(&self) -> Vec<Received<ShowRequest>> {
        self.script.show.received()
    }
}

impl Drop for ScriptedService {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            // The serving thread may have ended already, dropping the receiver; then there is
            // nothing to stop.
            let _ = stop.send(());
        }
        if let Some(serving) = self.serving.take() {
            // The serving thread can panic only before it serves, building its runtime or
            // handing tokio the listener; the panic hook has printed that panic already, and
            // each call the test made was refused at the client. Panicking again from a drop
            // would abort a test that is already unwinding, so the join's error is dropped.
            let _ = serving.join();
        }
    }
}

fn serve(listener: TcpListener, script: Arc<Script>, stopped: oneshot::Receiver<()>) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a current-thread runtime builds");
    let listener = {
        let _inside = runtime.enter();
        tokio::net::TcpListener::from_std(listener).expect("the bound listener is handed to tokio")
    };
    let incoming =
        TcpListenerStream::new(listener).map(|accepted| accepted.and_then(Cuttable::new));
    runtime.spawn(Server::builder().serve_with_incoming(StoreServer::from_arc(script), incoming));
    // Stopping drops the runtime with the server and its connections still on it, rather than
    // shutting down gracefully: a graceful shutdown waits for each client to close its
    // connection, and a client still open when the service is dropped would never be answered.
    runtime.block_on(async {
        let _ = stopped.await;
    });
}
