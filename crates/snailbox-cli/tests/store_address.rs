//! A `SNAILBOX_STORE` value starting with `http://` or `https://` is a server address, and the
//! command reaches the Store the server keeps there, printing what it prints against a folder.
//! The server is the scripted service, which answers with canned values over a real connection to
//! 127.0.0.1. A value that merely contains such a prefix after a path, like `./https:/x`, is a
//! folder path and opens a Store there. A `https://` address is taken as an address too and is
//! reached over TLS: the command's connection to it starts with a TLS handshake record, and it
//! creates no folder. A connection that fails, or an answer of `UNAVAILABLE`, is retried by the
//! CLI's RPC Store, and so is an attempt that gets no answer in time, until its default 30-second
//! retry limit, which the binary has no flag or variable to shorten, so no test here runs a command
//! to that limit. The `https://` address test kills the command once it has seen the handshake
//! start. Exit status 1 is pinned here for a Store location that cannot be made,
//! one of the failures `main` gives status 1 (`CliError::Failure`); the test for it fails at once.
//! No test here completes a TLS handshake, as that needs a server certificate the webpki roots
//! trust. The could-not-reach message is pinned in the snailbox-tonic retry tests, and the
//! outcome-unknown message and its `--key=<KEY>` rerun in the command-logic tests
//! on the fake Store. No CLI-level test sends a server's UNAVAILABLE answer: `tests/retry.rs` in
//! snailbox-tonic, against the same scripted service, covers a create and other calls answered
//! UNAVAILABLE being sent again, and failing as an unknown outcome or a Store that cannot be
//! reached at the retry limit, and the CLI adds no handling of its own for that answer. A
//! `create` against the scripted service answering an id that is no UUID pins the outcome-unknown
//! text, the decode cause and the rerun, and that the create is sent once. A `show` answered with
//! no message pins what a non-create command prints for an answer it cannot read, and that it is
//! sent once. A `show` answered with INTERNAL, a final status with no details, pins that the bare
//! gRPC status is printed after `snailbox: ` with no mention of the Store, and that it is sent
//! once. An `inbox archive` against the scripted service prints nothing and sends one InboxMark
//! carrying the receiver, the archived state and the id prefixes as given.

mod common;

use common::{bare_command, stderr, stdout, TempFolder};
use snailbox_proto::v1;
use snailbox_tonic_scripted::ScriptedService;
use tonic::Status;

const STORED_ID: &str = "0b6f4a52-3c1e-4d8a-9f7b-2e5c6d7a8b9c";

fn against_command(address: &str, scratch: &TempFolder, args: &[&str]) -> std::process::Command {
    let mut command = bare_command();
    command
        .current_dir(scratch.path())
        .env("SNAILBOX_STORE", address)
        .args(args)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    command
}

fn against(address: &str, scratch: &TempFolder, args: &[&str]) -> std::process::Output {
    against_command(address, scratch, args)
        .output()
        .expect("the snailbox binary runs")
}

#[test]
fn create_against_an_http_address_prints_the_id_the_server_answered() {
    let service = ScriptedService::start();
    service.answer_create(Ok(v1::CreateResponse {
        id: STORED_ID.to_owned(),
    }));
    let scratch = TempFolder::new("address-create");

    let output = against(
        service.address(),
        &scratch,
        &[
            "create",
            "--from",
            "alice",
            "--to",
            "bob",
            "--subject",
            "lunch",
            "--key",
            "k1",
        ],
    );

    assert!(
        output.status.success(),
        "create failed: {}",
        stderr(&output)
    );
    assert_eq!(stdout(&output), format!("{STORED_ID}\n"));
    let received = service.creates_received();
    assert_eq!(received.len(), 1, "creates received: {received:?}");
    assert_eq!(
        received[0].message.idempotency_key, "k1",
        "the create carried another key"
    );
    let created: Vec<_> = std::fs::read_dir(scratch.path())
        .expect("the scratch folder can be read")
        .collect();
    assert!(created.is_empty(), "created {created:?}");
}

#[test]
fn list_against_an_http_address_prints_what_it_prints_against_an_empty_folder() {
    let service = ScriptedService::start();
    service.answer_list(Ok(v1::ListResponse {
        messages: vec![],
        left_out: None,
    }));
    let scratch = TempFolder::new("address-list");
    let folder = TempFolder::new("address-list-folder");

    let over_rpc = against(service.address(), &scratch, &["list", "--json"]);
    let in_folder = against(
        folder.path().to_str().expect("the path is UTF-8"),
        &scratch,
        &["list", "--json"],
    );

    assert!(
        over_rpc.status.success(),
        "list failed: {}",
        stderr(&over_rpc)
    );
    assert_eq!(stdout(&over_rpc), stdout(&in_folder));
    assert_eq!(stderr(&over_rpc), "");
}

#[test]
fn list_against_an_http_address_prints_the_messages_the_server_answered() {
    let service = ScriptedService::start();
    service.answer_list(Ok(v1::ListResponse {
        messages: vec![v1::ListedMessage {
            id: STORED_ID.to_owned(),
            sender: "alice".to_owned(),
            receivers: vec!["bob".to_owned(), "carol".to_owned()],
            subject: "lunch".to_owned(),
            body: None,
            parent: None,
            created_at: Some(prost_types::Timestamp {
                seconds: 1_796_126_400,
                nanos: 0,
            }),
        }],
        left_out: None,
    }));
    let scratch = TempFolder::new("address-list-messages");

    let output = against(service.address(), &scratch, &["list", "--json"]);

    assert!(output.status.success(), "list failed: {}", stderr(&output));
    assert_eq!(
        stdout(&output),
        format!(
            "{{\"left_out\":0,\"messages\":[{{\"created_at\":\"2026-12-01T12:00:00Z\",\
             \"from\":\"alice\",\"id\":\"{STORED_ID}\",\"subject\":\"lunch\",\
             \"to\":[\"bob\",\"carol\"]}}],\"next\":null}}\n"
        )
    );
}

#[test]
fn list_against_an_http_address_prints_what_it_prints_against_a_folder_holding_the_message() {
    let folder = TempFolder::new("address-list-held-folder");
    let scratch = TempFolder::new("address-list-held-scratch");
    let held = against(
        folder.path().to_str().expect("the path is UTF-8"),
        &scratch,
        &[
            "create",
            "--from",
            "alice",
            "--to",
            "bob",
            "--to",
            "carol",
            "--subject",
            "lunch",
            "--key",
            "k1",
        ],
    );
    assert!(held.status.success(), "create failed: {}", stderr(&held));
    let id = stdout(&held).trim_end().to_owned();
    // The id and the time are the folder Store's own, so the service is scripted with that id,
    // and the creation time, which no run can repeat, is fixed on both sides before comparing.
    let service = ScriptedService::start();
    service.answer_list(Ok(v1::ListResponse {
        messages: vec![v1::ListedMessage {
            id,
            sender: "alice".to_owned(),
            receivers: vec!["bob".to_owned(), "carol".to_owned()],
            subject: "lunch".to_owned(),
            body: None,
            parent: None,
            created_at: Some(prost_types::Timestamp {
                seconds: 1_796_126_400,
                nanos: 0,
            }),
        }],
        left_out: None,
    }));

    let over_rpc = against(service.address(), &scratch, &["list", "--json"]);
    let in_folder = against(
        folder.path().to_str().expect("the path is UTF-8"),
        &scratch,
        &["list", "--json"],
    );

    assert!(
        over_rpc.status.success(),
        "list failed: {}",
        stderr(&over_rpc)
    );
    assert!(
        in_folder.status.success(),
        "list failed: {}",
        stderr(&in_folder)
    );
    let mut over_rpc: serde_json::Value =
        serde_json::from_str(&stdout(&over_rpc)).expect("list --json prints JSON");
    let mut in_folder: serde_json::Value =
        serde_json::from_str(&stdout(&in_folder)).expect("list --json prints JSON");
    for listing in [&mut over_rpc, &mut in_folder] {
        listing["messages"][0]["created_at"] = "2026-12-01T12:00:00Z".into();
    }
    assert_eq!(over_rpc, in_folder);
}

#[test]
fn show_against_an_http_address_prints_the_message_the_server_answered() {
    let service = ScriptedService::start();
    service.answer_show(Ok(v1::ShowResponse {
        message: Some(v1::ShownMessage {
            id: STORED_ID.to_owned(),
            sender: "alice".to_owned(),
            deliveries: vec![v1::Delivery {
                receiver: "bob".to_owned(),
                state: v1::DeliveryState::Read.into(),
                state_changed_at: Some(prost_types::Timestamp {
                    seconds: 1_796_130_000,
                    nanos: 0,
                }),
            }],
            subject: "lunch".to_owned(),
            body: Some("at noon".to_owned()),
            parent: None,
            created_at: Some(prost_types::Timestamp {
                seconds: 1_796_126_400,
                nanos: 0,
            }),
        }),
    }));
    let scratch = TempFolder::new("address-show");

    let output = against(service.address(), &scratch, &["show", "0b6f", "--json"]);

    assert!(output.status.success(), "show failed: {}", stderr(&output));
    let shown: serde_json::Value =
        serde_json::from_str(&stdout(&output)).expect("show --json prints JSON");
    assert_eq!(shown["id"], STORED_ID);
    assert_eq!(shown["from"], "alice");
    assert_eq!(shown["to"], serde_json::json!(["bob"]));
    assert_eq!(shown["subject"], "lunch");
    assert_eq!(shown["body"], "at noon");
    assert_eq!(shown["created_at"], "2026-12-01T12:00:00Z");
    let received = service.shows_received();
    assert_eq!(received.len(), 1, "shows received: {received:?}");
    assert_eq!(received[0].message.prefix, "0b6f");
}

#[test]
fn inbox_list_against_an_http_address_prints_the_entries_the_server_answered() {
    let service = ScriptedService::start();
    service.answer_inbox_list(Ok(v1::InboxListResponse {
        entries: vec![v1::InboxEntry {
            message: Some(v1::ListedMessage {
                id: STORED_ID.to_owned(),
                sender: "alice".to_owned(),
                receivers: vec!["bob".to_owned()],
                subject: "lunch".to_owned(),
                body: None,
                parent: None,
                created_at: Some(prost_types::Timestamp {
                    seconds: 1_796_126_400,
                    nanos: 0,
                }),
            }),
            delivery: Some(v1::Delivery {
                receiver: "bob".to_owned(),
                state: v1::DeliveryState::Read.into(),
                state_changed_at: Some(prost_types::Timestamp {
                    seconds: 1_796_130_000,
                    nanos: 0,
                }),
            }),
        }],
        left_out: None,
    }));
    let scratch = TempFolder::new("address-inbox");

    let output = against(
        service.address(),
        &scratch,
        &["inbox", "list", "--as", "bob", "--json"],
    );

    assert!(
        output.status.success(),
        "inbox list failed: {}",
        stderr(&output)
    );
    let listing: serde_json::Value =
        serde_json::from_str(&stdout(&output)).expect("inbox list --json prints JSON");
    assert_eq!(listing["messages"][0]["id"], STORED_ID);
    assert_eq!(listing["messages"][0]["state"], "read");
    assert_eq!(
        listing["messages"][0]["state_changed_at"],
        "2026-12-01T13:00:00Z"
    );
    let received = service.inbox_lists_received();
    assert_eq!(received.len(), 1, "inbox lists received: {received:?}");
}

#[test]
fn inbox_archive_against_an_http_address_sends_one_mark_and_prints_nothing() {
    let service = ScriptedService::start();
    service.answer_inbox_mark(Ok(v1::InboxMarkResponse {}));
    let scratch = TempFolder::new("address-inbox-mark");

    let output = against(
        service.address(),
        &scratch,
        &["inbox", "archive", "--as", "bob", "0b6f", "7c2d"],
    );

    assert!(
        output.status.success(),
        "inbox archive failed: {}",
        stderr(&output)
    );
    assert_eq!(stdout(&output), "");
    assert_eq!(stderr(&output), "");
    let received = service.inbox_marks_received();
    assert_eq!(received.len(), 1, "inbox marks received: {received:?}");
    assert_eq!(received[0].message.receiver, "bob");
    assert_eq!(
        received[0].message.state,
        i32::from(v1::DeliveryState::Archived)
    );
    assert_eq!(received[0].message.prefixes, vec!["0b6f", "7c2d"]);
}

#[test]
fn a_create_answered_with_an_unreadable_id_says_its_outcome_is_unknown_and_shows_the_key_rerun() {
    let service = ScriptedService::start();
    service.answer_create(Ok(v1::CreateResponse {
        id: "not a uuid".to_owned(),
    }));
    let scratch = TempFolder::new("address-unreadable-create");

    let output = against(
        service.address(),
        &scratch,
        &[
            "create",
            "--from",
            "alice",
            "--to",
            "bob",
            "--subject",
            "lunch",
            "--key",
            "deploy-2",
        ],
    );

    assert_eq!(
        output.status.code(),
        Some(1),
        "stderr was {}",
        stderr(&output)
    );
    assert!(output.stdout.is_empty(), "stdout was {}", stdout(&output));
    let error = stderr(&output);
    assert!(
        error.contains("whether the Message was stored is unknown"),
        "stderr was {error}"
    );
    assert!(
        error.contains("the id field holds no valid value"),
        "the decode cause is missing, stderr was {error}"
    );
    assert!(
        error.contains("run the same command again with --key=deploy-2 to store it at most once"),
        "stderr was {error}"
    );
    assert_eq!(
        service.creates_received().len(),
        1,
        "the create was sent again"
    );
}

#[test]
fn a_show_answered_with_an_unreadable_value_prints_the_decode_error_alone_and_is_not_sent_again() {
    let service = ScriptedService::start();
    service.answer_show(Ok(v1::ShowResponse { message: None }));
    let scratch = TempFolder::new("address-unreadable-show");

    let output = against(service.address(), &scratch, &["show", "0b6f"]);

    assert_eq!(
        output.status.code(),
        Some(1),
        "stderr was {}",
        stderr(&output)
    );
    assert!(output.stdout.is_empty(), "stdout was {}", stdout(&output));
    assert_eq!(stderr(&output), "snailbox: the message field is missing\n");
    assert_eq!(service.shows_received().len(), 1, "the show was sent again");
}

#[test]
fn a_show_answered_with_internal_prints_the_bare_status_and_is_not_sent_again() {
    let service = ScriptedService::start();
    service.answer_show(Err(Status::internal("the test cued Internal")));
    let scratch = TempFolder::new("address-internal-show");

    let output = against(service.address(), &scratch, &["show", "0b6f"]);

    assert_eq!(
        output.status.code(),
        Some(1),
        "stderr was {}",
        stderr(&output)
    );
    assert!(output.stdout.is_empty(), "stdout was {}", stdout(&output));
    assert_eq!(
        stderr(&output),
        "snailbox: code: 'Internal error', message: \"the test cued Internal\"\n"
    );
    assert_eq!(service.shows_received().len(), 1, "the show was sent again");
}

/// Kills and reaps the command on every path out of a test, a panic included.
struct KillOnDrop(Option<std::process::Child>);

impl KillOnDrop {
    fn child(&mut self) -> &mut std::process::Child {
        self.0.as_mut().expect("the command is not yet collected")
    }

    fn stop_and_collect(mut self) -> std::process::Output {
        let mut child = self.0.take().expect("the command is not yet collected");
        child.kill().expect("the command can be stopped");
        child.wait_with_output().expect("the command ends")
    }
}

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// The first byte the command sends to `listener`, or why none arrived: the command ended, 20
/// seconds passed without a connection, or the connection sent nothing for 10 seconds.
fn first_byte_sent_to(
    listener: &std::net::TcpListener,
    command: &mut std::process::Child,
) -> Result<u8, String> {
    use std::io::Read;

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
    let mut connection = loop {
        match listener.accept() {
            Ok((connection, _)) => break connection,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                if std::time::Instant::now() >= deadline {
                    return Err("no connection within 20 seconds".to_owned());
                }
                if let Some(status) = command.try_wait().map_err(|error| error.to_string())? {
                    return Err(format!("the command ended with {status} before connecting"));
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(error) => return Err(format!("accept failed: {error}")),
        }
    };
    connection
        .set_nonblocking(false)
        .and_then(|()| connection.set_read_timeout(Some(std::time::Duration::from_secs(10))))
        .map_err(|error| format!("the connection could not be set up: {error}"))?;
    let mut byte = [0_u8; 1];
    connection
        .read_exact(&mut byte)
        .map_err(|error| format!("the command sent no byte: {error}"))?;
    Ok(byte[0])
}

#[test]
fn an_https_address_is_an_address_not_a_folder_and_starts_a_tls_handshake_with_the_server() {
    // A listener that never answers stands in for the server. The command's first bytes to it
    // are a TLS record: a ClientHello starts with the handshake record type 0x16, which a
    // plaintext HTTP/2 connection never sends first. The command is killed once it has been
    // seen to start the handshake, so the test does not wait out the RPC Store's retry limit.
    const TLS_HANDSHAKE_RECORD: u8 = 0x16;
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("a port can be bound");
    listener
        .set_nonblocking(true)
        .expect("the listener can be made non-blocking");
    let address = format!(
        "https://{}",
        listener.local_addr().expect("a bound address")
    );
    let scratch = TempFolder::new("address-https-handshake");
    let mut command = KillOnDrop(Some(
        against_command(&address, &scratch, &["list"])
            .spawn()
            .expect("the snailbox binary runs"),
    ));

    let first_byte = first_byte_sent_to(&listener, command.child());

    let output = command.stop_and_collect();
    assert_eq!(
        first_byte,
        Ok(TLS_HANDSHAKE_RECORD),
        "stderr was {}",
        stderr(&output)
    );
    let created: Vec<_> = std::fs::read_dir(scratch.path())
        .expect("the scratch folder can be read")
        .collect();
    assert!(created.is_empty(), "created {created:?}");
}

#[test]
fn a_store_location_that_cannot_be_made_fails_with_exit_status_1() {
    let scratch = TempFolder::new("address-location-blocked");
    let blocker = scratch.path().join("blocker");
    std::fs::write(&blocker, "").expect("the blocker file can be written");
    let store = blocker.join("store");

    let output = against(
        store.to_str().expect("the path is UTF-8"),
        &scratch,
        &["list"],
    );

    assert_eq!(
        output.status.code(),
        Some(1),
        "stderr was {}",
        stderr(&output)
    );
}

#[test]
fn a_relative_path_that_looks_like_an_address_is_a_folder() {
    let scratch = TempFolder::new("address-folder");
    let mut command = bare_command();
    command
        .current_dir(scratch.path())
        .env("SNAILBOX_STORE", "./https:/store");

    let output = command
        .arg("list")
        .output()
        .expect("the snailbox binary runs");

    assert!(output.status.success(), "list failed: {}", stderr(&output));
    assert!(scratch.path().join("https:/store").is_dir());
}

#[cfg(unix)]
#[test]
fn a_value_that_is_not_utf8_is_a_folder_even_when_it_starts_like_an_address() {
    use std::os::unix::ffi::OsStrExt;

    let scratch = TempFolder::new("address-non-utf8");
    let value = std::ffi::OsStr::from_bytes(b"https://caf\xe9");

    let output = bare_command()
        .current_dir(scratch.path())
        .env("SNAILBOX_STORE", value)
        .arg("list")
        .output()
        .expect("the snailbox binary runs");

    // The file system decides whether it takes a name that is not UTF-8: macOS refuses one, so
    // the command fails creating the folder; other Unix systems take it (tested on Linux), so
    // the folder is made. On both, the value is a folder path: a server was never called.
    if cfg!(target_os = "macos") {
        assert!(!output.status.success(), "list succeeded");
        assert!(
            stderr(&output).contains("cannot create"),
            "stderr was {}",
            stderr(&output)
        );
    } else {
        assert!(output.status.success(), "list failed: {}", stderr(&output));
        assert!(
            scratch.path().join(value).is_dir(),
            "no folder named {value:?}"
        );
    }
}
