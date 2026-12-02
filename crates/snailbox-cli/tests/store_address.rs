//! A `SNAILBOX_STORE` value starting with `http://` or `https://` is a server address, and the
//! command reaches the Store the server keeps there, printing what it prints against a folder.
//! The server is the scripted service, which answers with canned values over a real connection to
//! 127.0.0.1. A value that merely contains such a prefix after a path, like `./https:/x`, is a
//! folder path and opens a Store there. A `https://` address is taken as an address too and is
//! reached over TLS: against a port nothing listens on the command fails with the refused
//! connection and creates no folder, and against the scripted service, which speaks plaintext,
//! the TLS handshake starts and fails. No test here completes a TLS handshake, as that needs a
//! server certificate the webpki roots trust.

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
    assert_eq!(received.len(), 1);
    assert_eq!(received[0].message.idempotency_key, "k1");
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
fn an_https_address_is_an_address_not_a_folder() {
    let scratch = TempFolder::new("address-https");

    // Port 1 on 127.0.0.1 is closed on the machines this suite runs on (a listener there would
    // need root to start), so the connection is refused.
    let output = against("https://127.0.0.1:1", &scratch, &["list"]);

    assert!(!output.status.success());
    assert!(output.stdout.is_empty(), "stdout was {}", stdout(&output));
    assert!(
        stderr(&output).contains("Connection refused"),
        "stderr was {}",
        stderr(&output)
    );
    let created: Vec<_> = std::fs::read_dir(scratch.path())
        .expect("the scratch folder can be read")
        .collect();
    assert!(created.is_empty(), "created {created:?}");
}

#[test]
fn an_https_address_starts_a_tls_handshake_with_the_server() {
    // The scripted service speaks plaintext, so the handshake with it fails; the failure is the
    // handshake's own, which a build without a TLS feature never reaches.
    let service = ScriptedService::start();
    let scratch = TempFolder::new("address-https-handshake");
    let https_address = service.address().replacen("http://", "https://", 1);

    let output = against(&https_address, &scratch, &["list"]);

    assert!(!output.status.success());
    assert!(output.stdout.is_empty(), "stdout was {}", stdout(&output));
    assert!(
        !stderr(&output).contains("without TLS enabled"),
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

    // Where the file system takes a name that is not UTF-8 (Linux), the folder is made and the
    // command succeeds; where it refuses one (macOS), the command fails creating the folder. On
    // both, the value is a folder path: a server was never called.
    let stderr = stderr(&output);
    if output.status.success() {
        assert!(scratch.path().join(value).is_dir());
    } else {
        assert!(stderr.contains("cannot create"), "stderr was {stderr}");
    }
}
