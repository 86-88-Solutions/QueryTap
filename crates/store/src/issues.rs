use querytap_detect::{Analysis, Detector, Rule, Rules, Runtime};
use querytap_proxy::DbError;
use rusqlite::params;
use serde::Serialize;

use crate::{Result, Store, nplusone};

const KEY: &str = "rules";

/// Rules a re-check can run again, because they need only what is stored with a query. The
/// others need live connection data, so a re-check leaves their issues as they were.
const RECHECKED: [Rule; 15] = [
    Rule::SlowQuery,
    Rule::NPlusOne,
    Rule::SelectStar,
    Rule::WriteWithoutWhere,
    Rule::LeadingWildcardLike,
    Rule::LimitWithoutOrder,
    Rule::DeepOffset,
    Rule::LargeInList,
    Rule::OrderByRandom,
    Rule::CartesianJoin,
    Rule::NotInSubquery,
    Rule::InlinedLiterals,
    Rule::RepeatedCount,
    Rule::ErrorSpike,
    Rule::LockConflict,
];

/// What a re-check looked at and found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Rechecked {
    pub queries: u64,
    pub issues: u64,
}

/// All issues of one rule on one query shape.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueGroup {
    pub rule: Rule,
    pub fingerprint: String,
    pub count: u64,
    pub last_seen_ms: u64,
    pub latest_query: i64,
    pub detail: String,
    /// First and last query of the latest burst, for N+1 issues.
    pub first_query: Option<i64>,
    pub last_query: Option<i64>,
}

impl Store {
    pub fn rules(&self) -> Result<Rules> {
        self.setting(KEY)
    }

    /// Saves the rules. They apply to queries stored from now on.
    pub fn set_rules(&mut self, rules: &Rules) -> Result<()> {
        self.set_setting(KEY, rules)?;
        self.detector.set_rules(*rules);
        Ok(())
    }

    /// Runs the rules again, with the current settings, on the stored queries that started in
    /// `[from_ms, to_ms)`. Replaces their issues for the rules listed in `RECHECKED`.
    pub fn recheck(&mut self, from_ms: u64, to_ms: u64) -> Result<Rechecked> {
        let mut detector = Detector::new(self.rules()?);
        detector.set_tuning(self.tuning()?);
        let dialects = self.dialects.clone();
        let tx = self.conn.transaction()?;
        let names = RECHECKED.map(|r| r.as_str()).join("','");
        tx.execute(
            &format!(
                "delete from issues where rule in ('{names}') and query_id in
                 (select id from queries where started_at >= ?1 and started_at < ?2)"
            ),
            params![from_ms, to_ms],
        )?;
        let mut done = Rechecked {
            queries: 0,
            issues: 0,
        };
        {
            let mut select = tx.prepare(
                "select id, listener, connection, started_at, duration_us, sql, error
                 from queries where started_at >= ?1 and started_at < ?2
                 and sql not in ('/* unknown traffic */', '/* connection */') order by started_at, id",
            )?;
            let mut insert = tx.prepare(
                "insert into issues (query_id, rule, detail, fingerprint, started_at)
                 values (?, ?, ?, ?, ?)",
            )?;
            let mut rows = select.query(params![from_ms, to_ms])?;
            while let Some(r) = rows.next()? {
                let (id, started): (i64, u64) = (r.get(0)?, r.get(3)?);
                let runtime = Runtime {
                    listener: r.get(1)?,
                    error_code: r
                        .get::<_, Option<String>>(6)?
                        .and_then(|e| serde_json::from_str::<DbError>(&e).ok())
                        .map(|e| e.code),
                    dialect: dialects.get(&r.get(1)?).copied().unwrap_or_default(),
                    ..Runtime::default()
                };
                let sql: String = r.get(5)?;
                let Analysis {
                    fingerprint,
                    issues,
                    burst,
                } = detector.check_with(r.get(2)?, started, r.get(4)?, &sql, &runtime);
                done.queries += 1;
                for i in issues.iter().filter(|i| RECHECKED.contains(&i.rule)) {
                    insert.execute(params![id, i.rule.as_str(), i.detail, fingerprint, started])?;
                    done.issues += 1;
                }
                if let Some(burst) = &burst {
                    nplusone::save_burst(&tx, r.get(2)?, &fingerprint, id, burst)?;
                }
            }
        }
        tx.commit()?;
        Ok(done)
    }
    /// Issues grouped by rule and query shape, most recently seen first.
    pub fn issue_groups(&self) -> Result<Vec<IssueGroup>> {
        let mut stmt = self.conn.prepare_cached(
            "select rule, fingerprint, count(*), max(started_at), query_id, detail, first_query, last_query
             from issues where fingerprint not in (select value from json_each(?))
             group by rule, fingerprint order by 4 desc limit 500",
        )?;
        let muted = serde_json::to_string(&self.tuning()?.muted)?;
        let rows = stmt.query_map([muted], |r| {
            Ok((
                r.get::<_, String>(0)?,
                IssueGroup {
                    rule: Rule::SlowQuery,
                    fingerprint: r.get(1)?,
                    count: r.get(2)?,
                    last_seen_ms: r.get(3)?,
                    latest_query: r.get(4)?,
                    detail: r.get(5)?,
                    first_query: r.get(6)?,
                    last_query: r.get(7)?,
                },
            ))
        })?;
        let mut groups = Vec::new();
        for row in rows {
            let (rule, mut group) = row?;
            if let Some(rule) = Rule::parse(&rule) {
                group.rule = rule;
                groups.push(group);
            }
        }
        Ok(groups)
    }
}
