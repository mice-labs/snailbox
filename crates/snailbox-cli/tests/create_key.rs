//! `create --key` takes an Idempotency key: run again with the same key and content it prints
//! the stored Message's id and stores nothing more; with other content it is refused with exit
//! status 1 and stores nothing; a blank key is refused as an argument mistake; and the key
//! appears in no output of `show`, `list` or `inbox list`, text or JSON. Each test runs the built
//! binary against its own temporary `SNAILBOX_STORE`.

mod common;

use common::{create, failed, listed_ids, snailbox, stderr, stdout, TempFolder};

const KEY: &str = "retry-key-7f3a";

const LUNCH: [&str; 10] = [
    "--from",
    "alice",
    "--to",
    "bob",
    "--subject",
    "lunch?",
    "--body",
    "noon?",
    "--key",
    KEY,
];

#[test]
fn create_with_the_same_key_and_content_prints_the_same_id_and_stores_one_message() {
    let home = TempFolder::new("key-repeat");

    let first = create(home.path(), &LUNCH);
    let again = create(home.path(), &LUNCH);

    assert_eq!(again, first);
    assert_eq!(listed_ids(&home, &[]), [first]);
}

#[test]
fn create_with_a_key_used_for_other_content_is_refused_and_stores_nothing() {
    let home = TempFolder::new("key-other-content");
    let first = create(home.path(), &LUNCH);
    let mut other = LUNCH;
    other[5] = "dinner?";

    let output = snailbox(home.path(), &[&["create"], &other[..]].concat());

    assert_eq!(
        output.status.code(),
        Some(1),
        "stderr was {}",
        stderr(&output)
    );
    assert!(output.stdout.is_empty(), "stdout was {}", stdout(&output));
    assert_eq!(
        stderr(&output),
        format!(
            "snailbox: the Idempotency key {KEY} was already used to create a different \
             Message; give a new key, or none\n"
        )
    );
    assert_eq!(listed_ids(&home, &[]), [first]);
}

#[test]
fn create_refuses_a_blank_key_and_stores_nothing() {
    let home = TempFolder::new("key-blank");
    let mut blank = LUNCH;
    blank[9] = " ";

    let error = common::refused_arguments(&home, &[&["create"], &blank[..]].concat());

    assert!(
        error.contains("the Idempotency key is blank; give a key or leave --key out"),
        "stderr was {error}"
    );
    assert_eq!(listed_ids(&home, &[]), Vec::<String>::new());
}

#[test]
fn the_key_appears_in_no_output_of_show_list_or_inbox_list() {
    let home = TempFolder::new("key-hidden");
    let id = create(home.path(), &LUNCH);
    let reads: [&[&str]; 6] = [
        &["show", &id],
        &["show", &id, "--json"],
        &["list"],
        &["list", "--json"],
        &["inbox", "list", "--as", "bob"],
        &["inbox", "list", "--as", "bob", "--json"],
    ];

    for args in reads {
        let output = snailbox(home.path(), args);

        assert!(
            output.status.success(),
            "{args:?} failed: {}",
            stderr(&output)
        );
        assert!(
            stdout(&output).contains(&id[..8]),
            "{args:?} did not print the Message: {}",
            stdout(&output)
        );
        assert!(
            !stdout(&output).contains(KEY),
            "{args:?} printed the key: {}",
            stdout(&output)
        );
    }
    assert!(failed(&home, &["show", KEY]).contains("no Message has an id starting with"));
}
