//! A Store written by hand for the command-logic tests, which open no SQLite database. It keeps
//! no Message: every id prefix names none, a listing is empty and `create` hands back a new id
//! whatever its Idempotency key, except in `unreachable`, where every operation fails as a Store
//! that cannot be reached does, and in `outcome_unknown_on_create`, where `create` ends without
//! an answer. It records the key of each `create` it receives in `created_with`.

use snailbox::idempotency_key::IdempotencyKey;
use snailbox::listing::Listing;
use snailbox::message::{
    DeliveryState, IdPrefix, InboxEntry, ListedMessage, MessageId, Name, NewMessage, ShownMessage,
};
use snailbox::store::{IdArgument, ListFilter, Store, StoreError};

type Result<T> = std::result::Result<T, StoreError>;

/// How the fake Store answers.
enum Mode {
    Reachable,
    Unreachable,
    OutcomeUnknownOnCreate,
}

pub struct FakeStore {
    mode: Mode,
    /// The Idempotency key of each `create` the Store received, in order.
    pub created_with: Vec<IdempotencyKey>,
}

impl FakeStore {
    /// A Store holding no Message.
    pub fn empty() -> Self {
        Self {
            mode: Mode::Reachable,
            created_with: Vec::new(),
        }
    }

    /// A Store that fails every operation as one that could not be reached.
    pub fn unreachable() -> Self {
        Self {
            mode: Mode::Unreachable,
            ..Self::empty()
        }
    }

    /// A Store whose `create` ends without an answer, so its outcome is unknown; every other
    /// operation behaves as in `empty`.
    pub fn outcome_unknown_on_create() -> Self {
        Self {
            mode: Mode::OutcomeUnknownOnCreate,
            ..Self::empty()
        }
    }

    fn check_reachable(&self) -> Result<()> {
        match self.mode {
            Mode::Unreachable => Err(StoreError::Unavailable {
                cause: "the fake Store is unreachable".into(),
            }),
            Mode::Reachable | Mode::OutcomeUnknownOnCreate => Ok(()),
        }
    }
}

fn no_message(argument: IdArgument, prefix: &IdPrefix) -> StoreError {
    StoreError::NoMessage {
        argument,
        prefix: prefix.clone(),
    }
}

impl Store for FakeStore {
    fn create(&mut self, key: &IdempotencyKey, new: &NewMessage) -> Result<MessageId> {
        self.check_reachable()?;
        self.created_with.push(key.clone());
        if matches!(self.mode, Mode::OutcomeUnknownOnCreate) {
            return Err(StoreError::OutcomeUnknown {
                cause: "the fake Store gave no answer".into(),
            });
        }
        match &new.reply_to {
            Some(prefix) => Err(no_message(IdArgument::ReplyTo, prefix)),
            None => Ok(MessageId::random()),
        }
    }

    fn show(&self, prefix: &IdPrefix) -> Result<ShownMessage> {
        self.check_reachable()?;
        Err(no_message(IdArgument::Show, prefix))
    }

    fn list(&self, _to: Option<&Name>, filter: &ListFilter) -> Result<Listing<ListedMessage>> {
        self.check_reachable()?;
        refuse_filter_prefix(filter)?;
        Ok(Listing {
            entries: Vec::new(),
            left_out: None,
        })
    }

    fn inbox_list(
        &self,
        _receiver: &Name,
        _states: &[DeliveryState],
        filter: &ListFilter,
    ) -> Result<Listing<InboxEntry>> {
        self.check_reachable()?;
        refuse_filter_prefix(filter)?;
        Ok(Listing {
            entries: Vec::new(),
            left_out: None,
        })
    }

    fn inbox_mark(
        &mut self,
        _receiver: &Name,
        _state: DeliveryState,
        prefixes: &[IdPrefix],
    ) -> Result<()> {
        self.check_reachable()?;
        match prefixes.first() {
            Some(prefix) => Err(no_message(IdArgument::Mark, prefix)),
            None => Ok(()),
        }
    }
}

/// Fails on the first prefix `filter` gives, as a Store with no Message does.
fn refuse_filter_prefix(filter: &ListFilter) -> Result<()> {
    let given = [
        (&filter.after, IdArgument::After),
        (&filter.before, IdArgument::Before),
        (&filter.upthread, IdArgument::Upthread),
        (&filter.downthread, IdArgument::Downthread),
        (&filter.thread, IdArgument::Thread),
    ];
    match given
        .into_iter()
        .find_map(|(prefix, argument)| prefix.as_ref().map(|prefix| no_message(argument, prefix)))
    {
        Some(error) => Err(error),
        None => Ok(()),
    }
}
