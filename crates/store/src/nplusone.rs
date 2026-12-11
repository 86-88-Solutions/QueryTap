use querytap_detect::Burst;
use rusqlite::{Transaction, params};

use crate::Result;

/// Links the N+1 issue of a burst to its first and last query and refreshes its numbers.
/// The query that opened the burst has already had its issue inserted.
pub(crate) fn save_burst(
    tx: &Transaction,
    connection: u64,
    fingerprint: &str,
    query_id: i64,
    burst: &Burst,
) -> Result<()> {
    let first: i64 = tx.query_row(
        "select min(id) from queries where connection = ? and fingerprint = ? and started_at >= ?",
        params![connection, fingerprint, burst.first_ms],
        |r| r.get(0),
    )?;
    tx.execute(
        "update issues set detail = ?1, first_query = ?2, last_query = ?3
         where rule = 'n_plus_one' and (first_query = ?2 or (first_query is null and query_id = ?3))",
        params![burst.detail(), first, query_id],
    )?;
    Ok(())
}
