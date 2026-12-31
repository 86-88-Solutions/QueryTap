use std::collections::HashMap;

use querytap_detect::{Issue, Rule};
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::{Result, Store};

const KEY: &str = "auto_explain";
/// Plans kept per query shape on a listener.
pub const HISTORY_CAP: i64 = 20;

/// One past plan of a query shape. The plan itself is fetched on its own.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanEntry {
    pub id: i64,
    pub at_ms: u64,
    pub cost: Option<f64>,
    pub worse: bool,
    pub reason: Option<String>,
}

/// Auto-EXPLAIN for one listener. The password lives in the OS keychain, not here.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AutoExplain {
    pub enabled: bool,
    pub user: String,
    pub database: String,
    /// Run `EXPLAIN ANALYZE` on `SELECT` statements, in a read-only transaction.
    pub analyze: bool,
    /// With `analyze` on Postgres, also record buffer use and I/O timing.
    pub buffers: bool,
}

impl Store {
    pub fn auto_explain(&self, listener: u64) -> Result<AutoExplain> {
        let all: HashMap<u64, AutoExplain> = self.setting(KEY)?;
        Ok(all.get(&listener).cloned().unwrap_or_default())
    }

    pub fn set_auto_explain(&self, listener: u64, config: AutoExplain) -> Result<()> {
        let mut all: HashMap<u64, AutoExplain> = self.setting(KEY)?;
        all.insert(listener, config);
        self.set_setting(KEY, &all)
    }

    /// Keeps the plan of a query, adds it to the history of its shape and files the findings as
    /// issues on it. A plan-regressed finding marks the history entry as worse. Does nothing when
    /// the query was pruned in the meantime.
    pub fn save_plan(
        &mut self,
        query: i64,
        plan: &impl Serialize,
        cost: Option<f64>,
        findings: &[Issue],
    ) -> Result<()> {
        let tx = self.conn.transaction()?;
        let Some((listener, fingerprint, started_at)) = tx
            .query_row(
                "select listener, fingerprint, started_at from queries where id = ?",
                [query],
                |r| {
                    Ok((
                        r.get::<_, u64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, u64>(2)?,
                    ))
                },
            )
            .optional()?
        else {
            return Ok(());
        };
        let plan = serde_json::to_string(plan)?;
        tx.execute(
            "insert or replace into plans (query_id, plan) values (?1, ?2)",
            params![query, plan],
        )?;
        let reason = findings
            .iter()
            .find(|i| i.rule == Rule::PlanRegressed)
            .map(|i| i.detail.as_str());
        tx.execute(
            "insert into plan_history (query_id, listener, fingerprint, at, cost, worse, reason, plan)
             values (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                query,
                listener,
                fingerprint,
                started_at,
                cost,
                reason.is_some(),
                reason,
                plan
            ],
        )?;
        tx.execute(
            "delete from plan_history where listener = ?1 and fingerprint = ?2 and id not in (
                 select id from plan_history where listener = ?1 and fingerprint = ?2
                 order by id desc limit ?3)",
            params![listener, fingerprint, HISTORY_CAP],
        )?;
        for issue in findings {
            tx.execute(
                "insert into issues (query_id, rule, detail, fingerprint, started_at)
                 values (?1, ?2, ?3, ?4, ?5)",
                params![
                    query,
                    issue.rule.as_str(),
                    issue.detail,
                    fingerprint,
                    started_at
                ],
            )?;
        }
        Ok(tx.commit()?)
    }

    /// The newest kept plan of every query shape on a listener, with the shape's fingerprint.
    pub fn latest_plans(&self, listener: u64) -> Result<Vec<(String, serde_json::Value)>> {
        let mut stmt = self.conn.prepare(
            "select fingerprint, plan from plan_history h where listener = ?1 and id = (
                 select max(id) from plan_history
                 where listener = ?1 and fingerprint = h.fingerprint)
             order by fingerprint",
        )?;
        let rows = stmt.query_map([listener], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?;
        rows.map(|row| {
            let (fingerprint, plan) = row?;
            Ok((fingerprint, serde_json::from_str(&plan)?))
        })
        .collect()
    }

    /// For each query shape with a kept plan, the statement behind its newest plan with the
    /// bound values written in, ready to plan again.
    pub fn latest_plan_sql(&self, listener: u64) -> Result<HashMap<String, String>> {
        let mut stmt = self.conn.prepare(
            "select h.fingerprint, q.sql, q.params, q.param_names from plan_history h
             join queries q on q.id = h.query_id
             where h.listener = ?1 and h.id = (
                 select max(id) from plan_history
                 where listener = ?1 and fingerprint = h.fingerprint)",
        )?;
        let rows = stmt.query_map([listener], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        rows.map(|row| {
            let (fingerprint, sql, params, names) = row?;
            let params: Vec<Option<String>> = serde_json::from_str(&params)?;
            let names: Vec<String> = serde_json::from_str(&names)?;
            Ok((fingerprint, crate::inline_params(&sql, &params, &names)))
        })
        .collect()
    }

    /// Calls and total time per query shape on a listener, over the kept hourly stats.
    pub fn shape_totals(&self, listener: u64) -> Result<HashMap<String, (u64, u64)>> {
        let mut stmt = self.conn.prepare(
            "select fingerprint, sum(calls), sum(total_us) from query_stats_hourly
             where listener = ? group by fingerprint",
        )?;
        let rows = stmt.query_map([listener], |r| {
            Ok((
                r.get::<_, String>(0)?,
                (r.get::<_, i64>(1)? as u64, r.get::<_, i64>(2)? as u64),
            ))
        })?;
        rows.map(|row| Ok(row?)).collect()
    }

    /// The latest plan kept for a query shape on a listener, if any.
    pub fn last_plan(&self, listener: u64, fingerprint: &str) -> Result<Option<serde_json::Value>> {
        let text: Option<String> = self
            .conn
            .query_row(
                "select plan from plan_history where listener = ?1 and fingerprint = ?2
                 order by id desc limit 1",
                params![listener, fingerprint],
                |r| r.get(0),
            )
            .optional()?;
        Ok(text.map(|t| serde_json::from_str(&t)).transpose()?)
    }

    /// The plans kept for the shape of a query, newest first.
    pub fn plan_history(&self, query: i64) -> Result<Vec<PlanEntry>> {
        let mut stmt = self.conn.prepare(
            "select h.id, h.at, h.cost, h.worse, h.reason from plan_history h
             join queries q on q.listener = h.listener and q.fingerprint = h.fingerprint
             where q.id = ? order by h.id desc",
        )?;
        let rows = stmt.query_map([query], |r| {
            Ok(PlanEntry {
                id: r.get(0)?,
                at_ms: r.get(1)?,
                cost: r.get(2)?,
                worse: r.get(3)?,
                reason: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<std::result::Result<_, _>>()?)
    }

    pub fn history_plan(&self, id: i64) -> Result<Option<serde_json::Value>> {
        let text: Option<String> = self
            .conn
            .query_row("select plan from plan_history where id = ?", [id], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(text.map(|t| serde_json::from_str(&t)).transpose()?)
    }

    pub fn plan(&self, query: i64) -> Result<Option<serde_json::Value>> {
        let text: Option<String> = self
            .conn
            .query_row("select plan from plans where query_id = ?", [query], |r| {
                r.get(0)
            })
            .optional()?;
        Ok(text.map(|t| serde_json::from_str(&t)).transpose()?)
    }
}
