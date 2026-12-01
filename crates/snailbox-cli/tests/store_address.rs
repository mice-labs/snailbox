//! A `SNAILBOX_STORE` value starting with `http://` or `https://` is refused with a message
//! saying a server address is not yet supported, and nothing is created in the working folder
//! for it. The refusal is tested through `list`, `show` and `create`, which open the Store the
//! same way; a value that merely contains such a prefix after a path, like `./https:/x`, is a
//! folder path and opens a Store there.

mod common;

use common::{bare_command, stderr, stdout, TempFolder};

fn refused_through(address: &str, args: &[&str]) -> String {
    let scratch = TempFolder::new("address-refused");
    let output = bare_command()
        .current_dir(scratch.path())
        .env("SNAILBOX_STORE", address)
        .args(args)
        .output()
        .expect("the snailbox binary runs");
    assert!(!output.status.success(), "{} succeeded", args.join(" "));
    assert!(output.stdout.is_empty(), "stdout was {}", stdout(&output));
    let created: Vec<_> = std::fs::read_dir(scratch.path())
        .expect("the scratch folder can be read")
        .collect();
    assert!(created.is_empty(), "the refusal created {created:?}");
    stderr(&output)
}

fn refused(address: &str) -> String {
    refused_through(address, &["list"])
}

#[test]
fn a_server_address_is_refused_through_every_command_that_opens_the_store() {
    let message = "snailbox: a server address is not yet supported: SNAILBOX_STORE is \
                   http://example.com; give a folder path\n";
    for args in [
        &["list"][..],
        &["show", "abc"],
        &["create", "--from", "alice", "--to", "bob", "--subject", "s"],
    ] {
        assert_eq!(
            refused_through("http://example.com", args),
            message,
            "{}",
            args.join(" ")
        );
    }
}
#[test]
fn an_http_address_is_refused_as_not_yet_supported() {
    assert_eq!(
        refused("http://example.com:50051"),
        "snailbox: a server address is not yet supported: SNAILBOX_STORE is \
         http://example.com:50051; give a folder path\n"
    );
}

#[test]
fn an_https_address_is_refused_as_not_yet_supported() {
    assert_eq!(
        refused("https://example.com"),
        "snailbox: a server address is not yet supported: SNAILBOX_STORE is \
         https://example.com; give a folder path\n"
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
