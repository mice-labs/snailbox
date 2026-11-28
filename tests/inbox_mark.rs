//! `inbox read`, `inbox archive` and `inbox unread` set a Receiver's Delivery state: every
//! transition works, several ids are marked together or not at all, marking a Delivery with the
//! state it has changes nothing, and one Receiver's marking leaves another's Delivery alone. Each
//! test runs the built binary against a temporary `SNAILBOX_HOME`.

mod common;

use common::{snailbox, stderr, stdout, store_message, TempFolder};
use serde_json::Value;

/// A Delivery as `show --json` prints it, for the Receiver `to`.
fn delivery(home: &TempFolder, id: &str, to: &str) -> Value {
    let output = snailbox(home.path(), &["show", id, "--json"]);
    assert!(output.status.success(), "show failed: {}", stderr(&output));
    let shown: Value = serde_json::from_str(&stdout(&output)).expect("show --json prints JSON");
    shown["deliveries"]
        .as_array()
        .expect("deliveries is an array")
        .iter()
        .find(|delivery| delivery["to"] == to)
        .unwrap_or_else(|| panic!("no Delivery for {to}"))
        .clone()
}

fn state(home: &TempFolder, id: &str, to: &str) -> String {
    delivery(home, id, to)["state"]
        .as_str()
        .expect("state is a string")
        .to_owned()
}

/// Runs `inbox <verb> --as <name> <ids>`, failing the test unless it succeeded silently.
fn mark(home: &TempFolder, verb: &str, name: &str, ids: &[&str]) {
    let output = snailbox(home.path(), &[&["inbox", verb, "--as", name], ids].concat());
    assert!(
        output.status.success(),
        "{verb} failed: {}",
        stderr(&output)
    );
    assert!(output.stdout.is_empty(), "stdout was {}", stdout(&output));
    assert!(output.stderr.is_empty(), "stderr was {}", stderr(&output));
}

/// Each marking verb and the Delivery state it sets, as `show --json` prints the state.
const VERBS_AND_STATES: [(&str, &str); 3] = [
    ("read", "read"),
    ("archive", "archived"),
    ("unread", "unread"),
];

/// What `inbox <verb> <args>` printed on standard error, failing the test unless it exited
/// non-zero with nothing on standard output. `args` are passed as given, `--as` among them.
fn failed_mark(home: &TempFolder, verb: &str, args: &[&str]) -> String {
    let output = snailbox(home.path(), &[&["inbox", verb], args].concat());
    assert!(!output.status.success(), "{verb} succeeded");
    assert!(output.stdout.is_empty(), "stdout was {}", stdout(&output));
    stderr(&output)
}

/// `state_changed_at` is stored to whole seconds, so a change in it shows only after the clock
/// has moved past the second the Delivery was last marked in.
fn wait_for_the_next_second() {
    std::thread::sleep(std::time::Duration::from_millis(1100));
}

#[test]
fn every_transition_between_the_three_states_works() {
    for (from_verb, _) in VERBS_AND_STATES {
        for (to_verb, to_state) in VERBS_AND_STATES {
            let home = TempFolder::new("transitions");
            let id = store_message(&home, "alice", &["bob"], "hi");
            mark(&home, from_verb, "bob", &[&id]);

            mark(&home, to_verb, "bob", &[&id]);

            assert_eq!(
                state(&home, &id, "bob"),
                to_state,
                "{from_verb} then {to_verb}"
            );
        }
    }
}

#[test]
fn plain_text_show_prints_the_state_marking_set() {
    let home = TempFolder::new("mark-plain-show");
    let id = store_message(&home, "alice", &["bob"], "hi");

    for (verb, marked_state) in VERBS_AND_STATES {
        mark(&home, verb, "bob", &[&id]);

        let output = snailbox(home.path(), &["show", &id]);

        assert!(output.status.success(), "show failed: {}", stderr(&output));
        assert!(
            stdout(&output).contains(&format!("bob ({marked_state} since ")),
            "after {verb}, show printed {}",
            stdout(&output)
        );
    }
}

#[test]
fn marking_by_a_prefix_sets_the_state() {
    let home = TempFolder::new("mark-prefix");
    let id = store_message(&home, "alice", &["bob"], "hi");

    mark(&home, "read", "bob", &[&id[..8]]);

    assert_eq!(state(&home, &id, "bob"), "read");
}

#[test]
fn several_ids_in_one_command_are_all_marked() {
    let home = TempFolder::new("mark-several");
    let first = store_message(&home, "alice", &["bob"], "one");
    let second = store_message(&home, "alice", &["bob"], "two");

    mark(&home, "archive", "bob", &[&first, &second]);

    assert_eq!(state(&home, &first, "bob"), "archived");
    assert_eq!(state(&home, &second, "bob"), "archived");
}

#[test]
fn an_id_that_matches_no_message_marks_nothing_and_fails_as_show_does() {
    let home = TempFolder::new("mark-no-match");
    let id = store_message(&home, "alice", &["bob"], "hi");
    // Ids are hex, so `z` starts none.
    let error = failed_mark(&home, "read", &["--as", "bob", &id, "z"]);

    assert_eq!(
        error,
        "snailbox: no Message has an id starting with z; an ID argument of inbox read, archive \
         and unread takes a Message id (or a unique prefix of one), not a date or time; run \
         `snailbox list` to find one\n"
    );
    assert_eq!(state(&home, &id, "bob"), "unread");
}

#[test]
fn a_prefix_that_matches_several_messages_marks_nothing_and_lists_them() {
    let home = TempFolder::new("mark-several-match");
    let (first_character, earlier, later) = common::two_ids_sharing_a_first_character(&home);
    let other = store_message(&home, "alice", &["bob"], "other");

    let error = failed_mark(&home, "read", &["--as", "bob", &other, &first_character]);

    assert!(
        error.starts_with(&format!(
            "snailbox: the id prefix {first_character} matches several Messages:\n"
        )) && error.contains(&earlier)
            && error.contains(&later)
            && error.ends_with("\ngive more characters of the id to pick one\n"),
        "stderr was {error}"
    );
    assert_eq!(state(&home, &other, "bob"), "unread");
    assert_eq!(state(&home, &earlier, "bob"), "unread");
}

#[test]
fn a_message_with_no_delivery_for_the_name_marks_nothing_and_names_both() {
    let home = TempFolder::new("mark-no-delivery");
    let mine = store_message(&home, "alice", &["bob"], "to bob");
    let not_mine = store_message(&home, "alice", &["carol"], "to carol");

    let error = failed_mark(&home, "read", &["--as", "bob", &mine, &not_mine]);

    assert_eq!(
        error,
        format!("snailbox: Message {not_mine} has no Delivery for bob\n")
    );
    assert_eq!(state(&home, &mine, "bob"), "unread");
    assert_eq!(state(&home, &not_mine, "carol"), "unread");
}

#[test]
fn marking_a_delivery_with_the_state_it_has_leaves_its_change_time_as_it_was() {
    for (verb, _) in VERBS_AND_STATES {
        let home = TempFolder::new("mark-idempotent");
        let id = store_message(&home, "alice", &["bob"], "hi");
        mark(&home, verb, "bob", &[&id]);
        let before = delivery(&home, &id, "bob");
        wait_for_the_next_second();

        mark(&home, verb, "bob", &[&id]);

        assert_eq!(delivery(&home, &id, "bob"), before, "{verb} then {verb}");
    }
}

#[test]
fn changing_the_state_moves_the_change_time_forward() {
    let home = TempFolder::new("mark-moves-time");
    let id = store_message(&home, "alice", &["bob"], "hi");
    let before = delivery(&home, &id, "bob");
    wait_for_the_next_second();

    mark(&home, "read", "bob", &[&id]);

    let after = delivery(&home, &id, "bob");
    assert!(
        after["state_changed_at"].as_str() > before["state_changed_at"].as_str(),
        "state_changed_at went from {} to {}",
        before["state_changed_at"],
        after["state_changed_at"]
    );
}

#[test]
fn marking_as_one_receiver_leaves_another_receivers_delivery_alone() {
    let home = TempFolder::new("mark-other-receiver");
    let id = store_message(&home, "alice", &["bob", "carol"], "hi");
    let carol_before = delivery(&home, &id, "carol");
    wait_for_the_next_second();

    mark(&home, "archive", "bob", &[&id]);

    assert_eq!(state(&home, &id, "bob"), "archived");
    assert_eq!(delivery(&home, &id, "carol"), carol_before);
}

#[test]
fn a_missing_or_blank_as_is_refused_and_marks_nothing() {
    let home = TempFolder::new("mark-as-refused");
    let id = store_message(&home, "alice", &["bob"], "hi");

    let missing = failed_mark(&home, "read", &[&id]);
    let blank = failed_mark(&home, "read", &["--as", "  ", &id]);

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
    assert_eq!(state(&home, &id, "bob"), "unread");
}

#[test]
fn an_empty_id_is_refused() {
    let home = TempFolder::new("mark-empty-id");
    let id = store_message(&home, "alice", &["bob"], "hi");

    let error = failed_mark(&home, "read", &["--as", "bob", &id, ""]);

    assert_eq!(
        error,
        "error: invalid value '' for '<ID>...': an id prefix cannot be empty\n\n\
         For more information, try '--help'.\n"
    );
    assert_eq!(state(&home, &id, "bob"), "unread");
}
