# snailbox
Snails in one place

## Usage

```sh
id=$(snailbox create --from alice --to bob --to carol --subject 'lunch?' --body 'Noon?')
snailbox show "$id"          # readable text, each Receiver's Delivery state
snailbox show "$id" --json   # JSON, each Receiver's Delivery state
snailbox create --from bob --to alice --subject 're: lunch?' --reply-to "${id:0:8}"
snailbox list                # one line per Message (at most 50), oldest stored first
snailbox list --to bob --from alice --json
snailbox list --after "${id:0:8}" --limit 20   # catch up from the last Message handled
snailbox list --thread "${id:0:8}"             # the Thread a Message belongs to, no side branches
```

`create` needs `--from` (there is no default Sender and no fallback to the operating-system
user or Git identity), at least one `--to` and `--subject`; without them, or with a blank
`--from`, `--to` or `--subject`, it refuses the arguments as clap refuses any argument
mistake: an `error:` line, the usage line and the `--help` hint on standard error, and exit
status 2. `list` refuses a blank `--from` or `--to` the same way, while a name that matches
nothing lists nothing and exits 0. A Message names each Receiver once: `create` given the same
`--to` name twice refuses it the same way, with an `error:` line naming the repeated name and
the `snailbox create` usage line, and stores nothing.
The body comes from at most one of `--body <text>`, `--body-file <path>` or `--stdin` (its
Body source), so long text needs no shell quoting:

```sh
git log -5 | snailbox create --from alice --to bob --subject 'recent work' --stdin
```

Giving two body sources is an error, and so is an empty `--body ''` (leave the body out
for none), which clap refuses while parsing the arguments, and a `--body-file` or `--stdin`
input that is empty or only whitespace, so an upstream command that failed before printing
anything cannot store a blank Message (one that failed after printing some text still gives
a body). Each is refused as an argument mistake, with the `snailbox create` usage line and
exit status 2. A body file or standard input that cannot be read is a failure instead: its
message follows `snailbox: `, with exit status 1. With no Body source the Message has no
body. Subject and body have no length cap of snailbox's own; the operating system limits
the total size of the command-line arguments, which caps `--subject` and `--body` but not
`--body-file` or `--stdin`.

Each Message has one Delivery for each of its Receivers, holding that Receiver's Delivery
state: `unread`, `read` or `archived` (handled, which counts as read). `create` makes every
Delivery `unread`, with the Message's creation time as the time its state last changed.
`show` prints each Receiver with its Delivery state and that time, and never changes either:
in text, one line per Receiver, the first after `To:` and each later one indented under it,
such as `bob (unread since 2026-11-28 09:00:00 +09:00)`; in JSON, `to` keeps the
Receivers' names and `deliveries` holds one object per Receiver, in the order given, with
`to`, `state` and `state_changed_at`. Both forms print the times as under Times. `list` prints
no Delivery state.

A Receiver lists their Inbox with `snailbox inbox list --as <name>`, which prints the Messages
with a Delivery for that name, oldest stored first, as `list` does and with the flags `list` has
except `--to`, since `--as` names the Receiver. Each text line ends with two more
tab-separated fields, the Delivery state and the time it last changed (under Times); each
`--json` element gains `state` and `state_changed_at`, inside the same object as
`list --json`. A repeatable `--state unread|read|archived` keeps the Deliveries in any of the
states named (every state when none is given), and clap refuses an unknown value while the
arguments are parsed, with exit status 2. `--state` narrows the matches before `--limit`
applies, so the left-out notice and its cursor count only Deliveries in those states. clap
refuses a missing or blank `--as` the same way, with exit status 2; a name with no Deliveries
lists nothing and exits 0.

```sh
snailbox inbox list --as bob --state unread           # what bob has not read
snailbox inbox list --as bob --state read --state unread --json
```

A Receiver marks their Deliveries with `snailbox inbox read`, `inbox archive` and `inbox unread`,
each taking one or more Message ids or unique prefixes and a required `--as <name>`:

```sh
snailbox inbox read --as bob "${id:0:8}"
snailbox inbox archive --as bob "${id:0:8}" "$other"
```

`--as` is a declared name that snailbox does not verify, as it does not verify a Sender (ADR
0002); clap refuses a missing or blank `--as`, no id at all, or an empty id, with exit status 2
and marks nothing. Any Delivery state moves to any other, so
`read` on an Archived Delivery un-archives it. Marking is all or nothing: every id is resolved,
and every Message checked for a Delivery to the `--as` name, before anything is written, so a
prefix that matches no Message or several (the errors of `show`), or a Message with no Delivery
for that name (an error naming both), exits non-zero and marks nothing. Marking is idempotent:
a Delivery already in the state asked for is left as it is, with its change time, and the
command exits 0. A Receiver's marking never touches another Receiver's Delivery. Success prints
nothing and exits 0.

`create` prints only the new Message's full id, a random UUID version 4. `--key <KEY>` gives
the creation an Idempotency key, any text that is not blank, so that a `create` can be run again
safely: run again with the same key and the same content (Sender, Receivers in the order given,
subject, body and `--reply-to` Message), it prints the id of the Message already stored and
stores nothing; with any other content it is refused with exit status 1 and stores nothing.
Without `--key`, `create` uses a random key, so each run stores a new Message. Several
`create`s run at once with one key store one Message and all print its id. The key is not the
Message's id: no other command takes it, and `show`, `list` and `inbox list` never print it.
clap refuses a blank `--key` with exit status 2 and stores nothing.

Against a server address (see `SNAILBOX_STORE` below), a `create` can end with no answer, or
with only `UNAVAILABLE` answers, or with an answer it cannot read, so that whether the Message
was stored is unknown. It then exits 1 and says so on standard error, and the message gives the
causes of the last attempt that ended, or of the retry limit's own timeout when none had ended
before it cut one short (such as a refused connection, a TLS error, an `UNAVAILABLE` status or a
timeout), or the decode error of an answer that arrived but could not be read, which is never
retried. Then comes the rerun: the same command again with `--key=<KEY>`, where `<KEY>` is the
key it used, the one given with `--key` or the random one. The rerun stores the Message at most
once. It spells `--key=<KEY>` with an equals sign because a key starting with `-` is otherwise
read as a flag, and a key a POSIX shell would not read literally is in single quotes. Apart from
the refusal of a key already used for other content, that hint is the only place `create` shows a
key. A command given a folder never ends this way.

```sh
snailbox create --from alice --to bob --subject 'deploy done' --key deploy-2026-11-30
```

`--reply-to` stores the Message as a Reply to the named Message, and `show` prints a Reply's
parent id (a `Parent:` line in text, `parent` in JSON, null when the Message is not a Reply).
`show` and `--reply-to` take a Message's id or any non-empty prefix of it, in either letter
case, that matches exactly one Message. They exit non-zero with an error on standard error when
the prefix is empty or no Message matches, or when several do, in which case the error lists
the matches and ends by saying to give more characters of the id. An error echoes the prefix in
the letter case it was typed. They never take a date or time: ids are random UUIDs, so a date
or time matches no Message, and the no-match error adds that the argument or flag takes a
Message id, not a date or time, and to run `snailbox list` to find one. The exception is an
all-digit value such as `20261126`, which is also a valid id prefix: it is read as one, and
matches a Message only when that Message's id happens to start with it. The commands run no
daemon of their own: `create`, `show`, `list` and `inbox` each reach the Store at its Store
location, opening the database file directly for a folder, or calling the server that keeps the
Store for an address (below).

`list` always returns Messages in sequence-number order, oldest first: the order this Store
stored them, which creation times never decide (ADR 0001). There is no sort flag. Each Message's
text line is tab-separated: the first eight characters of the id, the creation time (under Times),
the Sender, the Receivers joined by commas and the subject; a tab or line break inside
one of them prints as a space. A limit that left Messages out adds one last line with no tabs
(below). `--json` always prints one object, `{"messages": [...], "left_out": <count>,
"next": <flag and id, or null>}` (below). Each element of `messages` holds what the text line
does, with the full id: `id`, `created_at`, `from`, `to` and `subject`. It has
no `body` or `parent`; `show --json` has both. `--to <name>` keeps Messages with that name
among their Receivers, `--from <name>` keeps Messages from that Sender, and both together
keep only Messages satisfying both. An empty Store, or filters matching nothing, exit 0 and
print nothing in text form, or with `--json` an object whose `messages` is empty.

`--after <id>` and `--before <id>` are cursors: they keep the Messages this Store stored after
or before the named one, and together bound a range. They take a Message id or a unique
prefix, never a date or time, with the same errors as `show`: several-match, with its next
step of giving more characters, and no-match with its hint that the flag takes a Message id,
its next step and its all-digit exception.

`--upthread <id>`, `--downthread <id>` and `--thread <id>` follow Replies from the named
Message, which they always include: `--upthread` adds the chain of Messages it replies to, back
to one that is not a Reply; `--downthread` adds every Reply beneath it at any depth; `--thread`
adds both. Replies on other branches are left out of all three. They take a Message id or a
unique prefix, with the same errors as `--after` (several-match, with its next step of giving more
characters, and no-match with its hint that the flag takes a Message id, its next step and
its all-digit exception), keep
sequence-number order, and combine with every other filter; when given together they all
apply. So `--downthread <id> --after <last-seen-id>` returns only the new Replies beneath a
Message.

`--limit <n>` defaults to 50 and must be at least 1; `--limit 0` is refused. When more Messages
match than the limit, `--after` (alone or with `--before`) returns the first n after that
Message, `--before` alone returns the last n before it, and with neither `--after` nor
`--before`, the most recent n; either way they print oldest first. A limit that left Messages
out ends the text output with a line giving how many and the flag (`--after <id>` or
`--before <id>`, with a full id) that reads them; the flag replaces the same cursor in the
command (any `--before` for the older ones, any `--after` for the newer ones), whose other flags
stay. With `--json`, `left_out` is that count and `next` that flag and id; when nothing was left
out `left_out` is 0 and `next` is null, so the object has one shape either way. The cursors and
limit combine with `--to` and `--from`, which narrow the matches before the limit applies, as do
the thread filters.

A `SNAILBOX_STORE` value starting with `http://` or `https://` is the address of a server that
keeps the Store, and the command reaches it over gRPC, sending no credentials; an `https://`
address is reached over TLS, trusting only the webpki root certificates, so a server whose
certificate none of them signs (self-signed, or from a private CA) cannot be reached, and no
setting adds a CA. Any other value is a folder path, so `./https:/x` names a folder. When the
server answers with something the command can read, a command run against an address leaves
the working folder alone and prints what it prints against a folder; an answer it cannot read
fails the command (see below). When no answer arrives (any transport failure before the
server answers, such as a refused, reset or dropped connection or a failed TLS handshake, or an attempt
left unanswered for 10 seconds), or the answer is an `UNAVAILABLE` status, from the server or a
proxy or load balancer before it, as gRPC's retry design reads that code, the command sends the
call again. Before each attempt it waits a delay that starts at 100 ms and doubles up to 5
seconds, plus a random part of up to that delay again, for about 30 seconds in all, the time a
command given a folder waits for SQLite's write lock; an attempt or wait still running then is
cut short. If every attempt by then went unanswered or answered `UNAVAILABLE`, it exits 1 with
an error on standard error: `create` says its outcome is unknown and shows the `--key` rerun
(see `create` above), and every other command says it could not reach the Store. An answer that
arrives but cannot be decoded fails at once, with no retry: a `create` says its outcome is
unknown as above, and every other command prints the decode error alone after `snailbox: `
(`show` given an answer with no message prints `snailbox: the message field is missing`). A
`create` resends the same Idempotency key each time. Any other error the server answers with ends
the command at once, with no retry. No setting changes these times.
Only `SNAILBOX_STORE` can name an address; `XDG_DATA_HOME` and `HOME` only choose a folder.
With no address, the Store is kept in a SQLite database file in the folder `SNAILBOX_STORE`
names when it is set, else `$XDG_DATA_HOME/snailbox/` when that is set, else
`~/.local/share/snailbox/` when `HOME` is set and non-empty. An empty variable counts as unset,
so with `SNAILBOX_STORE`, `XDG_DATA_HOME` and `HOME` all unset or empty, the command fails with
`snailbox: cannot find the Store folder: SNAILBOX_STORE, XDG_DATA_HOME and HOME are unset`.
The rest of this paragraph is about a folder: `create`, `show`, `list` and `inbox` each create
a missing folder, readable and writable by its owner only; a folder that already exists keeps
its permissions. The database file `store.sqlite3`, when snailbox creates it, is readable and
writable by its owner only whatever the folder's permissions, so other users cannot read the
Messages even in a folder they can list; a database file that already exists keeps its permissions.

Several processes can run `create` against one Store at once: SQLite lets one write at a
time, and the others wait for it, up to 30 seconds each, before failing with "database is
locked". Every Message they store gets its own place in sequence-number order, so paging with
`--after` sees each one exactly once.

## Times

Every command that prints a time prints it the same way, and the two forms differ only in zone.
Text output shows a time in the machine's local time zone, as date, time to the second and UTC
offset, such as `2026-11-28 09:00:00 +09:00`. On Unix-like systems chrono's `Local` reads that
zone from the `TZ` environment variable and otherwise from the system setting, so setting `TZ`
changes the text output of those commands and nothing else in snailbox's output.
JSON output shows a time as RFC 3339 in UTC at whole seconds, such as `2026-11-28T00:00:00Z`,
whatever `TZ` is set to. Both forms carry whole seconds: snailbox stores whole seconds, and a
Store time edited by hand with a fraction loses it on output.

## Development

The repo is a Cargo workspace of seven crates under `crates/`: `snailbox` (the Message and
listing types, and the `Store` trait with its errors and Inbox handles), `snailbox-sqlite` (the
Store kept in a SQLite database file, implementing that trait, and its folder),
`snailbox-cli` (the command line, which reaches the Store only through the trait, and its
tests), `snailbox-store-tests` (the behaviour tests every Store passes, which a Store crate
takes in its `[dev-dependencies]` only and runs with `store_behaviour_tests!`),
`snailbox-proto` (the `snailbox.v1` gRPC contract of ADR 0003, its `.proto` under `proto/`,
the client and server code generated from it, and the hand-written conversions between
`snailbox`'s core types and the `snailbox.v1` messages and between its `StoreError` and a gRPC
status, which is why it depends on `snailbox`), `snailbox-tonic` (the RPC Store, which
implements the trait over the `snailbox.v1` client on tonic's transport, running every call on
the one tokio runtime the RPC Store owns, and sending a call again, with jittered exponential
backoff from `backon` for about 30 seconds, only while no answer or an `UNAVAILABLE` one
arrives; `create`, `show`, `list` and `inbox` all reach the server through it) and
`snailbox-tonic-scripted` (a `snailbox.v1` service for tests that answers with canned values,
drops connections, delays and answers `UNAVAILABLE` on cue, and records each request,
listening on `127.0.0.1`, which a crate takes in its `[dev-dependencies]` only).

`snailbox-proto`'s build script generates its client and server code from the `.proto` at
compile time, into Cargo's build folder rather than the repo, so building the workspace, or any
crate that depends on `snailbox-proto`, needs the Protocol Buffers compiler `protoc`: the one the
`PROTOC` variable names, or else the one on the `PATH`. Install it with `brew install protobuf`
on macOS or `apt install protobuf-compiler` on Debian and Ubuntu, or download a release from
<https://github.com/protocolbuffers/protobuf/releases> and point `PROTOC` at it; CI uses the
release `PROTOC_VERSION` names in `.github/workflows/check.yml`. A built `snailbox` binary needs
no `protoc` to run. `cargo build` builds the `snailbox` binary from `snailbox-cli`;
`snailbox --help` lists its commands.
`make check` runs the formatter check, the linter (warnings fail it) and the tests over every
crate, then the Markdown checks. The pre-commit check (`scripts/hooks/check-rust-fmt.sh`) is
chained from `.beads/hooks/pre-commit` outside the beads section, so it runs on every commit that
stages a `.rs` file. The GitHub workflow `.github/workflows/check.yml` runs the same command on
every pull request and every push to `main`. It uses the latest stable Rust toolchain while
`RUSTUP_TOOLCHAIN` in that file is `stable`; set it to a version to pin the toolchain.
