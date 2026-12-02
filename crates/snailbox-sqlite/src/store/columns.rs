//! How the values of the snailbox crate's message module (`MessageId`, `Name`, `Subject` and
//! `DeliveryState`) are read from and written to SQLite text columns: through `Text`, which
//! carries rusqlite's `ToSql` and `FromSql` for them, so the snailbox crate need not depend on
//! rusqlite. The orphan rule forbids implementing rusqlite's traits on the snailbox crate's types here, so the
//! impls sit on this crate's own wrapper.

use std::fmt::Display;
use std::str::FromStr;

use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};

/// A value bound to or read from a text column as its text: written through its `Display`
/// and read through its `FromStr`.
#[derive(Debug)]
pub(super) struct Text<T>(pub(super) T);

/// A text column read as `T`, the error `T` gives for a text it refuses becoming the column's
/// conversion error, which the Store reports as a malformed value.
pub(super) fn from_text_column<T>(value: ValueRef<'_>) -> FromSqlResult<T>
where
    T: FromStr,
    T::Err: std::error::Error + Send + Sync + 'static,
{
    value
        .as_str()?
        .parse()
        .map_err(|error: T::Err| FromSqlError::Other(Box::new(error)))
}

impl<T: Display> ToSql for Text<T> {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::from(self.0.to_string()))
    }
}

impl<T> FromSql for Text<T>
where
    T: FromStr,
    T::Err: std::error::Error + Send + Sync + 'static,
{
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        from_text_column(value).map(Self)
    }
}

#[cfg(test)]
mod tests {
    use snailbox::message::{MessageId, Name};

    use super::*;

    #[test]
    fn a_blank_name_is_refused_when_read_from_the_store() {
        let connection = rusqlite::Connection::open_in_memory().expect("opens");

        let error = connection
            .query_row("SELECT ' '", [], |row| row.get::<_, Text<Name>>(0))
            .expect_err("a blank name is refused");

        assert!(
            error.to_string().contains("the name is blank; give a name"),
            "refused for another reason: {error}"
        );
    }

    #[test]
    fn names_and_ids_round_trip_through_the_store() {
        let id = MessageId::random();
        let name: Name = "alice".parse().expect("the name is not blank");
        let connection = rusqlite::Connection::open_in_memory().expect("opens");

        let (Text(read_id), Text(read_name)): (Text<MessageId>, Text<Name>) = connection
            .query_row(
                "SELECT ?1, ?2",
                rusqlite::params![Text(&id), Text(&name)],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("reads back");

        assert_eq!(read_id.to_string(), id.to_string());
        assert_eq!(read_name.as_str(), "alice");
    }
}
