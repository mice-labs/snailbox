// These tests pin what the command logic decides on top of a Store: the hint a no-Message
// failure gets for each argument that names a Message, and which failures are usage errors (exit
// status 2) and which are printed after `snailbox: ` (exit status 1). The usage error here, a
// repeated `--to`, comes from `prepare` alone; the printed failures, a missing Message, an
// unreachable Store and a create whose outcome is unknown, come from `execute`. The unknown
// outcome's hint is pinned to show, as `--key=<KEY>` (shell-quoted when it needs quotes), the
// key the Store received, given or random, once. They run `prepare`, then `execute` on a
// hand-written fake Store, so they open no SQLite database; what a real Store returns is the
// Store behaviour tests' concern, and that `run` opens no Store for a usage error is pinned in
// tests/store_folder.rs.

use clap::Parser;

use super::*;
use crate::fake_store::FakeStore;

fn parse(args: &[&str]) -> Command {
    Cli::try_parse_from(std::iter::once("snailbox").chain(args.iter().copied()))
        .expect("the arguments parse")
        .command
}

fn run_on_borrowed_store(store: &mut FakeStore, args: &[&str]) -> Result<(), CliError> {
    execute(prepare(parse(args))?, store)
}

fn run_on(mut store: FakeStore, args: &[&str]) -> Result<(), CliError> {
    run_on_borrowed_store(&mut store, args)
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
fn every_command_but_create_prints_the_cause_when_the_store_cannot_be_reached() {
    let commands: [&[&str]; 6] = [
        &["show", "0b6f"],
        &["list"],
        &["inbox", "list", "--as", "bob"],
        &["inbox", "read", "--as", "bob", "0b6f"],
        &["inbox", "archive", "--as", "bob", "0b6f"],
        &["inbox", "unread", "--as", "bob", "0b6f"],
    ];

    for args in commands {
        let text = failure_text(run_on(FakeStore::unreachable(), args));

        assert_eq!(text, "the fake Store is unreachable", "{args:?}");
    }
}

const CREATE_WITHOUT_KEY: [&str; 7] = [
    "create",
    "--from",
    "alice",
    "--to",
    "bob",
    "--subject",
    "hi",
];

fn key(text: &str) -> IdempotencyKey {
    text.parse().expect("a valid Idempotency key")
}

fn create_with<'a>(extra: &[&'a str]) -> Vec<&'a str> {
    CREATE_WITHOUT_KEY.iter().chain(extra).copied().collect()
}

#[test]
fn a_create_with_an_unknown_outcome_says_so_and_shows_the_key_given_with_the_rerun() {
    let args = create_with(&["--key", "deploy-1"]);
    let mut store = FakeStore::outcome_unknown_on_create();

    let text = failure_text(run_on_borrowed_store(&mut store, &args));

    assert_eq!(
        text,
        "the Store gave no usable answer (none, only UNAVAILABLE ones, or one that could not be \
         read), so whether the Message was stored is unknown: the fake Store gave no answer; \
         run the same command again with --key=deploy-1 to store it at most once"
    );
    assert_eq!(store.created_with, [key("deploy-1")]);
}

#[test]
fn a_create_with_an_unknown_outcome_shows_the_random_key_it_sent_to_the_store_once() {
    let args = create_with(&[]);
    let mut store = FakeStore::outcome_unknown_on_create();

    let text = failure_text(run_on_borrowed_store(&mut store, &args));

    let [sent] = store.created_with.as_slice() else {
        panic!("the Store received {:?}", store.created_with);
    };
    let sent = sent.to_string();
    assert_eq!(
        text.matches(sent.as_str()).count(),
        1,
        "the hint was {text}"
    );
    assert!(
        text.ends_with(&format!("--key={sent} to store it at most once")),
        "the hint was {text}"
    );
}

#[test]
fn a_key_that_starts_with_a_dash_is_given_to_the_rerun_with_an_equals_sign() {
    let args = create_with(&["--key=-foo"]);

    let text = failure_text(run_on(FakeStore::outcome_unknown_on_create(), &args));

    let rerun_flag = text
        .rsplit_once(" again with ")
        .and_then(|(_, tail)| tail.split_once(" to store"))
        .map(|(flag, _)| flag)
        .unwrap_or_else(|| panic!("the hint was {text}"));
    assert_eq!(rerun_flag, "--key=-foo");
    let rerun = create_with(&[rerun_flag]);
    let mut store = FakeStore::empty();
    let reran = run_on_borrowed_store(&mut store, &rerun);
    assert!(reran.is_ok(), "the rerun in the hint failed");
    assert_eq!(store.created_with, [key("-foo")]);
}

#[test]
fn a_key_with_characters_a_shell_reads_is_quoted_in_the_hint() {
    let args = create_with(&["--key", "it's a key"]);

    let text = failure_text(run_on(FakeStore::outcome_unknown_on_create(), &args));

    assert!(
        text.contains(r"--key='it'\''s a key' to store"),
        "the hint was {text}"
    );
}

#[test]
fn prepare_refuses_a_repeated_receiver_as_a_usage_error_with_exit_status_2() {
    let result = prepare(parse(&[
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
