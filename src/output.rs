//! The form a command prints its result in, carried as a value: a `Format` builds a `Rendered`,
//! whose one `Display` writes the text or the JSON form of the value it borrows.

use std::fmt::{self, Display};

use serde::Serialize;

/// The form a command prints its result in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Text,
    Json,
}

/// The `--json` flag as the form it asks for.
impl From<bool> for Format {
    fn from(json: bool) -> Self {
        if json {
            Self::Json
        } else {
            Self::Text
        }
    }
}

impl Format {
    /// `value` as this form prints it, for `print!("{}", ...)`: the value's `Display` for
    /// `Text`, which ends its own lines; its `Serialize` as one line of JSON, ended by a line
    /// feed, for `Json`.
    pub fn render<'a, T>(self, value: &'a T) -> Rendered<'a, T> {
        Rendered {
            value,
            format: self,
        }
    }
}

/// A value borrowed together with the `Format` to print it in; `Format::render` builds it.
pub struct Rendered<'a, T> {
    value: &'a T,
    format: Format,
}

impl<T: Display + Serialize> Display for Rendered<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.format {
            Format::Text => self.value.fmt(f),
            Format::Json => {
                // `fmt::Error` carries no message, so a failure is not passed on as one: the
                // printed models are string-keyed objects of strings, numbers, lists and
                // nulls, which always serialize.
                let text = serde_json::to_string(self.value).expect(
                    "the printed models are string-keyed objects of strings, numbers, lists and nulls, which serialize",
                );
                writeln!(f, "{text}")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Serialize)]
    struct Sample {
        id: &'static str,
    }

    impl Display for Sample {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            writeln!(f, "sample {}", self.id)
        }
    }

    #[test]
    fn text_writes_the_values_display() {
        let sample = Sample { id: "a1" };

        assert_eq!(Format::Text.render(&sample).to_string(), "sample a1\n");
    }

    #[test]
    fn json_writes_the_values_json_on_one_line() {
        let sample = Sample { id: "a1" };

        assert_eq!(
            Format::Json.render(&sample).to_string(),
            "{\"id\":\"a1\"}\n"
        );
    }

    #[test]
    fn the_json_flag_names_the_json_form() {
        assert_eq!(Format::from(true), Format::Json);
        assert_eq!(Format::from(false), Format::Text);
    }
}
