//! A new Message's content fingerprint, which the messages row keeps so that a `create` repeated
//! under a kept Idempotency key is decided by comparing one column. It is the SHA-256 of the
//! content as JSON: Sender, Receivers in the order given, subject, body and full parent id, in
//! that field order. JSON writes each value unambiguously, so two different contents never
//! share a canonical form: an absent body or parent is `null` and an empty body `""`. The
//! digest is computed here because SQLite has no hash function.

use rusqlite::types::{ToSql, ToSqlOutput, ValueRef};
use serde::Serialize;
use sha2::{Digest, Sha256};
use snailbox::message::{MessageId, Name, NewMessage, Receivers, Subject};

/// The SHA-256 of a new Message's content in its canonical form, bound as a 32-byte BLOB.
pub(super) struct Fingerprint([u8; 32]);

/// The content a fingerprint covers, in the field order of its canonical form.
#[derive(Serialize)]
struct Content<'a> {
    sender: &'a Name,
    receivers: &'a Receivers,
    subject: &'a Subject,
    body: Option<&'a str>,
    parent: Option<&'a MessageId>,
}

impl Fingerprint {
    /// The fingerprint of `new` replying to the Message `parent`, its reply-to prefix resolved.
    pub(super) fn of(new: &NewMessage, parent: Option<&MessageId>) -> Self {
        let canonical = serde_json::to_vec(&Content {
            sender: &new.sender,
            receivers: &new.receivers,
            subject: &new.subject,
            body: new.body.as_deref(),
            parent,
        })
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
// contents a retry must tell apart give different fingerprints. A parent cannot be empty (it is
// a Message id), so only the body has an empty value to tell from an absent one.
#[cfg(test)]
mod tests {
    use snailbox::message::{MessageId, Name, NewMessage};

    use super::*;

    fn name(text: &str) -> Name {
        Name::try_from(text.to_owned()).expect("a valid name")
    }

    fn lunch(receivers: &[&str], body: Option<&str>) -> NewMessage {
        NewMessage {
            sender: name("alice"),
            receivers: receivers
                .iter()
                .map(|receiver| name(receiver))
                .collect::<Vec<_>>()
                .try_into()
                .expect("each Receiver is named once"),
            subject: "lunch".parse().expect("the subject is not blank"),
            body: body.map(str::to_owned),
            reply_to: None,
        }
    }

    fn hex(Fingerprint(digest): &Fingerprint) -> String {
        digest.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    #[test]
    fn the_fingerprint_is_the_sha256_of_the_content_as_json() {
        let parent: MessageId = "11111111-1111-4111-8111-111111111111"
            .parse()
            .expect("a Message id");

        let fingerprint = Fingerprint::of(&lunch(&["bob", "carol"], Some("noon?")), Some(&parent));

        // shasum -a 256 of {"sender":"alice","receivers":["bob","carol"],"subject":"lunch",
        // "body":"noon?","parent":"11111111-1111-4111-8111-111111111111"}
        assert_eq!(
            hex(&fingerprint),
            "0275e61955df977cda54d237e2c994311a23381bcfe50ec23724d6d146ba7538"
        );
    }

    #[test]
    fn an_absent_body_and_an_empty_one_give_different_fingerprints() {
        let absent = Fingerprint::of(&lunch(&["bob"], None), None);
        let empty = Fingerprint::of(&lunch(&["bob"], Some("")), None);

        assert_ne!(hex(&absent), hex(&empty));
    }

    #[test]
    fn the_same_receivers_in_another_order_give_different_fingerprints() {
        let given = Fingerprint::of(&lunch(&["bob", "carol"], None), None);
        let reordered = Fingerprint::of(&lunch(&["carol", "bob"], None), None);

        assert_ne!(hex(&given), hex(&reordered));
    }
}
