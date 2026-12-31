//! Backend process ids of captured connections, queries that waited past the threshold, and the
//! lock issue filed on a query once it finishes.

use querytap_detect::Issue;
use rusqlite::{OptionalExtension, params};

use crate::{Result, Store, inline_params};

/// A query that was still running when the waiting threshold passed. Ids are the stored ones.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wait {
    pub listener: u64,
    pub connection: u64,
    pub started_at_ms: u64,
    /// The backend process serving the connection, when the proxy saw it.
    pub pid: Option<i32>,
}

/// A captured connection that a blocking backend maps to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mapped {
    pub connection: u64,
    pub query_id: Option<i64>,
    /// Its latest captured query as stored, so already masked, with parameters filled in.
    pub sql: Option<String>,
}

impl Store {
    /// The queries that waited past the threshold since the last call.
    pub fn take_waits(&mut self) -> Vec<Wait> {
        std::mem::take(&mut self.waits)
            .into_iter()
            .map(|mut w| {
                w.pid = self
                    .conn
                    .query_row(
                        "select backend_pid from connections where id = ?",
                        [w.connection],
                        |r| r.get(0),
                    )
                    .optional()
                    .ok()
                    .flatten()
                    .flatten();
                w
            })
            .collect()
    }

    /// The open captured connection on this listener that the backend `pid` serves, with its
    /// current or last captured query.
    pub fn mapped_blocker(&self, listener: u64, pid: i32) -> Result<Option<Mapped>> {
        let Some(connection) = self
            .conn
            .query_row(
                "select id from connections
                 where listener = ? and backend_pid = ? and closed_at is null
                 order by id desc limit 1",
                params![listener, pid],
                |r| r.get::<_, u64>(0),
            )
            .optional()?
        else {
            return Ok(None);
        };
        let last = self
            .conn
            .query_row(
                "select id, sql, params, param_names from queries where connection = ? order by id desc limit 1",
                [connection],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()?;
        Ok(Some(match last {
            Some((id, sql, params, names)) => {
                let params: Vec<Option<String>> = serde_json::from_str(&params)?;
                let names: Vec<String> = serde_json::from_str(&names)?;
                Mapped {
                    connection,
                    query_id: Some(id),
                    sql: Some(inline_params(&sql, &params, &names)),
                }
            }
            None => Mapped {
                connection,
                query_id: None,
                sql: None,
            },
        }))
    }

    /// The stored query that started at this time on this connection, once it has finished.
    pub fn find_query(&self, connection: u64, started_at_ms: u64) -> Result<Option<(i64, String)>> {
        let found = self
            .conn
            .query_row(
                "select id, sql, params, param_names from queries where connection = ? and started_at = ?
                 order by id desc limit 1",
                params![connection, started_at_ms],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                    ))
                },
            )
            .optional()?;
        found
            .map(|(id, sql, params, names)| {
                let params: Vec<Option<String>> = serde_json::from_str(&params)?;
                let names: Vec<String> = serde_json::from_str(&names)?;
                Ok((id, inline_params(&sql, &params, &names)))
            })
            .transpose()
    }

    /// Files an issue on a stored query. Does nothing when the query was pruned.
    pub fn add_issue(&mut self, query: i64, issue: &Issue) -> Result<()> {
        self.conn.execute(
            "insert into issues (query_id, rule, detail, fingerprint, started_at)
             select id, ?2, ?3, fingerprint, started_at from queries where id = ?1",
            params![query, issue.rule.as_str(), issue.detail],
        )?;
        Ok(())
    }
}
