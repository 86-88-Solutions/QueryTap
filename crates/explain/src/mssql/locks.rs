//! Which sessions hold up a waiting one, from the lock views of SQL Server.

use querytap_proxy::DbError;
use querytap_proxy::mssql::Client;

use super::{NO_ANSWER, STATEMENT_TIMEOUT, connect, quote};
use crate::{Blocker, Blocking, Error, Target};

/// "VIEW SERVER STATE permission was denied", or the narrower permission 2022 asks for.
const PERMISSION_DENIED: [&str; 2] = ["300", "297"];

type Row = Vec<Option<String>>;

/// `pid` is the session id (SPID).
pub async fn blocking(target: &Target, pid: i32) -> Result<Option<Blocking>, Error> {
    let mut client = connect(target, "QueryTap locks").await?;
    let Ok(found) = tokio::time::timeout(STATEMENT_TIMEOUT, look_up(&mut client, pid)).await else {
        client.cancel().await;
        return Err(Error::new(NO_ANSWER));
    };
    found.map_err(|e| denied(target, e))
}

async fn look_up(client: &mut Client, pid: i32) -> Result<Option<Blocking>, DbError> {
    // The lookup never joins the queue it looks at for long.
    client.query("SET LOCK_TIMEOUT 1000", |_| false).await?;
    let waits = rows(
        client,
        &format!(
            "SELECT blocking_session_id, wait_type, wait_duration_ms
             FROM sys.dm_os_waiting_tasks
             WHERE session_id = {pid} AND wait_type LIKE 'LCK%'
                 AND blocking_session_id > 0 AND blocking_session_id <> {pid}
             ORDER BY wait_duration_ms DESC"
        ),
    )
    .await?;
    let Some(longest) = waits.first() else {
        return Ok(None);
    };
    let mut blocking_pids: Vec<i32> = waits.iter().filter_map(|w| number(w, 0)).collect();
    blocking_pids.sort_unstable();
    blocking_pids.dedup();

    let locks = rows(
        client,
        &format!(
            "SELECT resource_type, request_mode, DB_NAME(resource_database_id),
                 resource_associated_entity_id
             FROM sys.dm_tran_locks
             WHERE request_session_id = {pid} AND request_status <> 'GRANT'"
        ),
    )
    .await?;
    let lock = locks.first();
    let lock_type = lock.and_then(|l| text(l, 0));
    let relation = match lock {
        Some(lock) => relation(client, lock).await,
        None => None,
    };
    let blockers = blockers(client, &blocking_pids).await?;
    Ok(Some(Blocking {
        waiting_pid: pid,
        blocking_pids,
        lock_mode: lock
            .and_then(|l| text(l, 1))
            .map(|mode| lock_mode(&mode, lock_type.as_deref().unwrap_or_default())),
        lock_type: lock_type.map(|t| t.to_lowercase()),
        relation,
        wait_event: text(longest, 1),
        waited_ms: number(longest, 2).unwrap_or(0),
        blockers,
    }))
}

/// The table behind a lock. `None` when the login may not see it.
async fn relation(client: &mut Client, lock: &Row) -> Option<String> {
    let database = quote(&text(lock, 2)?);
    let entity: i64 = number(lock, 3)?;
    let object = match text(lock, 0)?.as_str() {
        "OBJECT" => entity.to_string(),
        // The heap or index a row, page or transaction lock belongs to.
        "KEY" | "RID" | "PAGE" | "HOBT" | "XACT" => {
            format!(
                "(SELECT TOP 1 object_id FROM {database}.sys.partitions WHERE hobt_id = {entity})"
            )
        }
        _ => return None,
    };
    let names = rows(
        client,
        &format!(
            "SELECT s.name + '.' + o.name
             FROM {database}.sys.objects o WITH (NOLOCK)
             JOIN {database}.sys.schemas s WITH (NOLOCK) ON s.schema_id = o.schema_id
             WHERE o.object_id = {object}"
        ),
    )
    .await
    .ok()?;
    text(names.first()?, 0)
}

/// The statement each session runs now, or the last one it ran.
async fn blockers(client: &mut Client, pids: &[i32]) -> Result<Vec<Blocker>, DbError> {
    let pids: Vec<String> = pids.iter().map(i32::to_string).collect();
    let found = rows(
        client,
        &format!(
            "SELECT s.session_id, s.status,
                 CASE WHEN r.sql_handle IS NULL THEN t.text ELSE SUBSTRING(t.text, r.first / 2 + 1,
                     CASE WHEN r.last < r.first THEN 2147483647
                          ELSE (r.last - r.first) / 2 + 1 END) END
             FROM sys.dm_exec_sessions s
             OUTER APPLY (SELECT TOP 1 sql_handle, statement_start_offset first,
                     statement_end_offset last
                 FROM sys.dm_exec_requests WHERE session_id = s.session_id) r
             OUTER APPLY (SELECT TOP 1 most_recent_sql_handle
                 FROM sys.dm_exec_connections
                 WHERE session_id = s.session_id ORDER BY last_read DESC) c
             OUTER APPLY sys.dm_exec_sql_text(COALESCE(r.sql_handle, c.most_recent_sql_handle)) t
             WHERE s.session_id IN ({})",
            pids.join(", ")
        ),
    )
    .await?;
    Ok(found
        .iter()
        .filter_map(|row| {
            Some(Blocker {
                pid: number(row, 0)?,
                state: text(row, 1),
                query: text(row, 2).map(|q| without_declarations(&q).trim().to_owned()),
            })
        })
        .collect())
}

async fn rows(client: &mut Client, sql: &str) -> Result<Vec<Row>, DbError> {
    let sets = client.query(sql, |_| true).await?;
    Ok(sets.into_iter().flat_map(|s| s.rows).collect())
}

fn text(row: &Row, i: usize) -> Option<String> {
    row.get(i).cloned().flatten()
}

fn number<T: std::str::FromStr>(row: &Row, i: usize) -> Option<T> {
    row.get(i)?.as_deref()?.parse().ok()
}

/// The server keeps a parameterized statement as `(@id int,@total decimal(9,2))UPDATE ...`.
fn without_declarations(sql: &str) -> &str {
    if !sql.starts_with("(@") {
        return sql;
    }
    let mut depth = 0;
    for (i, c) in sql.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return &sql[i + 1..];
        }
    }
    sql
}

/// "X" on a key as "exclusive row", "IX" on a table as "intention exclusive table".
fn lock_mode(mode: &str, resource: &str) -> String {
    let words = match mode {
        "S" => "shared",
        "U" => "update",
        "X" => "exclusive",
        "IS" => "intention shared",
        "IU" => "intention update",
        "IX" => "intention exclusive",
        "SIU" => "shared intention update",
        "SIX" => "shared intention exclusive",
        "UIX" => "update intention exclusive",
        "BU" => "bulk update",
        "Sch-S" => "schema stability",
        "Sch-M" => "schema modification",
        _ if mode.starts_with("Range") => "range",
        _ => mode,
    };
    let resource = match resource {
        "KEY" | "RID" | "XACT" => " row",
        "PAGE" => " page",
        "OBJECT" => " table",
        _ => "",
    };
    format!("{words}{resource}")
}

fn denied(target: &Target, e: DbError) -> Error {
    if !PERMISSION_DENIED.contains(&e.code.as_str()) {
        return Error::new(format!("Could not look up locks: {}", e.message));
    }
    // Covers the narrower permissions of 2022 too.
    Error::new(format!(
        "Could not look up locks: {} An administrator can allow it with: \
         USE master; GRANT VIEW SERVER STATE TO {};",
        e.message,
        quote(&target.user)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lock_modes_in_words() {
        assert_eq!(lock_mode("X", "KEY"), "exclusive row");
        assert_eq!(lock_mode("IX", "OBJECT"), "intention exclusive table");
        assert_eq!(lock_mode("Sch-M", "OBJECT"), "schema modification table");
        assert_eq!(lock_mode("RangeS-U", "KEY"), "range row");
        assert_eq!(lock_mode("X", "APPLICATION"), "exclusive");
    }

    #[test]
    fn declarations_are_left_out() {
        let sql = "(@id int,@total decimal(9,2))UPDATE orders SET total = @total";
        assert_eq!(
            without_declarations(sql),
            "UPDATE orders SET total = @total"
        );
        assert_eq!(without_declarations("(@id int"), "(@id int");
        assert_eq!(without_declarations("SELECT (1)"), "SELECT (1)");
    }
}
