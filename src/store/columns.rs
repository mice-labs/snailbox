//! How the Store reads the message module's values from SQLite columns and writes them to
//! them: rusqlite's `ToSql` and `FromSql` for `MessageId`, `Name`, `Subject` and
//! `DeliveryState`, kept here so only the Store names rusqlite.

use rusqlite::types::{FromSql, FromSqlError, FromSqlResult, ToSql, ToSqlOutput, ValueRef};

use crate::message::{DeliveryState, InvalidValue, MessageId, Name, Subject};

/// A text column read as `T`, the error `T` gives for a text it refuses becoming the column's
/// conversion error, which the Store reports as a malformed value.
pub(super) fn from_text_column<T>(value: ValueRef<'_>) -> FromSqlResult<T>
where
    T: TryFrom<String>,
    T::Error: std::error::Error + Send + Sync + 'static,
{
    String::column_result(value)?
        .try_into()
        .map_err(|error: T::Error| FromSqlError::Other(Box::new(error)))
}

impl ToSql for MessageId {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::from(self.to_string()))
    }
}

impl FromSql for MessageId {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        value
            .as_str()?
            .parse()
            .map_err(|error: InvalidValue| FromSqlError::Other(error.into()))
    }
}

impl ToSql for Name {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        self.as_str().to_sql()
    }
}

impl FromSql for Name {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        from_text_column(value)
    }
}

impl ToSql for Subject {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        self.as_str().to_sql()
    }
}

impl FromSql for Subject {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        from_text_column(value)
    }
}

impl ToSql for DeliveryState {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        Ok(ToSqlOutput::from(self.as_str()))
    }
}

impl FromSql for DeliveryState {
    fn column_result(value: ValueRef<'_>) -> FromSqlResult<Self> {
        from_text_column(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_blank_name_is_refused_when_read_from_the_store() {
        let connection = rusqlite::Connection::open_in_memory().expect("opens");

        let error = connection
            .query_row("SELECT ' '", [], |row| row.get::<_, Name>(0))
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

        let (read_id, read_name): (MessageId, Name) = connection
            .query_row("SELECT ?1, ?2", rusqlite::params![id, name], |row| {
                Ok((row.get(0)?, row.get(1)?))
            })
            .expect("reads back");

        assert_eq!(read_id.to_string(), id.to_string());
        assert_eq!(read_name.as_str(), "alice");
    }
}
