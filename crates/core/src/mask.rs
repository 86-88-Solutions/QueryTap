//! What a viewer sees: stored values masked again with the server's rules, or the default rules
//! when masking is off, so raw values never reach a viewer.

use std::collections::HashMap;
use std::sync::Arc;

use crate::Core;
use querytap_proxy::{Capture, CaptureLevel, Engine, MaskConfig, MaskMode, parse_tags};
use querytap_store::{QueryFilter, QueryRecord, TagStats};
use serde_json::Value;

/// What the saved or draft `masking` rules would store for a statement, for the test box.
/// The statement is read with `listener`'s engine and scope.
pub fn test(
    core: &Core,
    masking: &MaskConfig,
    sql: &str,
    params: Vec<Option<String>>,
    listener: Option<u64>,
) -> Result<querytap_proxy::MaskTrace, String> {
    masking.validate()?;
    let mut masking = masking.clone();
    masking.hash_key = core.store().masking().map_err(|e| e.to_string())?.hash_key;
    let engine = listener
        .and_then(|id| core.defs().into_iter().find(|d| d.id == id))
        .map(|d| d.engine)
        .unwrap_or_default();
    let capture = Capture::for_listener(CaptureLevel::Parameters, &masking, listener)?;
    Ok(capture.trace(engine, sql, params))
}

/// Masks every stored query again with the saved rules, each with its listener's scope.
pub fn apply_to_stored(core: &Core) -> Result<querytap_store::Rewritten, String> {
    let masking = core.store().masking().map_err(|e| e.to_string())?;
    let defs = core.defs();
    let mut captures: HashMap<u64, Arc<Capture>> = HashMap::new();
    for def in &defs {
        captures.insert(
            def.id,
            Capture::for_listener(CaptureLevel::Responses, &masking, Some(def.id))?,
        );
    }
    // Queries of deleted listeners get the rules for every listener.
    let fallback = Capture::new(CaptureLevel::Responses, &masking)?;
    let engines = defs.iter().map(|d| (d.id, d.engine)).collect();
    core.store()
        .rewrite_masked(
            |listener| captures.get(&listener).unwrap_or(&fallback).clone(),
            &engines,
        )
        .map_err(|e| e.to_string())
}

pub struct ViewerMask {
    capture: Arc<Capture>,
    engines: HashMap<u64, Engine>,
}

impl ViewerMask {
    pub fn new(core: &Core) -> Result<Self, String> {
        let mut rules = core.store().masking().map_err(|e| e.to_string())?;
        if rules.mode == MaskMode::Off {
            rules = MaskConfig::default();
        }
        Ok(Self {
            capture: Capture::new(CaptureLevel::Responses, &rules)?,
            engines: core.defs().into_iter().map(|d| (d.id, d.engine)).collect(),
        })
    }

    pub fn record(&self, mut r: QueryRecord) -> QueryRecord {
        let engine = self.engines.get(&r.listener).copied().unwrap_or_default();
        let (sql, params, response) = self.capture.remask(
            engine,
            &r.sql,
            std::mem::take(&mut r.params),
            &r.param_names,
            r.response.take(),
        );
        r.tags = parse_tags(&sql);
        r.sql = sql.into();
        if params.is_empty() {
            r.param_names.clear();
        }
        r.params = params;
        r.response = response;
        if let Some(error) = &mut r.error {
            error.message = self.text(&error.message);
        }
        for issue in &mut r.issues {
            issue.detail = self.text(&issue.detail);
        }
        r
    }

    /// Text that may quote SQL, such as an issue detail.
    pub fn text(&self, text: &str) -> String {
        self.capture.mask_sql(text)
    }

    /// A request tag value, masked the way it is in captured statements.
    pub fn tag_value(&self, key: &str, value: &str) -> String {
        let sql = format!("select 1 /*{}='{}'*/", encode(key), encode(value));
        parse_tags(&self.text(&sql))
            .into_iter()
            .next()
            .map_or_else(|| "***".into(), |t| t.value)
    }

    /// Every string in a JSON value, such as a plan whose filters quote literals.
    pub fn json(&self, value: Value) -> Value {
        match value {
            Value::String(s) => Value::String(self.text(&s)),
            Value::Array(items) => Value::Array(items.into_iter().map(|v| self.json(v)).collect()),
            Value::Object(map) => {
                Value::Object(map.into_iter().map(|(k, v)| (k, self.json(v))).collect())
            }
            other => other,
        }
    }
}

/// URL-encodes everything but unreserved characters, as tag comments carry them.
fn encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Tag totals as a viewer sees them: values masked, and rows whose values mask the same merged.
pub fn viewer_tag_stats(mask: &ViewerMask, key: &str, stats: Vec<TagStats>) -> Vec<TagStats> {
    let mut merged: Vec<TagStats> = Vec::with_capacity(stats.len());
    for mut s in stats {
        s.value = mask.tag_value(key, &s.value);
        match merged.iter_mut().find(|m| m.value == s.value) {
            Some(m) => {
                m.calls += s.calls;
                m.total_us += s.total_us;
                m.mean_us = m.total_us / m.calls.max(1);
                m.p95_us = m.p95_us.max(s.p95_us);
                m.max_us = m.max_us.max(s.max_us);
                m.errors += s.errors;
                m.shapes += s.shapes;
                m.last_seen_ms = m.last_seen_ms.max(s.last_seen_ms);
            }
            None => merged.push(s),
        }
    }
    merged
}

/// Most stored queries a viewer's text search reads.
const VIEWER_SCAN: usize = 20_000;

/// Queries as a viewer sees them. A text search matches the masked text, so a viewer can't
/// probe for masked values.
pub fn viewer_queries(
    core: &Core,
    mask: &ViewerMask,
    mut filter: QueryFilter,
) -> querytap_store::Result<Vec<QueryRecord>> {
    let Some(text) = filter.text.take().filter(|t| !t.is_empty()) else {
        let records = core.store().queries(&filter)?;
        return Ok(records.into_iter().map(|r| mask.record(r)).collect());
    };
    let text = text.to_lowercase();
    let want = if filter.limit == 0 {
        1000
    } else {
        filter.limit
    };
    filter.limit = 1000;
    let mut found = Vec::new();
    let mut scanned = 0;
    loop {
        let page = core.store().queries(&filter)?;
        let Some(oldest) = page.last().map(|r| r.id) else {
            break;
        };
        let full = page.len() == filter.limit;
        scanned += page.len();
        for record in page {
            let record = mask.record(record);
            if record.sql.to_lowercase().contains(&text) {
                found.push(record);
                if found.len() == want {
                    return Ok(found);
                }
            }
        }
        if !full || scanned >= VIEWER_SCAN {
            break;
        }
        filter.before = Some(oldest);
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mask() -> ViewerMask {
        ViewerMask {
            capture: Capture::new(CaptureLevel::Responses, &MaskConfig::default()).unwrap(),
            engines: HashMap::new(),
        }
    }

    fn tag(value: &str, calls: u64) -> TagStats {
        TagStats {
            value: value.into(),
            calls,
            total_us: calls * 100,
            mean_us: 100,
            p95_us: 100,
            max_us: 100,
            errors: 0,
            shapes: 1,
            last_seen_ms: calls,
        }
    }

    #[test]
    fn masks_tag_values_and_merges_the_same_mask() {
        let mask = mask();
        assert_eq!(mask.tag_value("route", "/orders/show"), "/orders/show");
        let stats = vec![
            tag("/orders", 5),
            tag("4111 1111 1111 1111", 2),
            tag("4000 0000 0000 0002", 1),
        ];
        let seen = viewer_tag_stats(&mask, "user", stats);
        assert_eq!(seen.len(), 2);
        assert_eq!(seen[0].value, "/orders");
        assert_eq!(seen[1].value, "***");
        assert_eq!(
            (seen[1].calls, seen[1].shapes, seen[1].total_us),
            (3, 2, 300)
        );
    }
}
