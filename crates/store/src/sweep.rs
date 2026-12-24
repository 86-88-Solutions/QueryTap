//! Deletes that captures keep coming in during. Each step looks at a bounded number of queries,
//! in the order they started, so the store is never held for long however much there is.

use std::collections::HashSet;

use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, Transaction, params, params_from_iter};

use crate::delete::range_only;
use crate::hourly::{HOUR_MS, hour_of};
use crate::{DeleteScope, QueryFilter, Result, Store};

/// Queries in one window of a sweep, or a few more when many started in the same millisecond.
const WINDOW: i64 = 1000;
/// Windows one step looks at when they hold little to do.
const STEP_WINDOWS: usize = 10;
/// Rows one step deletes, or a few more.
const CHUNK: usize = 1000;

const BY_ID: &str = "id in (select value from json_each(?))";

/// Walks the queries that were stored when it began, by start time.
#[derive(Debug)]
struct Sweep {
    from: i64,
    until: i64,
    last_id: i64,
}

impl Sweep {
    fn new(conn: &Connection, from: i64, until: i64) -> Result<Self> {
        let (last, last_id): (i64, i64) = conn.query_row(
            "select coalesce((select max(started_at) from queries), -1),
                    coalesce((select max(id) from queries), 0)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(Self {
            from,
            until: until.min(last + 1),
            last_id,
        })
    }

    /// The next span of start times, up to but not including its end.
    fn next(&mut self, conn: &Connection) -> Result<Option<(i64, i64)>> {
        let start: Option<i64> = conn
            .prepare_cached("select min(started_at) from queries where started_at >= ?")?
            .query_row([self.from], |r| r.get(0))?;
        let Some(start) = start.filter(|s| *s < self.until) else {
            return Ok(None);
        };
        let end: Option<i64> = conn
            .prepare_cached(
                "select started_at from queries where started_at >= ?
                 order by started_at limit 1 offset ?",
            )?
            .query_row(params![start, WINDOW], |r| r.get(0))
            .optional()?;
        let end = end.unwrap_or(self.until).max(start + 1).min(self.until);
        self.from = end;
        Ok(Some((start, end)))
    }
}

/// The queries of a scope, a step at a time.
#[derive(Debug)]
struct Matches {
    conditions: String,
    args: Vec<Value>,
    from: From,
}

#[derive(Debug)]
enum From {
    Sweep(Sweep),
    Ids(Vec<i64>),
}

impl Matches {
    fn new(store: &Store, scope: &DeleteScope) -> Result<Self> {
        let sweep = |from: Option<u64>, until: Option<u64>| {
            let bound = |ms: u64| i64::try_from(ms).unwrap_or(i64::MAX);
            Sweep::new(
                &store.conn,
                from.map_or(0, bound),
                until.map_or(i64::MAX, bound),
            )
        };
        let (conditions, args, from) = match scope {
            DeleteScope::Filter { filter } => {
                // `filter_sql` has no limit; `before` and `after` bound the Query log's view.
                let (conditions, args) = store.filter_sql(filter)?;
                let from = From::Sweep(sweep(filter.since_ms, filter.until_ms)?);
                (conditions, args, from)
            }
            DeleteScope::Queries { ids } => (String::new(), Vec::new(), From::Ids(ids.clone())),
            DeleteScope::All => ("1".into(), Vec::new(), From::Sweep(sweep(None, None)?)),
        };
        Ok(Self {
            conditions,
            args,
            from,
        })
    }

    /// The next matching ids, and whether to call again. There can be none and still be more.
    fn next(&mut self, conn: &Connection) -> Result<(Vec<i64>, bool)> {
        let sweep = match &mut self.from {
            From::Ids(ids) => {
                let chunk: Vec<i64> = ids.drain(..ids.len().min(CHUNK)).collect();
                let found = conn
                    .prepare_cached(&format!("select id from queries where {BY_ID}"))?
                    .query_map([json(&chunk)?], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?;
                return Ok((found, !ids.is_empty()));
            }
            From::Sweep(sweep) => sweep,
        };
        let mut found = Vec::new();
        // Without the index hint SQLite can pick the id bounds of a filter and read every query.
        let mut select = conn.prepare_cached(&format!(
            "select id from queries indexed by queries_started_at
             where started_at >= ? and started_at < ? and id <= ? and {}",
            self.conditions
        ))?;
        for _ in 0..STEP_WINDOWS {
            let Some((start, end)) = sweep.next(conn)? else {
                return Ok((found, false));
            };
            let bounds = [start, end, sweep.last_id].map(Value::from);
            let args = params_from_iter(bounds.iter().chain(&self.args));
            for id in select.query_map(args, |r| r.get(0))? {
                found.push(id?);
            }
            if found.len() >= CHUNK {
                break;
            }
        }
        Ok((found, true))
    }
}

fn json(ids: &[i64]) -> Result<Value> {
    Ok(serde_json::to_string(ids)?.into())
}

/// Counts what a delete would remove.
#[derive(Debug)]
pub(crate) struct Count {
    matches: Matches,
    pub queries: u64,
}

impl Count {
    pub(crate) fn new(store: &Store, scope: &DeleteScope) -> Result<Self> {
        Ok(Self {
            matches: Matches::new(store, scope)?,
            queries: 0,
        })
    }

    pub(crate) fn step(&mut self, store: &Store) -> Result<bool> {
        let (ids, more) = self.matches.next(&store.conn)?;
        self.queries += ids.len() as u64;
        Ok(more)
    }
}

/// A delete under way. Queries captured after it began stay.
#[derive(Debug)]
pub(crate) struct Deletion {
    matches: Matches,
    /// Set when the filter is a plain range: its whole hours and emptied connections go too.
    range: Option<QueryFilter>,
    /// Everything goes, so the hourly totals went first and need no correction.
    all: bool,
    began_ms: u64,
    stage: Stage,
    pub queries: u64,
}

#[derive(Debug)]
enum Stage {
    Begin,
    Queries,
    Hours,
    /// Closed connections in the range, less the ones the sweep finds a query for.
    Connections(HashSet<i64>, Sweep),
    Forget(Vec<i64>),
    Done,
}

impl Deletion {
    pub(crate) fn new(store: &Store, scope: &DeleteScope) -> Result<Self> {
        let range = match scope {
            DeleteScope::Filter { filter } if range_only(filter) => Some(filter.clone()),
            _ => None,
        };
        Ok(Self {
            matches: Matches::new(store, scope)?,
            range,
            all: matches!(scope, DeleteScope::All),
            began_ms: crate::now_ms(),
            stage: Stage::Begin,
            queries: 0,
        })
    }

    /// Does the next part, in its own transaction. Returns false once all is done.
    pub(crate) fn step(&mut self, store: &Store) -> Result<bool> {
        let tx = store.conn.unchecked_transaction()?;
        let next = self.advance(&tx)?;
        tx.commit()?;
        if let Some(stage) = next {
            self.stage = stage;
        }
        Ok(!matches!(self.stage, Stage::Done))
    }

    /// Runs one step of the current stage. Returns the stage to go to, or none to stay.
    fn advance(&mut self, tx: &Transaction) -> Result<Option<Stage>> {
        match &mut self.stage {
            Stage::Begin => {
                if self.all {
                    tx.execute_batch("delete from connections; delete from query_stats_hourly;")?;
                }
                Ok(Some(Stage::Queries))
            }
            Stage::Queries => {
                let (ids, more) = self.matches.next(tx)?;
                if !ids.is_empty() {
                    let ids = [json(&ids)?];
                    if !self.all {
                        crate::hourly::subtract(tx, BY_ID, &ids)?;
                    }
                    self.queries +=
                        tx.prepare_cached(&format!("delete from queries where {BY_ID}"))?
                            .execute(params_from_iter(&ids))? as u64;
                }
                Ok((!more).then_some(Stage::Hours))
            }
            Stage::Hours => {
                let Some(filter) = &self.range else {
                    return Ok(Some(Stage::Done));
                };
                delete_whole_hours(tx, filter, self.began_ms)?;
                let (idle, from, until) = closed_connections(tx, filter)?;
                Ok(Some(Stage::Connections(idle, Sweep::new(tx, from, until)?)))
            }
            Stage::Connections(idle, sweep) => {
                let mut busy = tx.prepare_cached(
                    "select distinct connection from queries indexed by queries_started_at
                     where started_at >= ? and started_at < ?",
                )?;
                for _ in 0..STEP_WINDOWS {
                    let window = if idle.is_empty() {
                        None
                    } else {
                        sweep.next(tx)?
                    };
                    let Some((start, end)) = window else {
                        return Ok(Some(Stage::Forget(idle.drain().collect())));
                    };
                    for id in busy.query_map([start, end], |r| r.get(0))? {
                        idle.remove(&id?);
                    }
                }
                Ok(None)
            }
            Stage::Forget(ids) => {
                let chunk: Vec<i64> = ids.drain(..ids.len().min(CHUNK)).collect();
                tx.prepare_cached(&format!("delete from connections where {BY_ID}"))?
                    .execute([json(&chunk)?])?;
                Ok(ids.is_empty().then_some(Stage::Done))
            }
            Stage::Done => Ok(None),
        }
    }
}

/// Hourly totals for hours wholly inside the filter's range, on its listener. The hour the
/// delete began in can hold captures that came in since, so it only loses what was deleted.
fn delete_whole_hours(conn: &Connection, f: &QueryFilter, began_ms: u64) -> Result<()> {
    // The first hour that starts at or after `since`, and the last that ends by `until`.
    let from = f.since_ms.map_or(0, |s| hour_of(s + HOUR_MS - 1));
    let to = hour_of(f.until_ms.unwrap_or(u64::MAX).min(began_ms));
    conn.execute(
        "delete from query_stats_hourly where hour >= ?1 and hour < ?2
           and (?3 is null or listener = ?3)",
        params![from as i64, to as i64, f.listener.map(|l| l as i64)],
    )?;
    Ok(())
}

/// Closed connections that opened in the range, and the span of time they were open in. The
/// timeline forgets the ones with no queries left.
fn closed_connections(conn: &Connection, f: &QueryFilter) -> Result<(HashSet<i64>, i64, i64)> {
    let mut stmt = conn.prepare(
        "select id, opened_at, closed_at from connections where closed_at is not null
           and opened_at >= ?1 and opened_at < ?2 and (?3 is null or listener = ?3)",
    )?;
    let mut rows = stmt.query(params![
        f.since_ms.unwrap_or(0) as i64,
        f.until_ms.map_or(i64::MAX, |u| u as i64),
        f.listener.map(|l| l as i64)
    ])?;
    let (mut ids, mut from, mut until) = (HashSet::new(), i64::MAX, 0);
    while let Some(r) = rows.next()? {
        ids.insert(r.get(0)?);
        from = from.min(r.get(1)?);
        until = until.max(r.get::<_, i64>(2)?.saturating_add(1));
    }
    Ok((ids, from, until))
}
