use std::collections::HashMap;
use std::ops::ControlFlow;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sqlparser::ast::{ObjectNamePart, Visit, Visitor};
use sqlparser::dialect::PostgreSqlDialect;
use sqlparser::parser::Parser;

use crate::{Rule, Rules};

/// Settings that replace some of the global rule settings, keyed by the camelCase names of
/// `Rules`, such as `{"slowQueryMs": 500, "selectStar": false}`.
pub type RulesOverride = Map<String, Value>;

/// Tables a rule ignores. A name without a schema matches that table in every schema.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Exclusion {
    pub rule: Rule,
    pub table: String,
}

/// How the person tuned the rules beyond the global settings.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Tuning {
    /// Rule settings per listener id. Anything not set falls back to the global settings.
    pub listeners: HashMap<u64, RulesOverride>,
    /// Query fingerprints whose issues are hidden and not recorded.
    pub muted: Vec<String>,
    pub exclusions: Vec<Exclusion>,
}

impl Rules {
    /// These rules with the override applied. A key or value that does not fit is ignored.
    pub fn with_override(&self, over: &RulesOverride) -> Rules {
        let Ok(Value::Object(mut merged)) = serde_json::to_value(self) else {
            return *self;
        };
        for (key, value) in over {
            if merged.get(key).is_some_and(|old| same_kind(old, value)) {
                merged.insert(key.clone(), value.clone());
            }
        }
        serde_json::from_value(Value::Object(merged)).unwrap_or(*self)
    }
}

fn same_kind(a: &Value, b: &Value) -> bool {
    matches!(
        (a, b),
        (Value::Bool(_), Value::Bool(_)) | (Value::Number(_), Value::Number(_))
    )
}

impl Tuning {
    pub fn is_muted(&self, fingerprint: &str) -> bool {
        self.muted.iter().any(|m| m == fingerprint)
    }

    pub fn excludes(&self, rule: Rule) -> bool {
        self.exclusions.iter().any(|e| e.rule == rule)
    }

    /// Whether `rule` is excluded for any of the tables the query touches.
    pub fn is_excluded(&self, rule: Rule, tables: &[String]) -> bool {
        self.exclusions.iter().filter(|e| e.rule == rule).any(|e| {
            let wanted = e.table.trim().to_lowercase();
            tables.iter().any(|t| {
                *t == wanted
                    || (!wanted.contains('.') && t.rsplit('.').next() == Some(wanted.as_str()))
            })
        })
    }
}

/// Lower-case names of the tables a query reads or writes, as written, with the schema when
/// there is one. Includes tables in subqueries and CTEs.
pub fn tables(sql: &str) -> Vec<String> {
    let mut found = Tables(Vec::new());
    if let Ok(statements) = Parser::parse_sql(&PostgreSqlDialect {}, sql) {
        for statement in &statements {
            let _ = statement.visit(&mut found);
        }
    }
    found.0
}

struct Tables(Vec<String>);

impl Visitor for Tables {
    type Break = ();

    fn pre_visit_relation(&mut self, relation: &sqlparser::ast::ObjectName) -> ControlFlow<()> {
        let name = relation
            .0
            .iter()
            .filter_map(ObjectNamePart::as_ident)
            .map(|i| i.value.to_lowercase())
            .collect::<Vec<_>>()
            .join(".");
        self.0.push(name);
        ControlFlow::Continue(())
    }
}
