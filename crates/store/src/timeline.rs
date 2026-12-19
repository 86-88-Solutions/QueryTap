//! What each connection did and when: the data behind the Timeline view.

use std::collections::{HashMap, HashSet};

use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::{Result, Store};

/// Most queries one timeline holds.
pub const TIMELINE_LIMIT: usize = 200_000;

/// Which part of the timeline to load. Empty fields match everything.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TimelineFilter {
    pub listener: Option<u64>,
    pub from_ms: u64,
    pub to_ms: u64,
    /// Only connections that logged in as this user.
    pub user: Option<String>,
    /// Only connections with this application name.
    pub application: Option<String>,
    /// Only queries with this request tag: `key` or `key=value`.
    pub tag: Option<String>,
}

/// One connection, drawn as a lane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Lane {
    pub connection: u64,
    pub listener: u64,
    pub client: String,
    pub user: Option<String>,
    pub database: Option<String>,
    pub application_name: Option<String>,
    pub opened_at_ms: u64,
    pub closed_at_ms: Option<u64>,
}

/// Queries as columns, one entry per query in start order, so 100,000 of them stay small.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bars {
    pub id: Vec<i64>,
    pub connection: Vec<u64>,
    pub started_at_ms: Vec<u64>,
    pub duration_us: Vec<u64>,
    /// Index into [`Timeline::kinds`].
    pub kind: Vec<u8>,
    pub error: Vec<bool>,
    /// How many issues the query has.
    pub issues: Vec<u16>,
}

/// A transaction from `BEGIN` to `COMMIT` or `ROLLBACK`. `end_ms` is `None` while it is open at the
/// end of the range.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TxnSpan {
    pub connection: u64,
    pub start_ms: u64,
    pub end_ms: Option<u64>,
    pub rolled_back: bool,
}

/// A query that waited on a lock held by another captured connection.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LockWait {
    pub query: i64,
    pub connection: u64,
    pub blocking_connection: u64,
    pub start_ms: u64,
    pub end_ms: u64,
}

/// Something on the top track: a recorded plan, or an issue.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Marker {
    pub at_ms: u64,
    /// `plan`, `worse_plan`, or the rule of an issue.
    pub kind: String,
    pub detail: String,
    pub query: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Timeline {
    pub lanes: Vec<Lane>,
    /// Statement kinds the bars point into, such as `select` or `begin`.
    pub kinds: Vec<String>,
    pub queries: Bars,
    pub transactions: Vec<TxnSpan>,
    pub waits: Vec<LockWait>,
    pub markers: Vec<Marker>,
    /// More queries matched than the timeline holds; the oldest ones are left out.
    pub truncated: bool,
}

/// The statement kind: the first keyword of the command tag, or of the SQL without comments.
pub fn statement_kind(command: Option<&str>, sql: &str) -> String {
    let word = |text: &str| -> String {
        text.split(|c: char| !c.is_ascii_alphabetic())
            .find(|w| !w.is_empty())
            .unwrap_or("")
            .to_ascii_lowercase()
    };
    if let Some(command) = command.filter(|c| !c.is_empty()) {
        return word(command);
    }
    let mut rest = sql.trim_start();
    loop {
        if let Some(after) = rest.strip_prefix("/*") {
            rest = after.split_once("*/").map_or("", |(_, r)| r).trim_start();
        } else if let Some(after) = rest.strip_prefix("--") {
            rest = after.split_once('\n').map_or("", |(_, r)| r).trim_start();
        } else {
            break;
        }
    }
    match word(rest).as_str() {
        "start" => "begin".into(),
        "end" => "commit".into(),
        other => other.into(),
    }
}

impl Store {
    /// Lanes, query bars, transactions, lock waits and markers between `from_ms` and `to_ms`.
    pub fn timeline(&self, filter: &TimelineFilter) -> Result<Timeline> {
        let (from, to) = (
            filter.from_ms.min(i64::MAX as u64),
            filter.to_ms.min(i64::MAX as u64),
        );
        let mut lanes: HashMap<u64, Lane> = HashMap::new();
        {
            let mut stmt = self.conn.prepare_cached(
                "select id, listener, client, user, database, application_name, opened_at, closed_at
                 from connections
                 where opened_at <= ?2 and (closed_at is null or closed_at >= ?1)
                   and (?3 is null or listener = ?3)
                   and (?4 is null or user = ?4)
                   and (?5 is null or application_name = ?5)",
            )?;
            let rows = stmt.query_map(
                params![
                    from,
                    to,
                    filter.listener,
                    filter.user.as_deref().filter(|u| !u.is_empty()),
                    filter.application.as_deref().filter(|a| !a.is_empty())
                ],
                |r| {
                    Ok(Lane {
                        connection: r.get(0)?,
                        listener: r.get(1)?,
                        client: r.get(2)?,
                        user: r.get(3)?,
                        database: r.get(4)?,
                        application_name: r.get(5)?,
                        opened_at_ms: r.get(6)?,
                        closed_at_ms: r.get(7)?,
                    })
                },
            )?;
            for lane in rows {
                let lane = lane?;
                lanes.insert(lane.connection, lane);
            }
        }

        let (tag_key, tag_value) = match filter.tag.as_deref().filter(|t| !t.is_empty()) {
            Some(tag) => match tag.split_once('=') {
                Some((k, v)) => (Some(k), Some(v)),
                None => (Some(tag), None),
            },
            None => (None, None),
        };
        // Newest first so a cut keeps the latest queries, then put back in start order.
        let mut stmt = self.conn.prepare_cached(
            "select q.id, q.connection, q.started_at, q.duration_us, q.command, q.sql,
               q.error is not null, (select count(*) from issues i where i.query_id = q.id)
             from queries q
             where q.started_at between ?1 and ?2
               and (?3 is null or q.listener = ?3)
               and (?4 is null or exists (select 1 from json_each(q.tags)
                    where json_extract(value, '$.key') = ?4
                      and (?5 is null or json_extract(value, '$.value') = ?5)))
             order by q.started_at desc, q.id desc
             limit ?6",
        )?;
        let mut rows = stmt.query(params![
            from,
            to,
            filter.listener,
            tag_key,
            tag_value,
            (TIMELINE_LIMIT + 1) as i64
        ])?;
        let mut timeline = Timeline::default();
        let mut kinds: HashMap<String, u8> = HashMap::new();
        let mut found = Vec::new();
        while let Some(r) = rows.next()? {
            let connection: u64 = r.get(1)?;
            if !lanes.contains_key(&connection) {
                continue;
            }
            if found.len() == TIMELINE_LIMIT {
                timeline.truncated = true;
                break;
            }
            let kind = statement_kind(r.get_ref(4)?.as_str_or_null()?, r.get_ref(5)?.as_str()?);
            let next = kinds.len().min(u8::MAX as usize) as u8;
            let kind = *kinds.entry(kind).or_insert(next);
            found.push((
                r.get::<_, i64>(0)?,
                connection,
                r.get::<_, u64>(2)?,
                r.get::<_, u64>(3)?,
                kind,
                r.get::<_, bool>(6)?,
                r.get::<_, u16>(7).unwrap_or(u16::MAX),
            ));
        }
        drop(rows);
        found.reverse();
        let mut names = vec![String::new(); kinds.len()];
        for (name, i) in kinds {
            names[usize::from(i)] = name;
        }
        let index = |name: &str| names.iter().position(|n| n == name);
        let (begin, commit, rollback) = (index("begin"), index("commit"), index("rollback"));
        let mut open: HashMap<u64, u64> = HashMap::new();
        let mut used = HashSet::new();
        let bars = &mut timeline.queries;
        for (id, connection, at, us, kind, error, issues) in found {
            used.insert(connection);
            let k = Some(usize::from(kind));
            if k == begin {
                open.entry(connection).or_insert(at);
            } else if k == commit || k == rollback {
                // A COMMIT whose BEGIN is before the range still closes a transaction there.
                let start = open.remove(&connection).unwrap_or(from);
                timeline.transactions.push(TxnSpan {
                    connection,
                    start_ms: start,
                    end_ms: Some(at + us / 1000),
                    rolled_back: k == rollback,
                });
            }
            bars.id.push(id);
            bars.connection.push(connection);
            bars.started_at_ms.push(at);
            bars.duration_us.push(us);
            bars.kind.push(kind);
            bars.error.push(error);
            bars.issues.push(issues);
        }
        for (connection, start) in open {
            timeline.transactions.push(TxnSpan {
                connection,
                start_ms: start,
                end_ms: None,
                rolled_back: false,
            });
        }
        timeline
            .transactions
            .sort_by_key(|t| (t.connection, t.start_ms));
        timeline.kinds = names;

        // Without a query filter, idle connections still get a lane.
        let narrowed = tag_key.is_some();
        let mut lanes: Vec<Lane> = lanes
            .into_values()
            .filter(|l| !narrowed || used.contains(&l.connection))
            .collect();
        lanes.sort_by_key(|l| (l.opened_at_ms, l.connection));
        let shown: HashSet<u64> = lanes.iter().map(|l| l.connection).collect();
        timeline.lanes = lanes;
        timeline.waits = self.lock_waits(from, to, &shown)?;
        timeline.markers = self.markers(from, to, filter.listener, &shown)?;
        Ok(timeline)
    }

    /// Lock waits filed on queries in the range whose blocking session was captured.
    fn lock_waits(&self, from: u64, to: u64, shown: &HashSet<u64>) -> Result<Vec<LockWait>> {
        let mut stmt = self.conn.prepare_cached(
            "select q.id, q.connection, q.started_at, q.duration_us, i.detail
             from issues i join queries q on q.id = i.query_id
             where i.rule = 'blocked_by_lock' and i.started_at between ?1 and ?2",
        )?;
        let rows = stmt.query_map(params![from, to], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, u64>(1)?,
                r.get::<_, u64>(2)?,
                r.get::<_, u64>(3)?,
                r.get::<_, String>(4)?,
            ))
        })?;
        let mut waits = Vec::new();
        for row in rows {
            let (query, connection, start, us, detail) = row?;
            let Some(blocking) = blocking_connection(&detail) else {
                continue;
            };
            if shown.contains(&connection) && shown.contains(&blocking) {
                waits.push(LockWait {
                    query,
                    connection,
                    blocking_connection: blocking,
                    start_ms: start,
                    end_ms: start + us / 1000,
                });
            }
        }
        Ok(waits)
    }

    /// Recorded plans and issues in the range, at most 5,000, oldest first.
    fn markers(
        &self,
        from: u64,
        to: u64,
        listener: Option<u64>,
        shown: &HashSet<u64>,
    ) -> Result<Vec<Marker>> {
        let mut stmt = self.conn.prepare_cached(
            "select at, kind, detail, query, connection from (
               select h.at at, case when h.worse then 'worse_plan' else 'plan' end kind,
                 coalesce(h.reason, h.fingerprint) detail, h.query_id query, q.connection connection
               from plan_history h join queries q on q.id = h.query_id
               where h.at between ?1 and ?2 and (?3 is null or h.listener = ?3)
               union all
               select i.started_at, i.rule, i.detail, i.query_id, q.connection
               from issues i join queries q on q.id = i.query_id
               where i.started_at between ?1 and ?2 and (?3 is null or q.listener = ?3))
             order by at limit 5000",
        )?;
        let rows = stmt.query_map(params![from, to, listener], |r| {
            Ok((
                Marker {
                    at_ms: r.get(0)?,
                    kind: r.get(1)?,
                    detail: r.get(2)?,
                    query: r.get(3)?,
                },
                r.get::<_, u64>(4)?,
            ))
        })?;
        let mut markers = Vec::new();
        for row in rows {
            let (marker, connection) = row?;
            if shown.contains(&connection) {
                markers.push(marker);
            }
        }
        Ok(markers)
    }
}

/// The captured connection a lock conflict names as the blocking session.
fn blocking_connection(detail: &str) -> Option<u64> {
    detail
        .lines()
        .find_map(|l| l.strip_prefix("Blocking session: connection #"))?
        .trim()
        .parse()
        .ok()
}
