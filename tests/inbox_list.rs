//! `inbox list --as <name>` lists the Messages with a Delivery for that name, oldest stored
//! first, each with its Delivery state and the time that state last changed; `--state` narrows
//! the Deliveries before the limit applies. Each test runs the built binary against a temporary
//! `SNAILBOX_HOME`.

mod common;

use common::{snailbox, stderr, stdout, store_message, TempFolder};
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

/// The subjects of the Messages `inbox list --json` printed with `args`, in order.
fn subjects(home: &TempFolder, args: &[&str]) -> Vec<String> {
    listed(home, args)["messages"]
        .as_array()
        .expect("messages is an array")
        .iter()
        .map(|message| message["subject"].as_str().expect("a subject").to_owned())
        .collect()
}

fn mark(home: &TempFolder, verb: &str, name: &str, id: &str) {
    let output = snailbox(home.path(), &["inbox", verb, "--as", name, id]);
    assert!(
        output.status.success(),
        "{verb} failed: {}",
        stderr(&output)
    );
}

/// What `inbox list` printed on standard error with `args`, failing the test unless it exited
/// non-zero with nothing on standard output.
fn failed_inbox_list(home: &TempFolder, args: &[&str]) -> String {
    let output = snailbox(home.path(), &[&["inbox", "list"], args].concat());
    assert!(!output.status.success(), "inbox list succeeded");
    assert!(output.stdout.is_empty(), "stdout was {}", stdout(&output));
    stderr(&output)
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
    mark(&home, "read", "bob", &ids[0]);
    mark(&home, "archive", "bob", &ids[2]);
    (home, ids)
}

#[test]
fn it_lists_only_the_messages_with_a_delivery_for_the_name_oldest_first() {
    let (home, _) = home_with_mixed_states("inbox-list-names");

    assert_eq!(subjects(&home, &["--as", "bob"]), ["one", "three", "four"]);
    assert_eq!(subjects(&home, &["--as", "carol"]), ["two", "three"]);
}

#[test]
fn a_name_with_no_deliveries_prints_nothing_and_succeeds() {
    let (home, _) = home_with_mixed_states("inbox-list-nobody");

    let output = inbox_list(&home, &["--as", "dave"]);

    assert!(output.stdout.is_empty(), "stdout was {}", stdout(&output));
}

#[test]
fn each_text_line_ends_with_the_delivery_state_and_its_change_time() {
    let (home, ids) = home_with_mixed_states("inbox-list-text");

    let text = stdout(&inbox_list(&home, &["--as", "bob"]));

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
        assert!(
            line[6].starts_with("20") && line[6].len() == "2026-11-28 09:00:00 +09:00".len(),
            "change time was {}",
            line[6]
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
    let changed = first["state_changed_at"].as_str().expect("a time");
    assert!(
        changed.len() == "2026-11-28T09:00:00Z".len() && changed.ends_with('Z'),
        "state_changed_at was {changed}"
    );
    assert_eq!(first["to"], serde_json::json!(["bob"]));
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

    let error = failed_inbox_list(&home, &["--as", "bob", "--state", "deleted"]);

    assert!(
        error.starts_with(
            "error: invalid value 'deleted' for '--state <STATE>': deleted is not a Delivery state"
        ),
        "stderr was {error}"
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
    assert_eq!(
        subjects(&home, &["--as", "bob", "--downthread", &ids[0][..8]]),
        ["one"]
    );
}

#[test]
fn the_state_narrows_the_deliveries_before_the_limit_applies() {
    let home = TempFolder::new("inbox-list-limit");
    let ids: Vec<String> = (1..=5)
        .map(|n| store_message(&home, "alice", &["bob"], &format!("m{n}")))
        .collect();
    for id in [&ids[0], &ids[1], &ids[2]] {
        mark(&home, "read", "bob", id);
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

fn subjects_of(listing: &Value) -> Vec<&str> {
    listing["messages"]
        .as_array()
        .expect("messages is an array")
        .iter()
        .map(|message| message["subject"].as_str().expect("a subject"))
        .collect()
}

#[test]
fn text_output_ends_with_the_left_out_notice_when_the_limit_cuts() {
    let home = TempFolder::new("inbox-list-notice");
    for n in 1..=3 {
        store_message(&home, "alice", &["bob"], &format!("m{n}"));
    }

    let text = stdout(&inbox_list(&home, &["--as", "bob", "--limit", "1"]));

    let last = text.lines().last().expect("a last line");
    assert!(
        last.starts_with("2 older Messages left out by the limit"),
        "{last}"
    );
}

#[test]
fn inbox_list_has_no_to_flag() {
    let (home, _) = home_with_mixed_states("inbox-list-no-to");

    let error = failed_inbox_list(&home, &["--as", "bob", "--to", "carol"]);

    assert!(
        error.starts_with("error: unexpected argument '--to' found"),
        "stderr was {error}"
    );
}

#[test]
fn a_missing_or_blank_as_is_refused() {
    let (home, _) = home_with_mixed_states("inbox-list-as");

    let missing = failed_inbox_list(&home, &[]);
    let blank = failed_inbox_list(&home, &["--as", "  "]);

    assert!(
        missing.starts_with(
            "error: the following required arguments were not provided:\n  --as <NAME>\n"
        ),
        "stderr was {missing}"
    );
    assert!(
        blank.starts_with("error: invalid value '  ' for '--as <NAME>': the name is blank"),
        "stderr was {blank}"
    );
}

#[test]
fn list_prints_no_delivery_state_and_has_no_state_flag() {
    let (home, _) = home_with_mixed_states("inbox-list-unchanged");

    let json = serde_json::from_str::<Value>(&stdout(&snailbox(home.path(), &["list", "--json"])))
        .expect("list --json prints JSON");
    let help = stdout(&snailbox(home.path(), &["list", "--help"]));

    assert!(json["messages"][0].get("state").is_none());
    assert!(json["messages"][0].get("state_changed_at").is_none());
    assert!(!help.contains("--state"), "help was {help}");
}
