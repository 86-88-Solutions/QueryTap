use querytap_detect::Burst;
use rusqlite::{Transaction, params};

use crate::Result;

/// The first query of a burst. The writer runs this for every query in a burst, so it starts at
/// the burst's time in the index. `min(id)` would read the store from its oldest query instead.
const FIRST_QUERY: &str = "select id from queries
    where started_at >= ? and connection = ? and fingerprint = ?
    order by started_at, id limit 1";

/// The opening query is between the first and the latest one, so this looks the issue up by
/// query. The `+` keeps SQLite from reading every N+1 issue in the store.
const UPDATE_ISSUE: &str = "update issues set detail = ?1, first_query = ?2, last_query = ?3
    where query_id between ?2 and ?3 and +rule = 'n_plus_one'
    and (first_query = ?2 or (first_query is null and query_id = ?3))";

/// Links the N+1 issue of a burst to its first and last query and refreshes its numbers.
/// The query that opened the burst has already had its issue inserted.
pub(crate) fn save_burst(
    tx: &Transaction,
    connection: u64,
    fingerprint: &str,
    query_id: i64,
    burst: &Burst,
) -> Result<()> {
    let first: i64 = tx
        .prepare_cached(FIRST_QUERY)?
        .query_row(params![burst.first_ms, connection, fingerprint], |r| {
            r.get(0)
        })?;
    tx.prepare_cached(UPDATE_ISSUE)?
        .execute(params![burst.detail(), first, query_id])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Store;

    fn plan(store: &Store, sql: &str) -> String {
        let mut stmt = store
            .conn
            .prepare(&format!("explain query plan {sql}"))
            .unwrap();
        let args = vec![rusqlite::types::Null; stmt.parameter_count()];
        stmt.query_map(rusqlite::params_from_iter(args), |r| r.get::<_, String>(3))
            .unwrap()
            .map(Result::unwrap)
            .collect::<Vec<_>>()
            .join("; ")
    }

    #[test]
    fn burst_lookups_do_not_scan_the_store() {
        let store = Store::open_in_memory().unwrap();
        let first = plan(&store, FIRST_QUERY);
        assert!(
            first.contains("queries_started_at (started_at>?)"),
            "{first}"
        );
        assert!(!first.contains("TEMP B-TREE"), "{first}");
        let update = plan(&store, UPDATE_ISSUE);
        assert!(
            update.contains("issues_query (query_id>? AND query_id<?)"),
            "{update}"
        );
    }
}
