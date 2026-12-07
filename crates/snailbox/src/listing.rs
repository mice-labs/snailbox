//! The limit `list` and `inbox list` ask for, what they found, and the forms they print in: text
//! lines with a notice, and one JSON object.

use std::fmt::{self, Display};
use std::num::{NonZeroUsize, ParseIntError};

use serde::{Serialize, Serializer};

use crate::message::{ListedMessage, MessageId};

// Only the cursor flags are constants, because two outputs must name them alike: the left-out
// notice tells the reader to run them, and main's id hint names them in its error. Every other
// flag is named in one place and stays a literal there.
pub const AFTER_FLAG: &str = "--after";
pub const BEFORE_FLAG: &str = "--before";

/// The most Messages a `list` or `inbox list` returns: 50 unless the caller says otherwise, and never fewer
/// than 1; there is no unlimited listing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limit(NonZeroUsize);

impl Limit {
    const DEFAULT: NonZeroUsize = NonZeroUsize::new(50).expect("50 is not zero");

    pub fn count(self) -> usize {
        self.0.get()
    }
}

impl Default for Limit {
    fn default() -> Self {
        Self(Self::DEFAULT)
    }
}

impl std::fmt::Display for Limit {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

/// A text that is not a `Limit`.
#[derive(Debug, thiserror::Error)]
pub enum InvalidLimit {
    /// The reason is in the Display, not a `source`: clap prints only the Display of a value
    /// parser's error.
    #[error("the limit is not a number: {0}")]
    NotANumber(ParseIntError),
    #[error("the limit must be at least 1")]
    Zero,
}

impl std::str::FromStr for Limit {
    type Err = InvalidLimit;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let count: usize = text.parse().map_err(InvalidLimit::NotANumber)?;
        count.try_into()
    }
}

impl TryFrom<usize> for Limit {
    type Error = InvalidLimit;

    fn try_from(count: usize) -> Result<Self, Self::Error> {
        NonZeroUsize::new(count).map(Self).ok_or(InvalidLimit::Zero)
    }
}

/// One entry of a listing: a Message `list` found, or a Message with the Delivery `inbox list`
/// found for it. Its `Display` is its line of text output, without its line feed, and its
/// `Serialize` is one element of `messages` in JSON output. It lends the id of its Message through
/// `AsRef`.
pub trait ListEntry: Display + Serialize + AsRef<MessageId> {}

/// What a listing found: the entries returned, oldest first, and what the limit cut.
#[derive(Debug, PartialEq)]
pub struct Listing<E = ListedMessage> {
    pub entries: Vec<E>,
    /// `None` when the limit cut nothing.
    pub left_out: Option<LeftOut>,
}

/// The Messages a limit cut from a listing, and the cursor that continues from the ones kept.
#[derive(Debug, PartialEq)]
pub struct LeftOut {
    pub count: usize,
    pub cursor: Cursor,
}

/// Where the Messages a limit cut lie, named by the kept Message next to them.
#[derive(Debug, PartialEq)]
pub enum Cursor {
    /// They were stored before the first Message returned, whose id this is.
    Before(MessageId),
    /// They were stored after the last Message returned, whose id this is.
    After(MessageId),
}

impl Cursor {
    /// A `Before` cursor holding a clone of the id `kept` lends.
    pub fn before(kept: &impl AsRef<MessageId>) -> Self {
        Self::Before(kept.as_ref().clone())
    }

    /// An `After` cursor holding a clone of the id `kept` lends.
    pub fn after(kept: &impl AsRef<MessageId>) -> Self {
        Self::After(kept.as_ref().clone())
    }

    fn direction(&self) -> &'static str {
        match self {
            Cursor::Before(_) => "older",
            Cursor::After(_) => "newer",
        }
    }

    fn flag(&self) -> &'static str {
        match self {
            Cursor::Before(_) => BEFORE_FLAG,
            Cursor::After(_) => AFTER_FLAG,
        }
    }

    fn id(&self) -> &MessageId {
        match self {
            Cursor::Before(id) | Cursor::After(id) => id,
        }
    }
}

impl LeftOut {
    /// The flag and id that read the Messages a limit left out.
    fn next_args(&self) -> String {
        format!("{} {}", self.cursor.flag(), self.cursor.id())
    }

    /// The line text output ends with when a limit left Messages out.
    fn notice(&self) -> String {
        let direction = self.cursor.direction();
        let flag = self.cursor.flag();
        let count = self.count;
        let noun = if count == 1 { "Message" } else { "Messages" };
        format!(
            "{count} {direction} {noun} left out by the limit; read them with the same flags but {} in place of any {flag}",
            self.next_args(),
        )
    }
}

impl<E: ListEntry> Display for Listing<E> {
    /// Each entry's `Display`, each ending in a line feed, then the left-out notice as a last
    /// line when the limit cut Messages. An entry's times are in the machine's local time
    /// zone, which chrono reads from `TZ` or else the system setting.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for entry in &self.entries {
            writeln!(f, "{entry}")?;
        }
        if let Some(left_out) = &self.left_out {
            writeln!(f, "{}", left_out.notice())?;
        }
        Ok(())
    }
}

/// What `list --json` and `inbox list --json` print, whether or not the limit cut anything:
/// `left_out` (the count, 0 for none), `messages` (each entry's `Serialize`) and `next` (the
/// flag and id that read them, null for none). Fields are declared in alphabetical order, the
/// key order printed; snailbox-cli's tests/json_key_order.rs pins it.
#[derive(Serialize)]
struct ListingOutput<'a, E> {
    left_out: usize,
    messages: &'a [E],
    next: Option<String>,
}

// A projection, kept as `From` for the reason message.rs gives its output structs: the cursor
// survives only as the `next` text, which is what the JSON format defines.
impl<'a, E> From<&'a Listing<E>> for ListingOutput<'a, E> {
    fn from(listing: &'a Listing<E>) -> Self {
        Self {
            left_out: listing
                .left_out
                .as_ref()
                .map_or(0, |left_out| left_out.count),
            messages: &listing.entries,
            next: listing.left_out.as_ref().map(LeftOut::next_args),
        }
    }
}

impl<E: ListEntry> Serialize for Listing<E> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        ListingOutput::from(self).serialize(serializer)
    }
}

// These tests pin the page-size policy this module decides: Limit's default of 50 and its
// refusal of zero and of a non-number.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_default_limit_is_fifty() {
        assert_eq!(Limit::default().count(), 50);
    }

    #[test]
    fn a_limit_of_zero_is_refused() {
        let error = "0".parse::<Limit>().expect_err("0 is not a limit");

        assert_eq!(error.to_string(), "the limit must be at least 1");
    }

    #[test]
    fn a_limit_that_is_not_a_number_is_refused() {
        let error = "many".parse::<Limit>().expect_err("many is not a number");

        assert_eq!(
            error.to_string(),
            "the limit is not a number: invalid digit found in string"
        );
    }
}
