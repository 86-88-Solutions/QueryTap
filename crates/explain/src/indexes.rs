//! The indexes a table already has, and how they compare with a suggestion.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::findings::{Finding, Kind};
use crate::mysql::client::Client as MySqlClient;
use crate::suggest::{IndexSuggestion, MAX_INCLUDE, quote_mssql};
use crate::{Engine, Error, Target};

const TIMEOUT: Duration = Duration::from_secs(10);
/// The most columns a merged suggestion gets.
pub const MAX_MERGED_COLUMNS: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExistingIndex {
    pub name: String,
    /// In index order. An expression shows as `(expression)`.
    pub columns: Vec<String>,
    /// Other columns it stores. A clustered index stores them all.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub include: Vec<String>,
}

fn same(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// Whether the leading columns of an index are the suggested ones, in order.
fn same_key(existing: &ExistingIndex, suggestion: &IndexSuggestion) -> bool {
    existing.columns.len() >= suggestion.columns.len()
        && existing
            .columns
            .iter()
            .zip(&suggestion.columns)
            .all(|(a, b)| same(a, b))
}

/// The existing index that already serves `suggestion`: it has the key, and every column the
/// suggestion includes.
pub fn covering<'a>(
    existing: &'a [ExistingIndex],
    suggestion: &IndexSuggestion,
) -> Option<&'a ExistingIndex> {
    existing.iter().find(|e| {
        same_key(e, suggestion)
            && suggestion
                .include
                .iter()
                .all(|c| e.columns.iter().chain(&e.include).any(|have| same(have, c)))
    })
}

/// An existing index that starts with the same column as `suggestion` but does not cover it. One
/// that lacks only included columns comes first.
pub fn overlapping<'a>(
    existing: &'a [ExistingIndex],
    suggestion: &IndexSuggestion,
) -> Option<&'a ExistingIndex> {
    let lead = suggestion.columns.first()?;
    existing
        .iter()
        .find(|e| same_key(e, suggestion))
        .or_else(|| {
            existing
                .iter()
                .find(|e| e.columns.first().is_some_and(|c| same(c, lead)))
        })
}

fn describe(index: &ExistingIndex) -> String {
    format!("{} ({})", index.name, index.columns.join(", "))
}

/// Checks a plan's finding against the table's indexes. A covered suggestion is
/// dropped and the detail says why the index was likely not used; an index that starts the same
/// way is named next to the suggestion.
pub fn check_finding(engine: Engine, finding: &mut Finding, existing: &[ExistingIndex]) {
    let Some(index) = &finding.index else {
        return;
    };
    if let Some(e) = covering(existing, index) {
        if finding.kind == Kind::FullScan {
            let refresh = match engine {
                Engine::SqlServer => "UPDATE STATISTICS",
                _ => "ANALYZE",
            };
            finding.detail = format!(
                "Full scan of {}, which already has index {}. The planner chose not to use it: \
                 the filter likely matches a large share of the rows, or the statistics are \
                 stale (run {refresh} on the table).",
                index.table,
                describe(e)
            );
        }
        finding.suggestion = None;
        finding.index = None;
    } else if let Some(e) = existing.iter().find(|e| same_key(e, index)) {
        finding.detail.push_str(&format!(
            " Or add{} to the existing index {}.",
            index.include_sql(),
            describe(e)
        ));
    } else if let Some(e) = overlapping(existing, index) {
        finding.detail.push_str(&format!(
            " The existing index {} starts with the same column but does not cover the others.",
            describe(e)
        ));
    }
}

/// Checks the findings of a plan that suggest an index against the indexes their tables have. A failed
/// lookup leaves the findings as they are.
pub async fn check_findings(engine: Engine, target: &Target, findings: &mut [Finding]) {
    for f in findings.iter_mut() {
        let Some(index) = f.index.clone() else {
            continue;
        };
        if let Ok(existing) =
            table_indexes(engine, target, index.schema.as_deref(), &index.table).await
        {
            check_finding(engine, f, &existing);
        }
    }
}

/// One suggestion that serves several query shapes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Merged {
    pub index: IndexSuggestion,
    /// Indexes into the input of [`merge`].
    pub sources: Vec<usize>,
}

/// Merges suggestions for the same table. One whose columns start another's is served by it;
/// two that start with the same column become one index with the other columns after it.
pub fn merge(suggestions: &[IndexSuggestion]) -> Vec<Merged> {
    let mut order: Vec<usize> = (0..suggestions.len()).collect();
    // Longest first, so shorter ones fold into them.
    order.sort_by(|a, b| {
        suggestions[*b]
            .columns
            .len()
            .cmp(&suggestions[*a].columns.len())
            .then(a.cmp(b))
    });
    let mut out: Vec<Merged> = Vec::new();
    for i in order {
        let s = &suggestions[i];
        let target = out.iter_mut().find(|m| {
            m.index.table == s.table
                && m.index.schema == s.schema
                && m.index
                    .columns
                    .first()
                    .zip(s.columns.first())
                    .is_some_and(|(a, b)| same(a, b))
        });
        match target {
            Some(m) => {
                for c in &s.columns {
                    if m.index.columns.len() >= MAX_MERGED_COLUMNS {
                        break;
                    }
                    if !m.index.columns.iter().any(|x| same(x, c)) {
                        m.index.columns.push(c.clone());
                    }
                }
                let mut include = m.index.include.clone();
                for c in &s.include {
                    if !include.iter().any(|x| same(x, c)) {
                        include.push(c.clone());
                    }
                }
                include.retain(|c| !m.index.columns.iter().any(|x| same(x, c)));
                if include.len() <= MAX_INCLUDE {
                    m.index.include = include;
                }
                m.sources.push(i);
            }
            None => out.push(Merged {
                index: s.clone(),
                sources: vec![i],
            }),
        }
    }
    for m in &mut out {
        m.sources.sort_unstable();
    }
    out
}

const PG_INDEXES: &str = "
    select i.relname::text,
           array_agg(coalesce(a.attname::text, '(expression)') order by k.n)
    from pg_index x
    join pg_class t on t.oid = x.indrelid
    join pg_namespace ns on ns.oid = t.relnamespace
    join pg_class i on i.oid = x.indexrelid
    cross join lateral unnest(x.indkey::int2[]) with ordinality k(attnum, n)
    left join pg_attribute a on a.attrelid = t.oid and a.attnum = k.attnum and k.attnum > 0
    where t.relname = $1
      and (($2::text is null and pg_table_is_visible(t.oid)) or ns.nspname = $2)
      and x.indisvalid and x.indpred is null
      and k.n <= x.indnkeyatts
    group by i.relname
    order by i.relname";

const MSSQL_INDEXES: &str = "
    SELECT i.name,
        (SELECT STRING_AGG(CAST(c.name AS nvarchar(max)), NCHAR(10))
                WITHIN GROUP (ORDER BY ic.key_ordinal)
         FROM sys.index_columns ic
         JOIN sys.columns c ON c.object_id = ic.object_id AND c.column_id = ic.column_id
         WHERE ic.object_id = i.object_id AND ic.index_id = i.index_id AND ic.key_ordinal > 0),
        (SELECT STRING_AGG(CAST(c.name AS nvarchar(max)), NCHAR(10))
         FROM sys.columns c
         WHERE c.object_id = i.object_id
           AND (i.type = 1 OR EXISTS (
               SELECT 1 FROM sys.index_columns ic
               WHERE ic.object_id = i.object_id AND ic.index_id = i.index_id
                 AND ic.column_id = c.column_id AND ic.is_included_column = 1)))
    FROM sys.indexes i
    WHERE i.object_id = OBJECT_ID(N'{table}') AND i.type IN (1, 2)
      AND i.is_disabled = 0 AND i.is_hypothetical = 0 AND i.has_filter = 0
    ORDER BY i.name";

fn mysql_literal(value: &str) -> String {
    format!("'{}'", value.replace('\\', "\\\\").replace('\'', "''"))
}

/// The valid, non-partial indexes of a table, read with `target`'s login. Only reads the
/// catalog.
pub async fn table_indexes(
    engine: Engine,
    target: &Target,
    schema: Option<&str>,
    table: &str,
) -> Result<Vec<ExistingIndex>, Error> {
    tokio::time::timeout(TIMEOUT * 2, async {
        match engine {
            Engine::Postgres => {
                let client = tokio::time::timeout(
                    TIMEOUT,
                    crate::postgres::connect_as(target, "QueryTap indexes"),
                )
                .await
                .map_err(|_| Error::new("The database did not answer in time."))??;
                let rows = client
                    .query(
                        PG_INDEXES,
                        &[
                            &table,
                            &schema as &(dyn tokio_postgres::types::ToSql + Sync),
                        ],
                    )
                    .await
                    .map_err(|e| Error::new(e.to_string()))?;
                Ok(rows
                    .iter()
                    .map(|r| ExistingIndex {
                        name: r.get(0),
                        columns: r.get(1),
                        include: Vec::new(),
                    })
                    .collect())
            }
            Engine::SqlServer => {
                let mut client = crate::mssql::connect(target, "QueryTap indexes").await?;
                let name = match schema {
                    Some(schema) => format!("{}.{}", quote_mssql(schema), quote_mssql(table)),
                    None => quote_mssql(table),
                };
                let sql = MSSQL_INDEXES.replace("{table}", &name.replace('\'', "''"));
                let sets = client
                    .query(&sql, |_| true)
                    .await
                    .map_err(|e| Error::new(e.message))?;
                let split = |text: Option<String>| -> Vec<String> {
                    text.map(|t| t.split('\n').map(str::to_owned).collect())
                        .unwrap_or_default()
                };
                Ok(sets
                    .into_iter()
                    .flat_map(|s| s.rows)
                    .filter_map(|r| {
                        let mut r = r.into_iter();
                        Some(ExistingIndex {
                            name: r.next()??,
                            columns: split(r.next()?),
                            include: split(r.next()?),
                        })
                    })
                    .collect())
            }
            Engine::MySql => {
                let mut client = tokio::time::timeout(TIMEOUT, MySqlClient::connect(target))
                    .await
                    .map_err(|_| Error::new("The database did not answer in time."))??;
                let schema = schema.map_or("DATABASE()".to_owned(), mysql_literal);
                let rows = client
                    .query(&format!(
                        "SELECT INDEX_NAME, GROUP_CONCAT(COALESCE(COLUMN_NAME, '(expression)') \
                         ORDER BY SEQ_IN_INDEX SEPARATOR '\\n') \
                         FROM information_schema.STATISTICS \
                         WHERE TABLE_SCHEMA = {schema} AND TABLE_NAME = {} \
                         GROUP BY INDEX_NAME ORDER BY INDEX_NAME",
                        mysql_literal(table)
                    ))
                    .await?;
                Ok(rows
                    .into_iter()
                    .filter_map(|r| {
                        let mut r = r.into_iter();
                        let name = r.next()??;
                        let columns = r.next()??;
                        Some(ExistingIndex {
                            name,
                            columns: columns.split('\n').map(str::to_owned).collect(),
                            include: Vec::new(),
                        })
                    })
                    .collect())
            }
        }
    })
    .await
    .map_err(|_| Error::new("The database did not answer in time."))?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(table: &str, cols: &[&str]) -> IndexSuggestion {
        IndexSuggestion {
            schema: None,
            table: table.into(),
            columns: cols.iter().map(|c| (*c).into()).collect(),
            include: Vec::new(),
        }
    }

    fn e(name: &str, cols: &[&str]) -> ExistingIndex {
        ExistingIndex {
            name: name.into(),
            columns: cols.iter().map(|c| (*c).into()).collect(),
            include: Vec::new(),
        }
    }

    #[test]
    fn an_index_covers_a_suggestion_it_starts_with() {
        let existing = [e("a", &["customer_id"]), e("b", &["status", "total", "id"])];
        assert_eq!(
            covering(&existing, &s("t", &["status", "total"]))
                .unwrap()
                .name,
            "b"
        );
        assert_eq!(covering(&existing, &s("t", &["STATUS"])).unwrap().name, "b");
        assert!(covering(&existing, &s("t", &["total", "status"])).is_none());
        assert!(covering(&existing, &s("t", &["status", "created_at"])).is_none());
        assert_eq!(
            overlapping(&existing, &s("t", &["status", "created_at"]))
                .unwrap()
                .name,
            "b"
        );
    }

    #[test]
    fn shapes_with_the_same_leading_column_get_one_suggestion() {
        let merged = merge(&[
            s("orders", &["status"]),
            s("orders", &["customer_id"]),
            s("orders", &["status", "total"]),
            s("items", &["status"]),
            s("orders", &["status", "created_at"]),
        ]);
        let cols: Vec<_> = merged
            .iter()
            .map(|m| {
                (
                    m.index.table.as_str(),
                    m.index.columns.join(","),
                    m.sources.clone(),
                )
            })
            .collect();
        assert_eq!(
            cols,
            [
                (
                    "orders",
                    "status,total,created_at".to_owned(),
                    vec![0, 2, 4]
                ),
                ("orders", "customer_id".to_owned(), vec![1]),
                ("items", "status".to_owned(), vec![3]),
            ]
        );
    }

    #[test]
    fn a_covered_full_scan_says_why_instead_of_suggesting() {
        let mut f = Finding {
            kind: Kind::FullScan,
            detail: "Full scan of orders.".into(),
            suggestion: Some("CREATE INDEX ON orders (status);".into()),
            index: Some(s("orders", &["status"])),
            node: 0,
        };
        check_finding(
            Engine::Postgres,
            &mut f,
            &[e("orders_status_idx", &["status"])],
        );
        assert!(f.suggestion.is_none() && f.index.is_none());
        assert!(
            f.detail
                .contains("already has index orders_status_idx (status)"),
            "{}",
            f.detail
        );
    }

    #[test]
    fn included_columns_count() {
        let wanted = IndexSuggestion {
            include: vec!["note".into()],
            ..s("orders", &["status"])
        };
        let have = |include: &[&str]| ExistingIndex {
            include: include.iter().map(|c| (*c).into()).collect(),
            ..e("by_status", &["status", "id"])
        };
        assert!(covering(&[have(&["Note"])], &wanted).is_some());
        assert!(covering(&[have(&[])], &wanted).is_none());

        let mut f = Finding {
            kind: Kind::KeyLookup,
            detail: "Key Lookup.".into(),
            suggestion: Some(String::new()),
            index: Some(wanted.clone()),
            node: 0,
        };
        check_finding(Engine::SqlServer, &mut f, &[have(&[])]);
        assert_eq!(
            f.detail,
            "Key Lookup. Or add INCLUDE ([note]) to the existing index by_status (status, id)."
        );

        let more = IndexSuggestion {
            include: vec!["note".into(), "code".into()],
            ..s("orders", &["status", "total"])
        };
        let merged = merge(&[wanted, more]);
        assert_eq!(merged[0].index.columns, ["status", "total"]);
        assert_eq!(merged[0].index.include, ["note", "code"]);
    }
}
