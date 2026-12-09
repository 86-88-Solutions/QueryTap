use querytap_detect::{Rule, Rules};
use serde::Serialize;

use crate::{Result, Store};

const KEY: &str = "rules";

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
}

impl Store {
    pub fn rules(&self) -> Result<Rules> {
        self.setting(KEY)
    }

    /// Saves the rules. They apply to queries stored from now on.
    pub fn set_rules(&mut self, rules: &Rules) -> Result<()> {
        self.set_setting(KEY, rules)?;
        self.detector.rules = *rules;
        Ok(())
    }

    /// Issues grouped by rule and query shape, most recently seen first.
    pub fn issue_groups(&self) -> Result<Vec<IssueGroup>> {
        let mut stmt = self.conn.prepare_cached(
            "select rule, fingerprint, count(*), max(started_at), query_id, detail
             from issues group by rule, fingerprint order by 4 desc limit 500",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                IssueGroup {
                    rule: Rule::SlowQuery,
                    fingerprint: r.get(1)?,
                    count: r.get(2)?,
                    last_seen_ms: r.get(3)?,
                    latest_query: r.get(4)?,
                    detail: r.get(5)?,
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
