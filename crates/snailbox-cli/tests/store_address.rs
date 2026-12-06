//! A `SNAILBOX_STORE` value starting with `http://` or `https://` is a server address, and the
//! command reaches the Store the server keeps there, printing what it prints against a folder.
//! The server is the scripted service, which answers with canned values over a real connection to
//! 127.0.0.1. A value that merely contains such a prefix after a path, like `./https:/x`, is a
//! folder path and opens a Store there. A `https://` address is taken as an address too and is
//! reached over TLS: against a port nothing listens on the command fails with the refused
//! connection and creates no folder, and against the scripted service, which speaks plaintext,
//! the TLS handshake starts and fails with rustls's InvalidContentType. Neither failure is
//! immediate: the CLI's RPC Store retries each for its default 30-second retry limit before the
//! command fails, so those two tests take about 30 seconds each. No test here completes a TLS
//! handshake, as that needs a server certificate the webpki roots trust. The refused `https://`
//! `list` also pins the could-not-reach message, and a `create` against a refused `http://` port
//! pins the outcome-unknown message and its `--key=<KEY>` rerun, so that test waits 30 seconds too.
//! A `create` against the scripted service answering an id that is no UUID pins the
//! outcome-unknown text, the decode cause and the rerun, and that the create is sent once. A
//! `show` answered with no message pins what a non-create command prints for an answer it cannot
//! read, and that it is sent once. An `inbox archive` against the scripted service prints nothing
//! and sends one InboxMark carrying the receiver, the archived state and the id prefixes as given.

mod common;

use common::{bare_command, stderr, stdout, TempFolder};
use snailbox_proto::v1;
use snailbox_tonic_scripted::ScriptedService;

const STORED_ID: &str = "0b6f4a52-3c1e-4d8a-9f7b-2e5c6d7a8b9c";

fn against(address: &str, scratch: &TempFolder, args: &[&str]) -> std::process::Output {
    bare_command()
        .current_dir(scratch.path())
        .env("SNAILBOX_STORE", address)
        .args(args)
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
fn an_https_address_is_an_address_not_a_folder() {
    let scratch = TempFolder::new("address-https");

    // Port 1 on 127.0.0.1 is closed on the machines this suite runs on (a listener there would
    // need root to start), so the connection is refused.
    let output = against("https://127.0.0.1:1", &scratch, &["list"]);

    assert!(!output.status.success(), "list succeeded");
    assert!(output.stdout.is_empty(), "stdout was {}", stdout(&output));
    assert!(
        stderr(&output).contains("Connection refused"),
        "stderr was {}",
        stderr(&output)
    );
    assert!(
        stderr(&output).contains("could not reach the Store"),
        "stderr was {}",
        stderr(&output)
    );
    let created: Vec<_> = std::fs::read_dir(scratch.path())
        .expect("the scratch folder can be read")
        .collect();
    assert!(created.is_empty(), "created {created:?}");
}

#[test]
fn a_create_that_gets_no_answer_says_its_outcome_is_unknown_and_shows_the_key_rerun() {
    let scratch = TempFolder::new("address-unknown-outcome");

    // Port 1 on 127.0.0.1 refuses connections (see the https test above), so every attempt gets
    // no answer until the 30-second retry limit.
    let output = against(
        "http://127.0.0.1:1",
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
            "deploy-1",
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
        error.contains("run the same command again with --key=deploy-1 to store it at most once"),
        "stderr was {error}"
    );
    assert_eq!(error.matches("deploy-1").count(), 1, "stderr was {error}");
    assert!(
        error.contains("Connection refused"),
        "the transport cause is missing, stderr was {error}"
    );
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
fn an_https_address_starts_a_tls_handshake_with_the_server() {
    // The scripted service speaks plaintext, so the handshake with it fails; the failure is the
    // handshake's own: rustls (the TLS library the tonic client is built with) reports the
    // plaintext reply as InvalidContentType, which a build without a TLS feature never reaches.
    let service = ScriptedService::start();
    let scratch = TempFolder::new("address-https-handshake");
    let https_address = service.address().replacen("http://", "https://", 1);

    let output = against(&https_address, &scratch, &["list"]);

    assert!(!output.status.success(), "list succeeded");
    assert!(output.stdout.is_empty(), "stdout was {}", stdout(&output));
    assert!(
        stderr(&output).contains("InvalidContentType"),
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
