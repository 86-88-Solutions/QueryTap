//! What a viewer sees: stored values masked again with the server's rules, or the default rules
//! when masking is off, so raw values never reach a viewer.

use std::collections::HashMap;
use std::sync::Arc;

use querytap_core::Core;
use querytap_proxy::{Capture, CaptureLevel, Engine, MaskConfig, MaskMode, parse_tags};
use querytap_store::QueryRecord;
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
