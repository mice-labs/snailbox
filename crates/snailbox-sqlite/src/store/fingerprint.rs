//! A new Message's content fingerprint, which the messages row keeps so that a `create` repeated
//! under a kept Idempotency key is decided by comparing one column. It is the SHA-256 of the
//! content as a JSON array: Sender, Receivers in the order given, subject, body and full parent
//! id, in that order. Each field serialises as a string, as `null` for an absent body or parent,
//! or (Receivers) as a list of strings. The array has a fixed length and fixed positions, so two
//! different contents never share a canonical form: an absent body or parent is `null`, and
//! neither has an empty value to confuse with it (a `Body` is never empty and a parent is a
//! Message id). The digest is computed here because SQLite has no hash function.

use rusqlite::types::{ToSql, ToSqlOutput, ValueRef};
use serde::Serialize;
use sha2::{Digest, Sha256};
use snailbox::message::{Body, MessageId, Name, NewMessage, Receivers, Subject};

/// The SHA-256 of a new Message's content in its canonical form, bound as a 32-byte BLOB.
pub(super) struct Fingerprint([u8; 32]);

/// The content a fingerprint covers, serialised as a JSON array of its fields in the order the
/// module header gives.
#[derive(Serialize)]
struct Content<'a>(
    &'a Name,
    &'a Receivers,
    &'a Subject,
    Option<&'a str>,
    Option<&'a MessageId>,
);

impl Fingerprint {
    /// The fingerprint of `new` replying to the Message `parent`, its reply-to prefix resolved.
    pub(super) fn of(new: &NewMessage, parent: Option<&MessageId>) -> Self {
        let canonical = serde_json::to_vec(&Content(
            &new.sender,
            &new.receivers,
            &new.subject,
            new.body.as_ref().map(Body::as_str),
            parent,
        ))
        .expect("a Message's content is strings, which serde_json always writes");
        Self(Sha256::digest(canonical).into())
    }
}

impl ToSql for Fingerprint {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::Borrowed(ValueRef::Blob(&self.0)))
    }
}

// These tests pin the fingerprint's canonical form: its digest for a known content, and that
// contents a retry must tell apart give different fingerprints.
#[cfg(test)]
mod tests {
    use snailbox::message::{MessageId, Name, NewMessage};

    use super::*;

    fn name(text: &str) -> Name {
        Name::try_from(text.to_owned()).expect("a valid name")
    }

    fn lunch(receivers: &[&str], body: Option<&str>) -> NewMessage {
        lunch_about("lunch", receivers, body)
    }

    fn lunch_about(subject: &str, receivers: &[&str], body: Option<&str>) -> NewMessage {
        NewMessage {
            sender: name("alice"),
            receivers: receivers
                .iter()
                .map(|receiver| name(receiver))
                .collect::<Vec<_>>()
                .try_into()
                .expect("each Receiver is named once"),
            subject: subject.parse().expect("the subject is not blank"),
            body: body.map(|body| body.parse().expect("the body is not empty")),
            reply_to: None,
        }
    }

    fn hex(Fingerprint(digest): &Fingerprint) -> String {
        digest.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn the_fingerprint_is_the_sha256_of_the_content_as_a_json_array() {
        let parent: MessageId = "11111111-1111-4111-8111-111111111111"
            .parse()
            .expect("a Message id");

        let fingerprint = Fingerprint::of(&lunch(&["bob", "carol"], Some("noon?")), Some(&parent));

        // shasum -a 256 of ["alice",["bob","carol"],"lunch","noon?",
        // "11111111-1111-4111-8111-111111111111"]
        assert_eq!(
            hex(&fingerprint),
            "82bf7d981d16aa5cfd913f4823870b05dc061180b89101d8a456297eb1be28e2"
        );
    }

    // The command line's `create_key` test searches every read for this digest (in hex and as
    // base64) to show the fingerprint is never printed; this test fails when the canonical form
    // changes, so that the digest it searches for is changed with it.
    #[test]
    fn the_fingerprint_of_the_command_line_key_tests_content_is_pinned() {
        let fingerprint = Fingerprint::of(&lunch_about("lunch?", &["bob"], Some("noon?")), None);

        // shasum -a 256 of ["alice",["bob"],"lunch?","noon?",null]
        assert_eq!(
            hex(&fingerprint),
            "06ca9cedb06944d65c48d0ec89aa6eafa0ca936eb1e48876d798bafcac99cc48"
        );
    }

    #[test]
    fn the_same_receivers_in_another_order_give_different_fingerprints() {
        let given = Fingerprint::of(&lunch(&["bob", "carol"], None), None);
        let reordered = Fingerprint::of(&lunch(&["carol", "bob"], None), None);

        assert_ne!(hex(&given), hex(&reordered));
    }
}
