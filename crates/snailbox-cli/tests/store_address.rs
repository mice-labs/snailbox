//! A `SNAILBOX_STORE` value starting with `http://` or `https://` is a server address, and the
//! command reaches the Store the server keeps there, printing what it prints against a folder.
//! The server is the scripted service, which answers with canned values over a real connection to
//! 127.0.0.1. A value that merely contains such a prefix after a path, like `./https:/x`, is a
//! folder path and opens a Store there. A `https://` address is taken as an address too, which
//! the unreachable port it names shows: the command fails as it cannot reach it and creates no
//! folder.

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
    assert!(std::fs::read_dir(scratch.path())
        .expect("the scratch folder can be read")
        .next()
        .is_none());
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
fn an_https_address_is_an_address_not_a_folder() {
    let scratch = TempFolder::new("address-https");

    // Nothing listens on port 1, so the command fails reaching the server.
    let output = against("https://127.0.0.1:1", &scratch, &["list"]);

    assert!(!output.status.success());
    assert!(output.stdout.is_empty(), "stdout was {}", stdout(&output));
    assert!(
        !stderr(&output).contains("not yet supported"),
        "stderr was {}",
        stderr(&output)
    );
    let created: Vec<_> = std::fs::read_dir(scratch.path())
        .expect("the scratch folder can be read")
        .collect();
    assert!(created.is_empty(), "created {created:?}");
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
