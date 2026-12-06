//! Where `create` takes a Message's body from: a `--body` text, a file or standard input. A file
//! or standard input is refused when blank; a `--body` arrives as a `Body`, which clap has already
//! refused when empty.
//!
//! This module holds one source. The command-line layer guarantees that at most one is given: it
//! states that to clap, which refuses a caller who names two.

use std::io::Read;
use std::path::PathBuf;

use snailbox::message::Body;

/// The advice every refusal of a blank body ends with.
const BLANK_ADVICE: &str = "pass --body for a short body or leave the body out for none";

/// Why a body source gave no body.
#[derive(Debug, thiserror::Error)]
pub enum BodySourceError {
    #[error("cannot read the body file {}", .path.display())]
    UnreadableFile {
        path: PathBuf,
        source: std::io::Error,
    },
    #[error("the body file {} is empty or blank; {}", .path.display(), BLANK_ADVICE)]
    BlankFile { path: PathBuf },
    #[error("cannot read the body from standard input")]
    UnreadableStdin(#[source] std::io::Error),
    #[error("standard input is empty or blank; {}", BLANK_ADVICE)]
    BlankStdin,
}

/// The one place a body comes from, when the caller names one.
pub enum BodySource {
    Text(Body),
    File(PathBuf),
    Stdin,
}

impl BodySource {
    /// The body this source gives. A file or standard input that is empty or holds only
    /// whitespace is an error, so an upstream command that failed before printing anything
    /// cannot leave a blank Message; one that failed after printing some text still gives that
    /// text as the body. A `--body` is taken as given; `Body` has already refused an empty one.
    pub fn read(self) -> Result<Body, BodySourceError> {
        match self {
            Self::Text(body) => Ok(body),
            Self::File(path) => match std::fs::read_to_string(&path) {
                Ok(text) => not_blank(&text, BodySourceError::BlankFile { path }),
                Err(source) => Err(BodySourceError::UnreadableFile { path, source }),
            },
            Self::Stdin => {
                let mut text = String::new();
                std::io::stdin()
                    .read_to_string(&mut text)
                    .map_err(BodySourceError::UnreadableStdin)?;
                not_blank(&text, BodySourceError::BlankStdin)
            }
        }
    }
}

fn not_blank(text: &str, refusal: BodySourceError) -> Result<Body, BodySourceError> {
    if text.trim().is_empty() {
        return Err(refusal);
    }
    Ok(text
        .parse()
        .expect("a text that is not blank is not empty, so it is a Body"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_body_file_of_only_whitespace_is_refused() {
        let file = std::env::temp_dir().join(format!("snailbox-blank-{}", std::process::id()));
        std::fs::write(&file, "\n \t\n").expect("the file is written");

        let error = BodySource::File(file.clone())
            .read()
            .expect_err("the body is blank");

        assert!(matches!(&error, BodySourceError::BlankFile { path } if *path == file));
        assert_eq!(
            error.to_string(),
            format!(
                "the body file {} is empty or blank; pass --body for a short body or leave the \
                 body out for none",
                file.display()
            )
        );
        let _ = std::fs::remove_file(file);
    }
}
