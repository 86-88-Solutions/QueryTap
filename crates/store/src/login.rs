use rusqlite::OptionalExtension;

use crate::{Result, Store};

impl Store {
    /// The user and database a captured connection logged in with.
    pub fn connection_login(&self, connection: u64) -> Result<(Option<String>, Option<String>)> {
        Ok(self
            .conn
            .query_row(
                "select user, database from connections where id = ?",
                [connection],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?
            .unwrap_or_default())
    }
}
