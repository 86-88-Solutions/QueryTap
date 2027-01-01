//! Index suggestions across the query shapes of a listener, from the plans auto-EXPLAIN and
//! Explain kept. QueryTap only shows the SQL; it never creates an index.

use std::collections::BTreeMap;

use querytap_explain::indexes::{ExistingIndex, covering, merge, overlapping, table_indexes};
use querytap_explain::whatif::{WhatIf, what_if};
use querytap_explain::{Engine, IndexSuggestion, Plan, findings};
use serde::Serialize;

use crate::Core;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdviceShape {
    pub fingerprint: String,
    pub calls: u64,
    pub total_us: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexAdvice {
    pub schema: Option<String>,
    pub table: String,
    pub columns: Vec<String>,
    pub include: Vec<String>,
    pub sql: String,
    /// The shapes the index would help, slowest total first.
    pub shapes: Vec<AdviceShape>,
    pub total_us: u64,
    /// An existing index that starts with the same column but does not cover this one.
    pub overlapping: Option<ExistingIndex>,
    /// The existing index that already covers it. Such advice is listed apart.
    pub covered_by: Option<ExistingIndex>,
    /// The planner's view with the index as a HypoPG hypothetical index.
    pub what_if: Option<AdviceWhatIf>,
}

/// One shape planned without and with the suggested index.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ShapeCost {
    pub fingerprint: String,
    pub before: Option<f64>,
    pub after: Option<f64>,
    pub uses_index: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AdviceWhatIf {
    /// Summed over the shapes that planned both ways.
    pub before: f64,
    pub after: f64,
    pub shapes: Vec<ShapeCost>,
}

/// Whether suggestions were checked with HypoPG.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WhatIfState {
    /// No auto-EXPLAIN login to check with.
    #[default]
    NotChecked,
    /// MySQL, MariaDB and SQL Server have no hypothetical indexes.
    NotPostgres,
    /// The target database has no HypoPG extension.
    Unavailable,
    Checked,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexReport {
    /// Slowest total first.
    pub suggestions: Vec<IndexAdvice>,
    /// Suggestions an existing index already covers.
    pub covered: Vec<IndexAdvice>,
    /// Whether the existing indexes were read with the auto-EXPLAIN login.
    pub checked: bool,
    pub check_error: Option<String>,
    pub what_if: WhatIfState,
}

impl Core {
    pub async fn index_suggestions(&self, listener: u64) -> Result<IndexReport, String> {
        let def = self
            .defs()
            .into_iter()
            .find(|d| d.id == listener)
            .ok_or("This listener no longer exists.")?;
        let engine = def.engine;
        let (plans, totals, config, plan_sql) = {
            let store = self.store();
            (
                store.latest_plans(listener).map_err(|e| e.to_string())?,
                store.shape_totals(listener).map_err(|e| e.to_string())?,
                store.auto_explain(listener).map_err(|e| e.to_string())?,
                store.latest_plan_sql(listener).map_err(|e| e.to_string())?,
            )
        };
        let mut found: Vec<(IndexSuggestion, String)> = Vec::new();
        for (fingerprint, value) in plans {
            let Ok(plan) = serde_json::from_value::<Plan>(value) else {
                continue;
            };
            // Recomputed, so plans kept before suggestions had columns count too.
            for f in findings(&plan) {
                if let Some(index) = f.index {
                    found.push((index, fingerprint.clone()));
                }
            }
        }
        let suggestions: Vec<IndexSuggestion> = found.iter().map(|(s, _)| s.clone()).collect();
        let merged = merge(&suggestions);

        let mut report = IndexReport::default();
        let mut existing: BTreeMap<(Option<String>, String), Vec<ExistingIndex>> = BTreeMap::new();
        let password = crate::autoexplain::password(self.secrets.as_ref(), listener)?;
        let mut target = None;
        if let Some(password) = password.filter(|_| config.enabled && !config.user.is_empty()) {
            let login = crate::explain::target(def, config.user, config.database, password)?;
            let target = &*target.insert(login);
            report.checked = true;
            for m in &merged {
                let key = (m.index.schema.clone(), m.index.table.clone());
                if existing.contains_key(&key) {
                    continue;
                }
                match table_indexes(engine, target, key.0.as_deref(), &key.1).await {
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
                what_if: None,
                schema: m.index.schema,
                table: m.index.table,
                columns: m.index.columns,
                include: m.index.include,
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
        if let Some(target) = &target
            && report.check_error.is_none()
        {
            report.what_if =
                check_what_if(engine, target, &mut report.suggestions, &plan_sql).await;
        }
        Ok(report)
    }
}

/// Most suggestions checked with HypoPG per report, slowest first.
const WHAT_IF_LIMIT: usize = 20;

async fn check_what_if(
    engine: Engine,
    target: &querytap_explain::Target,
    suggestions: &mut [IndexAdvice],
    plan_sql: &std::collections::HashMap<String, String>,
) -> WhatIfState {
    if engine != Engine::Postgres {
        return WhatIfState::NotPostgres;
    }
    let mut state = WhatIfState::Checked;
    for advice in suggestions.iter_mut().take(WHAT_IF_LIMIT) {
        let shapes: Vec<&AdviceShape> = advice
            .shapes
            .iter()
            .filter(|s| plan_sql.contains_key(&s.fingerprint))
            .collect();
        if shapes.is_empty() {
            continue;
        }
        let queries: Vec<String> = shapes
            .iter()
            .map(|s| plan_sql[&s.fingerprint].clone())
            .collect();
        let index = IndexSuggestion {
            schema: advice.schema.clone(),
            table: advice.table.clone(),
            columns: advice.columns.clone(),
            include: Vec::new(),
        };
        let costs = match what_if(engine, target, &index, &queries).await {
            Ok(WhatIf::Checked(costs)) => costs,
            Ok(WhatIf::Unavailable) => return WhatIfState::Unavailable,
            Err(e) => vec![Err(e.to_string()); queries.len()],
        };
        let mut result = AdviceWhatIf {
            before: 0.0,
            after: 0.0,
            shapes: Vec::new(),
        };
        for (shape, cost) in shapes.into_iter().zip(costs) {
            result.shapes.push(match cost {
                Ok(c) => {
                    result.before += c.before;
                    result.after += c.after;
                    ShapeCost {
                        fingerprint: shape.fingerprint.clone(),
                        before: Some(c.before),
                        after: Some(c.after),
                        uses_index: c.uses_index,
                        error: None,
                    }
                }
                Err(e) => ShapeCost {
                    fingerprint: shape.fingerprint.clone(),
                    before: None,
                    after: None,
                    uses_index: false,
                    error: Some(e),
                },
            });
        }
        advice.what_if = Some(result);
        state = WhatIfState::Checked;
    }
    state
}
