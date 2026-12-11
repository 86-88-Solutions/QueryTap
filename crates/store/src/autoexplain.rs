use std::collections::HashMap;

use querytap_detect::Issue;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use crate::{Result, Store};

const KEY: &str = "auto_explain";

/// Auto-EXPLAIN for one listener. The password lives in the OS keychain, not here.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AutoExplain {
    pub enabled: bool,
    pub user: String,
    pub database: String,
    /// Run `EXPLAIN ANALYZE` on `SELECT` statements, in a read-only transaction.
    pub analyze: bool,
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

    /// Keeps the plan of a query and files the findings as issues on it. Does nothing when the
    /// query was pruned in the meantime.
    pub fn save_plan(
        &mut self,
        query: i64,
        plan: &impl Serialize,
        findings: &[Issue],
    ) -> Result<()> {
        let tx = self.conn.transaction()?;
        let Some((fingerprint, started_at)) = tx
            .query_row(
                "select fingerprint, started_at from queries where id = ?",
                [query],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, u64>(1)?)),
            )
            .optional()?
        else {
            return Ok(());
        };
        tx.execute(
            "insert or replace into plans (query_id, plan) values (?1, ?2)",
            params![query, serde_json::to_string(plan)?],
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
