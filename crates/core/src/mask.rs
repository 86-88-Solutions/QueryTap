//! What a viewer sees: stored values masked again with the server's rules, or the default rules
//! when masking is off, so raw values never reach a viewer.

use std::collections::HashMap;
use std::sync::Arc;

use crate::Core;
use querytap_proxy::{Capture, CaptureLevel, Engine, MaskConfig, MaskMode, parse_tags};
use querytap_store::{QueryFilter, QueryRecord};
use serde_json::Value;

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
            r.response.take(),
        );
        r.tags = parse_tags(&sql);
        r.sql = sql.into();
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
