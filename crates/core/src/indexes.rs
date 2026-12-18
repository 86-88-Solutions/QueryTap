//! Index suggestions across the query shapes of a listener, from the plans auto-EXPLAIN and
//! Explain kept. QueryTap only shows the SQL; it never creates an index.

use std::collections::BTreeMap;

use querytap_explain::indexes::{ExistingIndex, covering, merge, overlapping, table_indexes};
use querytap_explain::{IndexSuggestion, Kind, Plan, findings};
use serde::Serialize;

use crate::Core;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdviceShape {
    pub fingerprint: String,
    pub calls: u64,
    pub total_us: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexAdvice {
    pub schema: Option<String>,
    pub table: String,
    pub columns: Vec<String>,
    pub sql: String,
    /// The shapes the index would help, slowest total first.
    pub shapes: Vec<AdviceShape>,
    pub total_us: u64,
    /// An existing index that starts with the same column but does not cover this one.
    pub overlapping: Option<ExistingIndex>,
    /// The existing index that already covers it. Such advice is listed apart.
    pub covered_by: Option<ExistingIndex>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexReport {
    /// Slowest total first.
    pub suggestions: Vec<IndexAdvice>,
    /// Suggestions an existing index already covers.
    pub covered: Vec<IndexAdvice>,
    /// Whether the existing indexes were read with the auto-EXPLAIN login.
    pub checked: bool,
    pub check_error: Option<String>,
}

impl Core {
    pub async fn index_suggestions(&self, listener: u64) -> Result<IndexReport, String> {
        let def = self
            .defs()
            .into_iter()
            .find(|d| d.id == listener)
            .ok_or("This listener no longer exists.")?;
        let engine = def.engine;
        let (plans, totals, config) = {
            let store = self.store();
            (
                store.latest_plans(listener).map_err(|e| e.to_string())?,
                store.shape_totals(listener).map_err(|e| e.to_string())?,
                store.auto_explain(listener).map_err(|e| e.to_string())?,
            )
        };
        let mut found: Vec<(IndexSuggestion, String)> = Vec::new();
        for (fingerprint, value) in plans {
            let Ok(plan) = serde_json::from_value::<Plan>(value) else {
                continue;
            };
            // Recomputed, so plans kept before suggestions had columns count too.
            for f in findings(&plan) {
                if let (Kind::FullScan, Some(index)) = (f.kind, f.index) {
                    found.push((index, fingerprint.clone()));
                }
            }
        }
        let suggestions: Vec<IndexSuggestion> = found.iter().map(|(s, _)| s.clone()).collect();
        let merged = merge(&suggestions);

        let mut report = IndexReport::default();
        let mut existing: BTreeMap<(Option<String>, String), Vec<ExistingIndex>> = BTreeMap::new();
        let password = crate::autoexplain::password(self.secrets.as_ref(), listener)?;
        if let Some(password) = password.filter(|_| config.enabled && !config.user.is_empty()) {
            let target = crate::explain::target(def, config.user, config.database, password)?;
            report.checked = true;
            for m in &merged {
                let key = (m.index.schema.clone(), m.index.table.clone());
                if existing.contains_key(&key) {
                    continue;
                }
                match table_indexes(engine, &target, key.0.as_deref(), &key.1).await {
                    Ok(list) => {
                        existing.insert(key, list);
                    }
                    Err(e) => {
                        report.checked = false;
                        report.check_error = Some(e.to_string());
                        break;
                    }
                }
            }
        }

        for m in merged {
            let mut shapes: Vec<AdviceShape> = Vec::new();
            for i in &m.sources {
                let fingerprint = &found[*i].1;
                if shapes.iter().any(|s| &s.fingerprint == fingerprint) {
                    continue;
                }
                let (calls, total_us) = totals.get(fingerprint).copied().unwrap_or_default();
                shapes.push(AdviceShape {
                    fingerprint: fingerprint.clone(),
                    calls,
                    total_us,
                });
            }
            shapes.sort_by_key(|a| std::cmp::Reverse(a.total_us));
            let have = existing
                .get(&(m.index.schema.clone(), m.index.table.clone()))
                .map(Vec::as_slice)
                .unwrap_or_default();
            let advice = IndexAdvice {
                sql: m.index.sql(engine),
                total_us: shapes.iter().map(|s| s.total_us).sum(),
                covered_by: covering(have, &m.index).cloned(),
                overlapping: overlapping(have, &m.index).cloned(),
                schema: m.index.schema,
                table: m.index.table,
                columns: m.index.columns,
                shapes,
            };
            if advice.covered_by.is_some() {
                report.covered.push(advice);
            } else {
                report.suggestions.push(advice);
            }
        }
        report
            .suggestions
            .sort_by_key(|a| std::cmp::Reverse(a.total_us));
        Ok(report)
    }
}
