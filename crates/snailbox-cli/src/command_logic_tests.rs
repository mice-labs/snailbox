// These tests pin what the command logic decides on top of a Store: the hint a no-Message
// failure gets for each argument that names a Message, and which failures are usage errors (exit
// status 2) and which are printed after `snailbox: ` (exit status 1). The usage error here, a
// repeated `--to`, comes from `validate` alone; the printed failures, a missing Message and an
// unreachable Store, come from `execute`. They run `validate`, then `execute` on a hand-written
// fake Store, so they open no SQLite database; what a real Store returns is the Store behaviour
// tests' concern, and that `run` opens no Store for a usage error is pinned in
// tests/store_folder.rs.

use clap::Parser;

use super::*;
use crate::fake_store::FakeStore;

fn parse(args: &[&str]) -> Command {
    Cli::try_parse_from(std::iter::once("snailbox").chain(args.iter().copied()))
        .expect("the arguments parse")
        .command
}

fn run_on(mut store: FakeStore, args: &[&str]) -> Result<(), CliError> {
    execute(validate(parse(args))?, &mut store)
}

fn failure_text(result: Result<(), CliError>) -> String {
    match result {
        Err(CliError::Failure(error)) => format!("{error:#}"),
        Err(CliError::Usage(error)) => panic!("a usage error, not a failure: {error}"),
        Ok(()) => panic!("the command succeeded"),
    }
}

#[test]
fn each_argument_that_names_a_message_says_where_a_message_id_is_taken() {
    let cases: [(&[&str], &str); 11] = [
        (&["show", "z"], "show's ID argument"),
        (&["list", "--after", "z"], "--after"),
        (&["list", "--before", "z"], "--before"),
        (&["list", "--upthread", "z"], "--upthread"),
        (&["list", "--downthread", "z"], "--downthread"),
        (&["list", "--thread", "z"], "--thread"),
        (
            &["inbox", "read", "--as", "bob", "z"],
            "an ID argument of inbox read, archive and unread",
        ),
        (
            &["inbox", "archive", "--as", "bob", "z"],
            "an ID argument of inbox read, archive and unread",
        ),
        (
            &["inbox", "unread", "--as", "bob", "z"],
            "an ID argument of inbox read, archive and unread",
        ),
        (
            &["inbox", "list", "--as", "bob", "--thread", "z"],
            "--thread",
        ),
        (
            &[
                "create",
                "--from",
                "alice",
                "--to",
                "bob",
                "--subject",
                "hi",
                "--reply-to",
                "z",
            ],
            "--reply-to",
        ),
    ];

    for (args, named) in cases {
        let text = failure_text(run_on(FakeStore::empty(), args));

        assert_eq!(
            text,
            format!(
                "no Message has an id starting with z; {named} takes a Message id (or a unique \
                 prefix of one), not a date or time; run `snailbox list` to find one"
            ),
            "{args:?}"
        );
    }
}

#[test]
fn create_list_and_inbox_list_on_an_empty_store_succeed() {
    let created = run_on(
        FakeStore::empty(),
        &[
            "create",
            "--from",
            "alice",
            "--to",
            "bob",
            "--subject",
            "hi",
        ],
    );
    let listed = run_on(FakeStore::empty(), &["list"]);
    let inbox = run_on(FakeStore::empty(), &["inbox", "list", "--as", "bob"]);

    assert!(created.is_ok(), "create failed");
    assert!(listed.is_ok(), "list failed");
    assert!(inbox.is_ok(), "inbox list failed");
}

#[test]
fn a_store_that_cannot_be_reached_is_printed_as_its_cause_alone() {
    let text = failure_text(run_on(FakeStore::unreachable(), &["list"]));

    assert_eq!(text, "the fake Store is unreachable");
}

#[test]
fn validate_refuses_a_repeated_receiver_as_a_usage_error_with_exit_status_2() {
    let result = validate(parse(&[
        "create",
        "--from",
        "alice",
        "--to",
        "bob",
        "--to",
        "bob",
        "--subject",
        "hi",
    ]));

    let Err(CliError::Usage(error)) = result else {
        panic!("a repeated Receiver is a usage error");
    };
    assert_eq!(error.exit_code(), 2);
}
