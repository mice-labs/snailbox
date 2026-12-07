//! `create --key` takes an Idempotency key: run again with the same key and content it prints
//! the stored Message's id and stores nothing more; with other content it is refused with exit
//! status 1 and stores nothing; a blank key is refused as an argument mistake; and the key
//! appears in no output of `show`, `list` or `inbox list`, text or JSON, nor does the content
//! fingerprint the Store keeps to decide a repeat, which the tests search for as the word and
//! as the SHA-256 digest of the content, in hex (either letter case) and in base64. Each test
//! runs the built binary against its own temporary `SNAILBOX_STORE`.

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

/// The standard output of each read of the Message `id`, `show`, `list` and `inbox list`, in
/// text and in JSON, failing the test unless each succeeds and prints the Message.
fn every_read_of(home: &TempFolder, id: &str) -> Vec<(String, String)> {
    let reads: [&[&str]; 6] = [
        &["show", id],
        &["show", id, "--json"],
        &["list"],
        &["list", "--json"],
        &["inbox", "list", "--as", "bob"],
        &["inbox", "list", "--as", "bob", "--json"],
    ];
    reads
        .iter()
        .map(|args| {
            let output = snailbox(home.path(), args);
            assert!(
                output.status.success(),
                "{args:?} failed: {}",
                stderr(&output)
            );
            let printed = stdout(&output);
            assert!(
                printed.contains(&id[..8]),
                "{args:?} did not print the Message: {printed}"
            );
            (format!("{args:?}"), printed)
        })
        .collect()
}

#[test]
fn the_key_appears_in_no_output_of_show_list_or_inbox_list() {
    let home = TempFolder::new("key-hidden");
    let id = create(home.path(), &LUNCH);

    for (read, printed) in every_read_of(&home, &id) {
        assert!(!printed.contains(KEY), "{read} printed the key: {printed}");
    }
    assert!(failed(&home, &["show", KEY]).contains("no Message has an id starting with"));
}

/// The Store's fingerprint of `LUNCH`'s content: the SHA-256 of
/// `["alice",["bob"],"lunch?","noon?",null]`, as `shasum -a 256` prints it. The `snailbox-sqlite`
/// test `the_fingerprint_of_the_command_line_key_tests_content_is_pinned` fails when the Store's
/// fingerprint of this content changes, and these two constants change with it.
const LUNCH_FINGERPRINT_HEX: &str =
    "06ca9cedb06944d65c48d0ec89aa6eafa0ca936eb1e48876d798bafcac99cc48";

/// The same digest in standard base64.
const LUNCH_FINGERPRINT_BASE64: &str = "Bsqc7bBpRNZcSNDsiapur6DKk26x5Ih215i6/KyZzEg=";

#[test]
fn the_content_fingerprint_appears_in_no_output_of_show_list_or_inbox_list() {
    let home = TempFolder::new("fingerprint-hidden");
    let id = create(home.path(), &LUNCH);

    for (read, printed) in every_read_of(&home, &id) {
        assert!(
            !printed.to_lowercase().contains("fingerprint"),
            "{read} printed the word fingerprint: {printed}"
        );
        for spelling in [
            LUNCH_FINGERPRINT_HEX.to_owned(),
            LUNCH_FINGERPRINT_HEX.to_uppercase(),
            LUNCH_FINGERPRINT_BASE64.to_owned(),
        ] {
            assert!(
                !printed.contains(&spelling),
                "{read} printed the fingerprint {spelling}: {printed}"
            );
        }
    }
}
