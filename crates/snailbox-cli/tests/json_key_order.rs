//! The order of the keys in the raw standard output of `show --json`, `list --json` and
//! `inbox list --json`: each prints its keys in alphabetical order, with a nested object's keys
//! following its parent's key. Each test runs the built binary against a temporary
//! `SNAILBOX_STORE`.

mod common;

use common::{create, mark, snailbox, stdout, store_message, TempFolder};

/// Fails the test unless each of `keys` occurs as a JSON key in `raw`, each after the one
/// before it.
fn assert_keys_in_order(raw: &str, keys: &[&str]) {
    let mut from = 0;
    for key in keys {
        let quoted = format!("\"{key}\":");
        let at = raw[from..]
            .find(&quoted)
            .unwrap_or_else(|| panic!("{quoted} is not found after byte {from} of {raw}"));
        from += at + quoted.len();
    }
}

fn home_with_a_reply() -> (TempFolder, String) {
    let home = TempFolder::new("json-key-order");
    let parent = store_message(&home, "alice", &["bob"], "first");
    let reply = create(
        home.path(),
        &[
            "--from",
            "bob",
            "--to",
            "alice",
            "--subject",
            "second",
            "--body",
            "hello",
            "--reply-to",
            &parent,
        ],
    );
    mark(&home, "read", "bob", &[&parent]);
    (home, reply)
}

#[test]
fn show_json_prints_its_keys_in_alphabetical_order() {
    let (home, id) = home_with_a_reply();

    let output = snailbox(home.path(), &["show", &id, "--json"]);

    assert!(output.status.success());
    assert_keys_in_order(
        &stdout(&output),
        &[
            "body",
            "created_at",
            "deliveries",
            "state",
            "state_changed_at",
            "to",
            "from",
            "id",
            "parent",
            "subject",
            "to",
        ],
    );
}

#[test]
fn list_json_prints_its_keys_in_alphabetical_order() {
    let (home, _) = home_with_a_reply();

    let output = snailbox(home.path(), &["list", "--json"]);

    assert!(output.status.success());
    assert_keys_in_order(
        &stdout(&output),
        &[
            "left_out",
            "messages",
            "created_at",
            "from",
            "id",
            "subject",
            "to",
            "next",
        ],
    );
}

#[test]
fn inbox_list_json_prints_its_keys_in_alphabetical_order() {
    let (home, _) = home_with_a_reply();

    let output = snailbox(home.path(), &["inbox", "list", "--as", "bob", "--json"]);

    assert!(output.status.success());
    assert_keys_in_order(
        &stdout(&output),
        &[
            "left_out",
            "messages",
            "created_at",
            "from",
            "id",
            "state",
            "state_changed_at",
            "subject",
            "to",
            "next",
        ],
    );
}
