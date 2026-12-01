//! A `SNAILBOX_STORE` value starting with `http://` or `https://` is refused, whichever command
//! reads it, with a message saying a server address is not yet supported, and nothing is created
//! for it; a value that merely contains such a prefix after a path, like `./https:/x`, is a
//! folder path and opens a Store there.

mod common;

use common::{bare_command, stderr, stdout, TempFolder};

fn refused(address: &str) -> String {
    let output = bare_command()
        .env("SNAILBOX_STORE", address)
        .arg("list")
        .output()
        .expect("the snailbox binary runs");
    assert!(!output.status.success(), "list succeeded");
    assert!(output.stdout.is_empty(), "stdout was {}", stdout(&output));
    stderr(&output)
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
