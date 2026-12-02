//! The Idempotency key a Message is created with, so that a creation can be repeated without
//! storing the Message twice (ADR 0003). It is not the Message's id and is never shown with the
//! Message.

use std::fmt;

use uuid::Uuid;

/// A text that is not an Idempotency key.
#[derive(Debug, thiserror::Error)]
#[error("the Idempotency key is blank; give a key or leave --key out")]
pub struct BlankKey;

/// An Idempotency key: any text holding something other than whitespace, kept and compared
/// exactly as given.
#[derive(Clone, Debug, PartialEq)]
pub struct IdempotencyKey(String);

impl IdempotencyKey {
    /// A new key, a random UUID version 4, for a creation given none.
    pub fn random() -> Self {
        Self(Uuid::new_v4().to_string())
    }
}

impl fmt::Display for IdempotencyKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::str::FromStr for IdempotencyKey {
    type Err = BlankKey;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        if text.trim().is_empty() {
            return Err(BlankKey);
        }
        Ok(Self(text.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blank_key_is_refused() {
        for blank in ["", " ", "\t"] {
            let error = blank
                .parse::<IdempotencyKey>()
                .expect_err("a blank key is refused");

            assert_eq!(
                error.to_string(),
                "the Idempotency key is blank; give a key or leave --key out",
                "for {blank:?}"
            );
        }
    }

    #[test]
    fn a_key_is_kept_as_given() {
        let key: IdempotencyKey = " Retry-1 ".parse().expect("the key is not blank");

        assert_eq!(key.to_string(), " Retry-1 ");
    }

    #[test]
    fn two_random_keys_differ() {
        assert_ne!(
            IdempotencyKey::random().to_string(),
            IdempotencyKey::random().to_string()
        );
    }
}
