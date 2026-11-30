//! `inbox read`, `inbox archive` and `inbox unread` set a Receiver's Delivery state: every
//! transition works, several ids are marked together or not at all, marking a Delivery with the
//! state it has changes nothing, one Receiver's marking leaves another's Delivery alone, and a
//! command with no id, an empty id, or a missing or blank `--as` is a usage error. Each test runs the built
//! binary against a temporary `SNAILBOX_HOME`.

mod common;

use common::{
    failed, mark, refused_arguments, shown_delivery, snailbox, stderr, stdout, store_message,
    TempFolder,
};

fn state(home: &TempFolder, id: &str, to: &str) -> String {
    shown_delivery(home, id, to)["state"]
        .as_str()
        .expect("state is a string")
        .to_owned()
}

/// Each marking verb and the Delivery state it sets, as `show --json` prints the state.
const VERBS_AND_STATES: [(&str, &str); 3] = [
    ("read", "read"),
    ("archive", "archived"),
    ("unread", "unread"),
];

/// What `inbox <verb> <args>` printed on standard error, as `failed` checks it. `args` are
/// passed as given, `--as` among them.
fn failed_mark(home: &TempFolder, verb: &str, args: &[&str]) -> String {
    failed(home, &[&["inbox", verb], args].concat())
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

    assert_eq!(
        error,
        format!(
            "snailbox: the id prefix {first_character} matches several Messages:\n\
             {earlier}\n{later}\n\
             give more characters of the id to pick one\n"
        )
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
        let before = shown_delivery(&home, &id, "bob");
        wait_for_the_next_second();

        mark(&home, verb, "bob", &[&id]);

        assert_eq!(
            shown_delivery(&home, &id, "bob"),
            before,
            "{verb} then {verb}"
        );
    }
}

#[test]
fn changing_the_state_moves_the_change_time_forward() {
    let home = TempFolder::new("mark-moves-time");
    let id = store_message(&home, "alice", &["bob"], "hi");
    let before = shown_delivery(&home, &id, "bob");
    wait_for_the_next_second();

    mark(&home, "read", "bob", &[&id]);

    let after = shown_delivery(&home, &id, "bob");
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
    let carol_before = shown_delivery(&home, &id, "carol");
    wait_for_the_next_second();

    mark(&home, "archive", "bob", &[&id]);

    assert_eq!(state(&home, &id, "bob"), "archived");
    assert_eq!(shown_delivery(&home, &id, "carol"), carol_before);
}

#[test]
fn a_missing_or_blank_as_is_refused_and_marks_nothing() {
    let home = TempFolder::new("mark-as-refused");
    let id = store_message(&home, "alice", &["bob"], "hi");

    for (verb, _) in VERBS_AND_STATES {
        let missing = refused_arguments(&home, &["inbox", verb, &id]);
        let blank = refused_arguments(&home, &["inbox", verb, "--as", "  ", &id]);

        assert_eq!(
            missing,
            format!(
                "error: the following required arguments were not provided:\n  --as <NAME>\n\n\
                 Usage: snailbox inbox {verb} --as <NAME> <ID>...\n\n\
                 For more information, try '--help'.\n"
            ),
            "stderr of {verb}"
        );
        assert_eq!(
            blank,
            "error: invalid value '  ' for '--as <NAME>': the name is blank; give a name\n\n\
             For more information, try '--help'.\n",
            "stderr of {verb}"
        );
    }
    assert_eq!(state(&home, &id, "bob"), "unread");
}

#[test]
fn no_id_is_refused_with_a_usage_error_and_marks_nothing() {
    let home = TempFolder::new("mark-no-id");
    let id = store_message(&home, "alice", &["bob"], "hi");

    for (verb, _) in VERBS_AND_STATES {
        let output = snailbox(home.path(), &["inbox", verb, "--as", "bob"]);

        assert_eq!(output.status.code(), Some(2), "inbox {verb} with no id");
        assert!(output.stdout.is_empty(), "stdout was {}", stdout(&output));
        assert_eq!(
            stderr(&output),
            format!(
                "error: the following required arguments were not provided:\n  <ID>...\n\n\
                 Usage: snailbox inbox {verb} --as <NAME> <ID>...\n\n\
                 For more information, try '--help'.\n"
            )
        );
    }
    assert_eq!(state(&home, &id, "bob"), "unread");
}

#[test]
fn an_empty_id_is_refused() {
    let home = TempFolder::new("mark-empty-id");
    let id = store_message(&home, "alice", &["bob"], "hi");

    let error = refused_arguments(&home, &["inbox", "read", "--as", "bob", &id, ""]);

    assert_eq!(
        error,
        "error: invalid value '' for '<ID>...': an id prefix cannot be empty\n\n\
         For more information, try '--help'.\n"
    );
    assert_eq!(state(&home, &id, "bob"), "unread");
}
