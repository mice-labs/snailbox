mod body_source;
mod output;
mod store_location;

use std::fmt::Display;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::builder::{BoolValueParser, TypedValueParser};
use clap::error::ErrorKind;
use clap::{ArgAction, Args, CommandFactory, Parser, Subcommand};
use snailbox::idempotency_key::IdempotencyKey;
use snailbox::listing::{Limit, AFTER_FLAG, BEFORE_FLAG};
use snailbox::message::{
    Body, DeliveryState, IdPrefix, InvalidValue, Name, NewMessage, Receivers, Subject,
};
use snailbox::store::{IdArgument, ListFilter, Store, StoreError};
use snailbox_sqlite::{SqliteStore, SqliteStoreError};

use body_source::{BodySource, BodySourceError};
use output::Format;
use snailbox_tonic::{OpenError, RpcStore};
use store_location::{StoreLocation, StoreLocationError};

// The package is snailbox-cli, so clap's default name, taken from the package, would print
// snailbox-cli in usage lines and --version; the binary is snailbox.
#[derive(Parser)]
#[command(
    name = "snailbox",
    version,
    about = "A Store of Messages between Senders and Receivers"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

/// The flags that each name where a Message's body comes from. clap refuses a caller who gives
/// more than one, in its own wording, so a `BodyArgs` names at most one source.
#[derive(Args)]
#[group(multiple = false)]
struct BodyArgs {
    /// The Message's body as text, which must not be empty (omit it for no body)
    #[arg(long)]
    body: Option<Body>,
    /// Take the body from this file, which must not be empty
    #[arg(long)]
    body_file: Option<PathBuf>,
    /// Take the body from standard input, which must not be empty
    #[arg(long)]
    stdin: bool,
}

impl From<BodyArgs> for Option<BodySource> {
    fn from(args: BodyArgs) -> Self {
        args.body
            .map(BodySource::Text)
            .or(args.body_file.map(BodySource::File))
            .or(args.stdin.then_some(BodySource::Stdin))
    }
}

// A `//` comment, not `///`: clap would use a doc comment here as the about text of every
// command that flattens this struct.
#[derive(Args)]
struct ListingArgs {
    /// Only Messages from this Sender
    #[arg(long)]
    from: Option<Name>,
    /// Only Messages stored after this one, named by its Message id or a unique prefix of it
    /// (not a date or time)
    #[arg(long, value_name = "ID")]
    after: Option<IdPrefix>,
    /// Only Messages stored before this one, named by its Message id or a unique prefix of it
    /// (not a date or time)
    #[arg(long, value_name = "ID")]
    before: Option<IdPrefix>,
    /// Only this Message, named by its Message id or a unique prefix of it (not a date or
    /// time), and the chain of Messages it replies to, back to one that is not a Reply
    #[arg(long, value_name = "ID")]
    upthread: Option<IdPrefix>,
    /// Only this Message, named by its Message id or a unique prefix of it (not a date or
    /// time), and every Reply beneath it at any depth
    #[arg(long, value_name = "ID")]
    downthread: Option<IdPrefix>,
    /// Only this Message, named by its Message id or a unique prefix of it (not a date or
    /// time), with everything upthread and downthread of it; Replies on other branches are
    /// left out
    #[arg(long, value_name = "ID")]
    thread: Option<IdPrefix>,
    /// Return at most this many Messages, at least 1: the first n after --after, else the
    /// last n before --before (alone), else the most recent n
    #[arg(long, value_name = "N", default_value_t)]
    limit: Limit,
}

/// Reads the `--json` flag as the `Format` it asks for, so the flag becomes a `Format` where clap
/// reads the arguments.
fn json_flag() -> impl TypedValueParser<Value = Format> {
    BoolValueParser::new().map(Format::from_json_flag)
}

impl ListingArgs {
    /// The filter the flags name; `--json` is not part of it.
    fn into_filter(self) -> ListFilter {
        ListFilter {
            from: self.from,
            after: self.after,
            before: self.before,
            upthread: self.upthread,
            downthread: self.downthread,
            thread: self.thread,
            limit: self.limit,
        }
    }
}

#[derive(Subcommand)]
enum Command {
    /// Store a Message and print its id
    Create {
        /// The Sender's name
        #[arg(long)]
        from: Name,
        /// A Receiver's name; repeat for each Receiver, naming each once
        #[arg(long, required = true)]
        to: Vec<Name>,
        /// The Message's subject
        #[arg(long)]
        subject: Subject,
        #[command(flatten)]
        body_source: BodyArgs,
        /// Store the Message as a Reply to this Message, named by its Message id or a unique
        /// prefix of it (not a date or time)
        #[arg(long, value_name = "ID")]
        reply_to: Option<IdPrefix>,
        /// An Idempotency key for this creation, so that it can be run again safely: run with
        /// the same key and content, create prints the id of the Message already stored and
        /// stores nothing; with other content it is refused. A random key is used when none is
        /// given. The key is never shown with the Message
        #[arg(long, value_name = "KEY")]
        key: Option<IdempotencyKey>,
    },
    /// List Messages in sequence-number order, oldest first
    ///
    /// Messages always come in sequence-number order, oldest first: the order this Store stored
    /// them in, never decided by their creation times. There is no sort flag.
    List {
        /// Only Messages with this name among their Receivers
        #[arg(long)]
        to: Option<Name>,
        #[command(flatten)]
        selection: ListingArgs,
        /// Print one JSON object: `messages` (each with id, creation time, Sender, Receivers
        /// and subject, as in the text; no body or parent, which `show --json` has),
        /// `left_out` (how many the limit left out, 0 for none) and `next` (the flag and id
        /// that read them, null when none were left out)
        #[arg(long = "json", action = ArgAction::SetTrue, value_parser = json_flag())]
        format: Format,
    },
    /// Print one Message in full
    Show {
        /// The Message's id, or a prefix of it matching only that Message (not a date or time)
        #[arg(value_name = "ID")]
        prefix: IdPrefix,
        /// Print the Message as JSON
        #[arg(long = "json", action = ArgAction::SetTrue, value_parser = json_flag())]
        format: Format,
    },
    /// List a Receiver's Inbox, or mark its Deliveries
    Inbox {
        #[command(subcommand)]
        command: InboxCommand,
    },
}

// A `//` comment, not `///`, for the reason `ListingArgs` gives.
#[derive(Args)]
#[command(after_help = "Marking a Delivery with the state it has changes nothing.")]
struct MarkArgs {
    /// The Receiver whose Deliveries are marked: a declared name, which snailbox does not
    /// verify, as it does not verify a Sender
    #[arg(long = "as", value_name = "NAME")]
    receiver: Name,
    /// The Messages to mark, each named by its Message id or a unique prefix of it (not a date
    /// or time); if any names no Delivery for the Receiver, none is marked
    #[arg(value_name = "ID", required = true)]
    prefixes: Vec<IdPrefix>,
}

impl MarkArgs {
    /// The prepared command that marks these Deliveries with `state`, which `inbox read`,
    /// `inbox archive` and `inbox unread` each fix; clap has already checked every argument, so nothing can fail.
    fn into_prepared(self, state: DeliveryState) -> PreparedCommand {
        PreparedCommand::Mark {
            receiver: self.receiver,
            state,
            prefixes: self.prefixes,
        }
    }
}

#[derive(Subcommand)]
enum InboxCommand {
    /// List a Receiver's Inbox in sequence-number order, oldest first
    ///
    /// Lists the Messages with a Delivery for the Receiver, each line ending with the Delivery
    /// state and the time it last changed. `--state` narrows the Deliveries before the limit
    /// applies.
    List {
        /// The Receiver whose Inbox is listed: a declared name, which snailbox does not
        /// verify, as it does not verify a Sender
        #[arg(long = "as", value_name = "NAME")]
        receiver: Name,
        /// Only Deliveries in this state (unread, read or archived); repeat to allow several
        #[arg(long, value_name = "STATE")]
        state: Vec<DeliveryState>,
        #[command(flatten)]
        selection: ListingArgs,
        /// Print one JSON object: `messages` (each with id, creation time, Sender, Receivers
        /// and subject, as in the text, and also state and state_changed_at; no body or parent,
        /// which `show --json` has), `left_out` (how many the limit left out, 0 for none) and
        /// `next` (the flag and id that read them, null when none were left out)
        #[arg(long = "json", action = ArgAction::SetTrue, value_parser = json_flag())]
        format: Format,
    },
    /// Mark Deliveries Read
    Read(MarkArgs),
    /// Mark Deliveries Archived
    Archive(MarkArgs),
    /// Mark Deliveries Unread
    Unread(MarkArgs),
}

/// How a command failed, which decides what `main` prints and the exit status.
enum CliError {
    /// An argument mistake found after parsing: clap prints it with the usage line and exits 2,
    /// as for the mistakes it finds itself.
    Usage(clap::Error),
    /// Anything else: printed after `snailbox: `, exit status 1.
    Failure(anyhow::Error),
}

/// A Store failure, its no-match error given the hint that the argument or flag takes a Message
/// id, and where to find one. A date or time of any format reaches that error unless its
/// characters are the start of a stored id (an all-digit value such as 20261126 is a valid hex
/// prefix, and ids are random UUIDs, ADR 0001). A Store that could not be reached, read or written
/// is printed as its cause alone. The RPC Store makes that cause of a final status with no readable
/// details, such as INTERNAL, which is printed as the bare gRPC status and names no Store beyond
/// whatever message the server put in the status, which is printed as-is, so for that status the
/// output does not say what of the Store failed. Every other Store failure is printed as itself.
impl From<StoreError> for CliError {
    fn from(error: StoreError) -> Self {
        match error {
            StoreError::Unavailable { cause } => Self::Failure(anyhow::Error::from_boxed(cause)),
            ref no_message @ StoreError::NoMessage { argument, .. } => {
                let named = match argument {
                    IdArgument::After => AFTER_FLAG,
                    IdArgument::Before => BEFORE_FLAG,
                    IdArgument::Upthread => "--upthread",
                    IdArgument::Downthread => "--downthread",
                    IdArgument::Thread => "--thread",
                    IdArgument::Show => "show's ID argument",
                    IdArgument::Mark => "an ID argument of inbox read, archive and unread",
                    IdArgument::ReplyTo => "--reply-to",
                };
                Self::Failure(anyhow::anyhow!(
                    "{no_message}; {named} takes a Message id (or a unique prefix of one), not \
                     a date or time; run `snailbox list` to find one"
                ))
            }
            other => Self::Failure(other.into()),
        }
    }
}

/// The Store location could not be chosen: printed after `snailbox: `, exit status 1.
impl From<StoreLocationError> for CliError {
    fn from(error: StoreLocationError) -> Self {
        Self::Failure(error.into())
    }
}

/// The SQLite Store could not be opened: printed after `snailbox: `, exit status 1.
impl From<SqliteStoreError> for CliError {
    fn from(error: SqliteStoreError) -> Self {
        Self::Failure(error.into())
    }
}

/// The RPC Store could not be made: printed after `snailbox: `, exit status 1.
impl From<OpenError> for CliError {
    fn from(error: OpenError) -> Self {
        Self::Failure(error.into())
    }
}

/// A body source that gave no body. A blank file or standard input is reported as clap reports
/// an empty `--body`, on the `snailbox create` usage line with exit status 2; one that could
/// not be read is printed after `snailbox: `, exit status 1.
impl From<BodySourceError> for CliError {
    fn from(error: BodySourceError) -> Self {
        match error {
            blank @ (BodySourceError::BlankFile { .. } | BodySourceError::BlankStdin) => {
                Self::usage("create", blank)
            }
            unreadable => Self::Failure(unreadable.into()),
        }
    }
}

/// Characters a POSIX shell reads literally in a word, so a key made of them needs no quotes.
fn is_shell_literal(c: char) -> bool {
    c.is_ascii_alphanumeric() || "._:/@%+=-".contains(c)
}

/// `key` as one word of a POSIX `sh` command line: as it is when such a shell reads it
/// literally, else in single quotes. Other shells (fish, cmd.exe, PowerShell) quote differently.
fn shell_word(key: &IdempotencyKey) -> String {
    let key = key.to_string();
    if key.chars().all(is_shell_literal) {
        key
    } else {
        format!("'{}'", key.replace('\'', r"'\''"))
    }
}

impl CliError {
    /// A `create` that ended with no answer, with only `UNAVAILABLE` ones, or with an answer that
    /// could not be decoded: says the outcome is unknown and shows `key`, the one the command
    /// used, in the rerun that stores the Message at most once. Only this hint and the refusal of
    /// a key reused for other content (`StoreError::KeyUsedForOtherContent`) print a key. The
    /// rerun spells `--key=<KEY>`, because clap takes a key starting with `-` as a flag when it
    /// follows `--key` after a space. `cause` is the failure the Store's
    /// `StoreError::OutcomeUnknown` carries; that error's own text and every cause down its
    /// source chain open the message, formatted through anyhow's `{:#}` as the other failures are.
    /// Against a server address the chain includes how the last attempt that ended failed (a
    /// refused connection, TLS error, `UNAVAILABLE` status or timeout), or the retry limit's own
    /// timeout when none had ended, or the decode error of an answer that arrived but could not be
    /// read; another Store gives its own cause.
    fn outcome_unknown(
        key: &IdempotencyKey,
        cause: Box<dyn std::error::Error + Send + Sync>,
    ) -> Self {
        let chain = format!(
            "{:#}",
            anyhow::Error::new(StoreError::OutcomeUnknown { cause })
        );
        Self::Failure(anyhow::anyhow!(
            "{chain}; run the same command again with --key={} to store it at most once",
            shell_word(key)
        ))
    }

    /// `message` as clap reports an argument mistake of `subcommand`, a direct subcommand of
    /// `snailbox`, on that subcommand's usage line.
    fn usage(subcommand: &str, message: impl Display) -> Self {
        let mut cli = Cli::command();
        // Only the root's build gives each subcommand its `snailbox create` usage name; an
        // unbuilt subcommand's `error` would print a usage line without the binary name.
        cli.build();
        Self::Usage(
            cli.find_subcommand_mut(subcommand)
                .expect("the subcommand is defined")
                .error(ErrorKind::ValueValidation, message),
        )
    }
}

/// A value refused after parsing, reported as clap reports the argument mistakes it finds: an
/// `error:` line, a usage line and the `--help` hint, exit status 2. A repeated `--to` names the
/// flag on the `snailbox create` usage line; clap hands a value parser one `--to` value at a
/// time, so a repeat can only be found after parsing. clap's value parsers refuse the other
/// values themselves, so no command reaches this with one today; it would be reported with its
/// own message on the `snailbox` usage line.
impl From<InvalidValue> for CliError {
    fn from(error: InvalidValue) -> Self {
        match error {
            InvalidValue::RepeatedReceiver(repeated) => Self::usage(
                "create",
                format!("--to names {repeated} more than once; give each Receiver once"),
            ),
            other => Self::Usage(Cli::command().error(ErrorKind::ValueValidation, other)),
        }
    }
}

fn main() -> ExitCode {
    match run(Cli::parse().command) {
        Ok(()) => ExitCode::SUCCESS,
        Err(CliError::Usage(error)) => error.exit(),
        Err(CliError::Failure(error)) => {
            eprintln!("snailbox: {error:#}");
            ExitCode::FAILURE
        }
    }
}

/// A command `prepare` has readied: its arguments all checked, its body read, its filter built
/// and, for `create`, its Idempotency key picked, so what is left to do needs only the Store.
enum PreparedCommand {
    Create {
        key: IdempotencyKey,
        message: NewMessage,
    },
    List {
        to: Option<Name>,
        filter: ListFilter,
        format: Format,
    },
    Show {
        prefix: IdPrefix,
        format: Format,
    },
    InboxList {
        receiver: Name,
        states: Vec<DeliveryState>,
        filter: ListFilter,
        format: Format,
    },
    Mark {
        receiver: Name,
        state: DeliveryState,
        prefixes: Vec<IdPrefix>,
    },
}

/// Runs `command` in three steps: `prepare` readies it, then the Store at the Store location is
/// opened (the SQLite Store for a folder, the RPC Store for an address), then `execute` runs the
/// prepared command on it. A usage error or an unreadable body stops `run` before the Store is
/// opened, so it creates no Store folder or file.
fn run(command: Command) -> Result<(), CliError> {
    let prepared = prepare(command)?;
    match store_location::store_location()? {
        StoreLocation::Folder(folder) => execute(prepared, &mut SqliteStore::open(&folder)?),
        StoreLocation::Address(address) => execute(prepared, &mut RpcStore::new(&address)?),
    }
}

/// Readies `command` for `execute` without the Store: checks its Receivers, reads its body
/// (from a file or standard input where it names one), builds its filter and, for `create`,
/// picks its Idempotency key (the `--key` given, else a new random one).
fn prepare(command: Command) -> Result<PreparedCommand, CliError> {
    Ok(match command {
        Command::Create {
            from,
            to,
            subject,
            body_source,
            reply_to,
            key,
        } => {
            let receivers = Receivers::try_from(to)?;
            let body = Option::<BodySource>::from(body_source)
                .map(BodySource::read)
                .transpose()?;
            PreparedCommand::Create {
                key: key.unwrap_or_else(IdempotencyKey::random),
                message: NewMessage {
                    sender: from,
                    receivers,
                    subject,
                    body,
                    reply_to,
                },
            }
        }
        Command::List {
            to,
            selection,
            format,
        } => PreparedCommand::List {
            to,
            filter: selection.into_filter(),
            format,
        },
        Command::Show { prefix, format } => PreparedCommand::Show { prefix, format },
        Command::Inbox { command } => match command {
            InboxCommand::List {
                receiver,
                state,
                selection,
                format,
            } => PreparedCommand::InboxList {
                receiver,
                states: state,
                filter: selection.into_filter(),
                format,
            },
            InboxCommand::Read(args) => args.into_prepared(DeliveryState::Read),
            InboxCommand::Archive(args) => args.into_prepared(DeliveryState::Archived),
            InboxCommand::Unread(args) => args.into_prepared(DeliveryState::Unread),
        },
    })
}

/// Runs a `command` that `prepare` readied on the opened `store` and prints what it returns.
fn execute<S: Store>(command: PreparedCommand, store: &mut S) -> Result<(), CliError> {
    match command {
        PreparedCommand::Create { key, message } => match store.create(&key, &message) {
            Ok(id) => println!("{id}"),
            Err(StoreError::OutcomeUnknown { cause }) => {
                return Err(CliError::outcome_unknown(&key, cause))
            }
            Err(other) => return Err(other.into()),
        },
        PreparedCommand::List { to, filter, format } => {
            print!("{}", format.render(&store.list(to.as_ref(), &filter)?));
        }
        PreparedCommand::Show { prefix, format } => {
            print!("{}", format.render(&store.show(&prefix)?));
        }
        PreparedCommand::InboxList {
            receiver,
            states,
            filter,
            format,
        } => {
            let listing = store.inbox(&receiver).list(&states, &filter)?;
            print!("{}", format.render(&listing));
        }
        PreparedCommand::Mark {
            receiver,
            state,
            prefixes,
        } => store.inbox_mut(&receiver).mark(state, &prefixes)?,
    }
    Ok(())
}

#[cfg(test)]
mod command_logic_tests;
#[cfg(test)]
mod fake_store;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_refused_after_parsing_is_a_usage_error_with_its_own_message() {
        let CliError::Usage(error) = CliError::from(InvalidValue::BlankName) else {
            panic!("a refused value is a usage error");
        };

        assert_eq!(error.exit_code(), 2);
        assert_eq!(
            error.render().to_string(),
            "error: the name is blank; give a name\n\nUsage: snailbox <COMMAND>\n\n\
             For more information, try '--help'.\n"
        );
    }

    #[test]
    fn no_body_flag_means_no_body_source() {
        let args = BodyArgs {
            body: None,
            body_file: None,
            stdin: false,
        };

        assert!(Option::<BodySource>::from(args).is_none());
    }

    #[test]
    fn the_body_flag_names_a_text_source() {
        let text = BodyArgs {
            body: Some("hi".parse().expect("the body is not empty")),
            body_file: None,
            stdin: false,
        };

        let source = Option::<BodySource>::from(text).expect("the --body flag names a source");

        assert!(matches!(source, BodySource::Text(_)));
        assert_eq!(source.read().expect("a text source reads").as_str(), "hi");
    }

    #[test]
    fn the_body_file_flag_names_a_file_source() {
        let file = BodyArgs {
            body: None,
            body_file: Some("f.txt".into()),
            stdin: false,
        };

        assert!(
            matches!(Option::<BodySource>::from(file), Some(BodySource::File(p)) if p.ends_with("f.txt"))
        );
    }

    #[test]
    fn the_stdin_flag_names_a_stdin_source() {
        let stdin = BodyArgs {
            body: None,
            body_file: None,
            stdin: true,
        };

        assert!(matches!(
            Option::<BodySource>::from(stdin),
            Some(BodySource::Stdin)
        ));
    }
}
