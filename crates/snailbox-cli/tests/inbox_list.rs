//! `inbox list --as <name>` lists the Messages with a Delivery for that name, oldest stored
//! first, including a Message its Sender addressed to themselves, each with its Delivery
//! state and the time that state last changed; `--state` narrows the Deliveries before the
//! limit applies. Each test runs the built binary against a temporary `SNAILBOX_STORE`.

mod common;

use common::{
    command_in, create, failed, mark, refused_arguments, shown_delivery, snailbox, stderr, stdout,
    store_message, TempFolder,
};
use serde_json::Value;
use std::process::Output;

/// Runs `inbox list` with `args`, failing the test unless it succeeded with nothing on
/// standard error.
fn inbox_list(home: &TempFolder, args: &[&str]) -> Output {
    let output = snailbox(home.path(), &[&["inbox", "list"], args].concat());
    assert!(
        output.status.success(),
        "inbox list failed: {}",
        stderr(&output)
    );
    assert!(output.stderr.is_empty(), "stderr was {}", stderr(&output));
    output
}

/// The object `inbox list --json` printed with `args`.
fn listed(home: &TempFolder, args: &[&str]) -> Value {
    let output = inbox_list(home, &[&["--json"], args].concat());
    serde_json::from_str(&stdout(&output)).expect("inbox list --json prints JSON")
}

/// The subjects of the Messages in `listing`, in order.
fn subjects_of(listing: &Value) -> Vec<String> {
    listing["messages"]
        .as_array()
        .expect("messages is an array")
        .iter()
        .map(|message| message["subject"].as_str().expect("a subject").to_owned())
        .collect()
}

/// The subjects of the Messages `inbox list --json` printed with `args`, in order.
fn subjects(home: &TempFolder, args: &[&str]) -> Vec<String> {
    subjects_of(&listed(home, args))
}

/// What `inbox list` printed on standard error with `args`, as `failed` checks it.
fn failed_inbox_list(home: &TempFolder, args: &[&str]) -> String {
    failed(home, &[&["inbox", "list"], args].concat())
}

/// What `inbox list` printed on standard error with `args`, as `refused_arguments` checks it.
fn refused_inbox_list(home: &TempFolder, args: &[&str]) -> String {
    refused_arguments(home, &[&["inbox", "list"], args].concat())
}

/// A home holding "one" (to bob), "two" (to carol), "three" (to bob and carol) and "four" (to
/// bob), all from alice, with bob's Delivery of "one" Read and of "three" Archived.
fn home_with_mixed_states(name: &str) -> (TempFolder, Vec<String>) {
    let home = TempFolder::new(name);
    let ids: Vec<String> = [
        ("one", vec!["bob"]),
        ("two", vec!["carol"]),
        ("three", vec!["bob", "carol"]),
        ("four", vec!["bob"]),
    ]
    .iter()
    .map(|(subject, to)| store_message(&home, "alice", to, subject))
    .collect();
    mark(&home, "read", "bob", &[&ids[0]]);
    mark(&home, "archive", "bob", &[&ids[2]]);
    (home, ids)
}

#[test]
fn it_lists_only_the_messages_with_a_delivery_for_the_name_oldest_first() {
    let (home, _) = home_with_mixed_states("inbox-list-names");

    assert_eq!(subjects(&home, &["--as", "bob"]), ["one", "three", "four"]);
    assert_eq!(subjects(&home, &["--as", "carol"]), ["two", "three"]);
}

/// Waits a second, so the next Delivery change is a whole second after the last: change times
/// are printed at second resolution.
fn let_a_second_pass() {
    std::thread::sleep(std::time::Duration::from_millis(1100));
}

#[test]
fn marking_an_older_message_after_a_newer_one_does_not_reorder_the_listing() {
    let home = TempFolder::new("inbox-list-marked-late");
    let ids: Vec<String> = ["m1", "m2", "m3"]
        .iter()
        .map(|subject| store_message(&home, "alice", &["bob"], subject))
        .collect();

    // Change times run m3, m1, m2: neither the creation order nor its reverse, so an ordering
    // by change time cannot match by chance.
    mark(&home, "read", "bob", &[&ids[2]]);
    let_a_second_pass();
    mark(&home, "read", "bob", &[&ids[0]]);
    let_a_second_pass();
    mark(&home, "read", "bob", &[&ids[1]]);

    assert!(stored_change_time(&home, &ids[2], "bob") < stored_change_time(&home, &ids[0], "bob"));
    assert!(stored_change_time(&home, &ids[0], "bob") < stored_change_time(&home, &ids[1], "bob"));
    assert_eq!(subjects(&home, &["--as", "bob"]), ["m1", "m2", "m3"]);
}

#[test]
fn a_message_its_sender_addressed_to_themselves_is_in_their_inbox_unread_and_markable() {
    let home = TempFolder::new("inbox-list-to-self");
    let id = store_message(&home, "alice", &["alice"], "note to self");

    let before = listed(&home, &["--as", "alice"]);
    assert_eq!(subjects_of(&before), ["note to self"]);
    assert_eq!(before["messages"][0]["id"], id.as_str());
    assert_eq!(before["messages"][0]["state"], "unread");

    mark(&home, "read", "alice", &[&id]);

    assert_eq!(
        subjects(&home, &["--as", "alice", "--state", "read"]),
        ["note to self"]
    );
}

#[test]
fn on_a_message_shared_with_another_receiver_each_line_carries_the_names_own_state() {
    let (home, ids) = home_with_mixed_states("inbox-list-shared");

    let json = listed(&home, &["--as", "carol"]);
    let text = stdout(&inbox_list(&home, &["--as", "carol"]));

    let shared = &json["messages"][1];
    assert_eq!(shared["id"], ids[2].as_str());
    assert_eq!(shared["state"], "unread");
    assert_eq!(
        shared["state_changed_at"],
        stored_change_time(&home, &ids[2], "carol").as_str()
    );
    let line: Vec<&str> = text
        .lines()
        .nth(1)
        .expect("a line for three")
        .split('\t')
        .collect();
    assert_eq!(line[0], &ids[2][..8]);
    assert_eq!(line[5], "unread");
}

#[test]
fn a_name_with_no_deliveries_prints_nothing_and_succeeds() {
    let (home, _) = home_with_mixed_states("inbox-list-nobody");

    let output = inbox_list(&home, &["--as", "dave"]);

    assert!(output.stdout.is_empty(), "stdout was {}", stdout(&output));
}

/// The `state_changed_at` `show --json` prints for `name`'s Delivery of the Message `id`.
fn stored_change_time(home: &TempFolder, id: &str, name: &str) -> String {
    shown_delivery(home, id, name)["state_changed_at"]
        .as_str()
        .expect("a time")
        .to_owned()
}

#[test]
fn each_text_line_ends_with_the_delivery_state_and_its_change_time() {
    let (home, ids) = home_with_mixed_states("inbox-list-text");

    let output = command_in(home.path())
        .env("TZ", "UTC")
        .args(["inbox", "list", "--as", "bob"])
        .output()
        .expect("the snailbox binary runs");
    let text = stdout(&output);

    let lines: Vec<Vec<&str>> = text
        .lines()
        .map(|line| line.split('\t').collect())
        .collect();
    assert_eq!(lines.len(), 3);
    for (line, (id, subject, state)) in lines.iter().zip([
        (&ids[0], "one", "read"),
        (&ids[2], "three", "archived"),
        (&ids[3], "four", "unread"),
    ]) {
        assert_eq!(line.len(), 7, "fields of {line:?}");
        assert_eq!(line[0], &id[..8]);
        assert_eq!(line[4], subject);
        assert_eq!(line[5], state);
        let stored = stored_change_time(&home, id, "bob");
        assert_eq!(
            line[6],
            stored.replace('T', " ").replace('Z', " +00:00"),
            "change time of {subject}"
        );
    }
}

#[test]
fn json_elements_carry_state_and_state_changed_at_in_the_outer_object_of_list() {
    let (home, ids) = home_with_mixed_states("inbox-list-json");

    let json = listed(&home, &["--as", "bob"]);

    let outer: Vec<&String> = json.as_object().expect("an object").keys().collect();
    assert_eq!(outer, ["left_out", "messages", "next"]);
    let first = &json["messages"][0];
    assert_eq!(first["id"], ids[0].as_str());
    assert_eq!(first["state"], "read");
    assert_eq!(first["to"], serde_json::json!(["bob"]));
    for (element, id) in json["messages"]
        .as_array()
        .expect("messages is an array")
        .iter()
        .zip([&ids[0], &ids[2], &ids[3]])
    {
        assert_eq!(
            element["state_changed_at"],
            stored_change_time(&home, id, "bob").as_str()
        );
    }
    assert_eq!(json["messages"][1]["state"], "archived");
    assert_eq!(json["messages"][2]["state"], "unread");
    assert_eq!(json["left_out"], 0);
    assert!(json["next"].is_null());
}

#[test]
fn without_state_every_state_is_returned_and_each_state_filter_narrows() {
    let (home, _) = home_with_mixed_states("inbox-list-state");
    let bob = ["--as", "bob"];

    assert_eq!(
        subjects(&home, &[&bob[..], &["--state", "unread"]].concat()),
        ["four"]
    );
    assert_eq!(
        subjects(&home, &[&bob[..], &["--state", "read"]].concat()),
        ["one"]
    );
    assert_eq!(
        subjects(&home, &[&bob[..], &["--state", "archived"]].concat()),
        ["three"]
    );
    assert_eq!(
        subjects(
            &home,
            &[&bob[..], &["--state", "read", "--state", "unread"]].concat()
        ),
        ["one", "four"]
    );
}

#[test]
fn an_unknown_state_is_refused_while_parsing_arguments() {
    let (home, _) = home_with_mixed_states("inbox-list-bad-state");

    let error = refused_inbox_list(&home, &["--as", "bob", "--state", "deleted"]);

    assert_eq!(
        error,
        "error: invalid value 'deleted' for '--state <STATE>': deleted is not a Delivery state\n\n\
         For more information, try '--help'.\n"
    );
}

#[test]
fn the_filters_of_list_apply_to_the_inbox() {
    let (home, ids) = home_with_mixed_states("inbox-list-filters");
    store_message(&home, "erin", &["bob"], "five");

    assert_eq!(
        subjects(&home, &["--as", "bob", "--from", "erin"]),
        ["five"]
    );
    assert_eq!(
        subjects(&home, &["--as", "bob", "--after", &ids[0][..8]]),
        ["three", "four", "five"]
    );
    assert_eq!(
        subjects(&home, &["--as", "bob", "--before", &ids[3][..8]]),
        ["one", "three"]
    );
}

#[test]
fn state_combined_with_from_keeps_only_that_senders_deliveries_in_the_state() {
    let (home, _) = home_with_mixed_states("inbox-list-state-from");
    store_message(&home, "erin", &["bob"], "five");
    let six = store_message(&home, "erin", &["bob"], "six");
    mark(&home, "read", "bob", &[&six]);

    assert_eq!(
        subjects(&home, &["--as", "bob", "--from", "erin", "--state", "read"]),
        ["six"]
    );
    assert_eq!(
        subjects(
            &home,
            &["--as", "bob", "--from", "alice", "--state", "unread"]
        ),
        ["four"]
    );
}

#[test]
fn state_combined_with_before_keeps_only_the_older_deliveries_in_the_state() {
    let (home, ids) = home_with_mixed_states("inbox-list-state-before");

    assert_eq!(
        subjects(
            &home,
            &["--as", "bob", "--state", "read", "--before", &ids[3][..8]]
        ),
        ["one"]
    );
    assert_eq!(
        subjects(
            &home,
            &[
                "--as",
                "bob",
                "--state",
                "archived",
                "--before",
                &ids[3][..8]
            ]
        ),
        ["three"]
    );
}

#[test]
fn a_zero_limit_and_an_unknown_cursor_are_refused_as_list_refuses_them() {
    let (home, _) = home_with_mixed_states("inbox-list-refusals");

    let zero = refused_inbox_list(&home, &["--as", "bob", "--limit", "0"]);

    assert_eq!(
        zero,
        "error: invalid value '0' for '--limit <N>': the limit must be at least 1\n\n\
         For more information, try '--help'.\n"
    );
    for flag in [
        "--after",
        "--before",
        "--upthread",
        "--downthread",
        "--thread",
    ] {
        let error = failed_inbox_list(&home, &["--as", "bob", flag, "ffffffff-ffff"]);
        assert_eq!(
            error,
            format!(
                "snailbox: no Message has an id starting with ffffffff-ffff; {flag} takes a \
                 Message id (or a unique prefix of one), not a date or time; run `snailbox list` \
                 to find one\n"
            ),
            "stderr for {flag}"
        );
    }
}

#[test]
fn a_limit_that_is_not_a_number_is_refused_with_the_reason() {
    let (home, _) = home_with_mixed_states("inbox-list-limit-not-a-number");

    let not_a_number = refused_inbox_list(&home, &["--as", "bob", "--limit", "many"]);

    assert_eq!(
        not_a_number,
        "error: invalid value 'many' for '--limit <N>': the limit is not a number: invalid digit \
         found in string\n\n\
         For more information, try '--help'.\n"
    );
}

#[test]
fn the_state_narrows_the_deliveries_before_the_limit_applies() {
    let home = TempFolder::new("inbox-list-limit");
    let ids: Vec<String> = (1..=5)
        .map(|n| store_message(&home, "alice", &["bob"], &format!("m{n}")))
        .collect();
    for id in [&ids[0], &ids[1], &ids[2]] {
        mark(&home, "read", "bob", &[id]);
    }

    let newest = listed(&home, &["--as", "bob", "--state", "read", "--limit", "2"]);
    let oldest = listed(
        &home,
        &[
            "--as",
            "bob",
            "--state",
            "read",
            "--limit",
            "2",
            "--after",
            &ids[0][..8],
        ],
    );

    assert_eq!(subjects_of(&newest), ["m2", "m3"]);
    assert_eq!(newest["left_out"], 1);
    assert_eq!(newest["next"], format!("--before {}", ids[1]));
    assert_eq!(subjects_of(&oldest), ["m2", "m3"]);
    assert_eq!(oldest["left_out"], 0);
}

#[test]
fn with_after_and_a_state_the_limit_keeps_the_oldest_and_the_next_cursor_continues_forward() {
    let home = TempFolder::new("inbox-list-after-cut");
    let ids: Vec<String> = (1..=6)
        .map(|n| store_message(&home, "alice", &["bob"], &format!("m{n}")))
        .collect();
    for id in [&ids[0], &ids[1], &ids[2], &ids[3], &ids[4]] {
        mark(&home, "read", "bob", &[id]);
    }
    let first = ids[0][..8].to_owned();

    let cut = listed(
        &home,
        &[
            "--as", "bob", "--state", "read", "--after", &first, "--limit", "2",
        ],
    );
    let text = stdout(&inbox_list(
        &home,
        &[
            "--as", "bob", "--state", "read", "--after", &first, "--limit", "2",
        ],
    ));

    assert_eq!(subjects_of(&cut), ["m2", "m3"]);
    assert_eq!(cut["left_out"], 2);
    assert_eq!(cut["next"], format!("--after {}", ids[2]));
    let last = text.lines().last().expect("a last line");
    assert!(
        last.starts_with("2 newer Messages left out by the limit")
            && last.ends_with(&format!("--after {} in place of any --after", ids[2])),
        "{last}"
    );
}

#[test]
fn text_output_ends_with_the_left_out_notice_when_the_limit_cuts() {
    let home = TempFolder::new("inbox-list-notice");
    let ids: Vec<String> = (1..=3)
        .map(|n| store_message(&home, "alice", &["bob"], &format!("m{n}")))
        .collect();

    mark(&home, "read", "bob", &[&ids[0]]);
    mark(&home, "read", "bob", &[&ids[1]]);

    let text = stdout(&inbox_list(&home, &["--as", "bob", "--limit", "1"]));
    let filtered = stdout(&inbox_list(
        &home,
        &["--as", "bob", "--state", "read", "--limit", "1"],
    ));

    let last = text.lines().last().expect("a last line");
    assert!(
        last.starts_with("2 older Messages left out by the limit"),
        "{last}"
    );
    let last = filtered.lines().last().expect("a last line");
    assert!(
        last.starts_with("1 older Message left out by the limit")
            && last.contains(&format!("--before {}", ids[1])),
        "{last}"
    );
}

#[test]
fn inbox_list_has_no_to_flag() {
    let (home, _) = home_with_mixed_states("inbox-list-no-to");

    let error = refused_inbox_list(&home, &["--as", "bob", "--to", "carol"]);

    assert_eq!(
        error,
        "error: unexpected argument '--to' found\n\n\
         Usage: snailbox inbox list --as <NAME>\n\n\
         For more information, try '--help'.\n"
    );
}

#[test]
fn a_missing_or_blank_as_is_refused() {
    let (home, _) = home_with_mixed_states("inbox-list-as");

    let missing = refused_inbox_list(&home, &[]);
    let blank = refused_inbox_list(&home, &["--as", "  "]);

    assert_eq!(
        missing,
        "error: the following required arguments were not provided:\n  --as <NAME>\n\n\
         Usage: snailbox inbox list --as <NAME>\n\n\
         For more information, try '--help'.\n"
    );
    assert_eq!(
        blank,
        "error: invalid value '  ' for '--as <NAME>': the name is blank; give a name\n\n\
         For more information, try '--help'.\n"
    );
}

#[test]
fn list_json_has_no_state_fields_and_list_help_has_no_state_flag() {
    let (home, _) = home_with_mixed_states("inbox-list-unchanged");

    let json = serde_json::from_str::<Value>(&stdout(&snailbox(home.path(), &["list", "--json"])))
        .expect("list --json prints JSON");
    let help = stdout(&snailbox(home.path(), &["list", "--help"]));

    assert!(json["messages"][0].get("state").is_none());
    assert!(json["messages"][0].get("state_changed_at").is_none());
    assert!(!help.contains("--state"), "help was {help}");
}

/// A home where the Messages are stored in the order m1 to m5, bob has a Delivery of all but
/// m3, and bob's Delivery of m2 is Read and of m4 Archived:
///
/// ```text
/// m1 ─ m2 ─ m4 ─ m5
///   └─ m3 (to carol only)
/// ```
fn home_with_a_reply_tree() -> (TempFolder, Vec<String>) {
    let home = TempFolder::new("inbox-list-tree");
    let m1 = store_message(&home, "alice", &["bob"], "m1");
    let mut ids = vec![m1];
    for (subject, to, parent) in [
        ("m2", "bob", 0),
        ("m3", "carol", 0),
        ("m4", "bob", 1),
        ("m5", "bob", 3),
    ] {
        let id = create(
            home.path(),
            &[
                "--from",
                "alice",
                "--to",
                to,
                "--subject",
                subject,
                "--reply-to",
                &ids[parent],
            ],
        );
        ids.push(id);
    }
    mark(&home, "read", "bob", &[&ids[1]]);
    mark(&home, "archive", "bob", &[&ids[3]]);
    (home, ids)
}

#[test]
fn the_thread_flags_follow_replies_but_keep_only_deliveries_for_the_name_in_a_state_asked_for() {
    let (home, ids) = home_with_a_reply_tree();
    let bob = ["--as", "bob"];
    let with = |flags: &[&str]| subjects(&home, &[&bob[..], flags].concat());

    assert_eq!(with(&["--downthread", &ids[0]]), ["m1", "m2", "m4", "m5"]);
    assert_eq!(
        with(&[
            "--downthread",
            &ids[0],
            "--state",
            "read",
            "--state",
            "unread"
        ]),
        ["m1", "m2", "m5"]
    );
    assert_eq!(with(&["--upthread", &ids[4]]), ["m1", "m2", "m4", "m5"]);
    assert_eq!(
        with(&[
            "--upthread",
            &ids[4],
            "--state",
            "read",
            "--state",
            "archived"
        ]),
        ["m2", "m4"]
    );
    assert_eq!(with(&["--thread", &ids[1]]), ["m1", "m2", "m4", "m5"]);
    assert_eq!(with(&["--thread", &ids[1], "--state", "archived"]), ["m4"]);
    assert_eq!(with(&["--thread", &ids[2]]), ["m1"]);
}
