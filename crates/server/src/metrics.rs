//! `GET /metrics` in the Prometheus text format. Counters start at zero when the server starts.
//! It needs a token, like the API, unless `[metrics] public = true`.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Mutex;

use querytap_store::{QueryRecord, is_marker};

/// Upper bounds of the duration histogram, in seconds.
const BUCKETS: [f64; 12] = [
    0.001, 0.005, 0.01, 0.025, 0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0,
];

#[derive(Default)]
struct Listener {
    queries: u64,
    errors: u64,
    /// Counts per bucket, not cumulative. The last slot is above the highest bound.
    buckets: [u64; BUCKETS.len() + 1],
    seconds: f64,
}

#[derive(Default)]
struct Counts {
    listeners: BTreeMap<u64, Listener>,
    /// Issues per listener and rule.
    issues: BTreeMap<(u64, String), u64>,
}

/// Counts what the store writer stores.
#[derive(Default)]
pub struct Metrics(Mutex<Counts>);

impl Metrics {
    pub fn record(&self, records: &[QueryRecord]) {
        let mut counts = self.0.lock().unwrap_or_else(|e| e.into_inner());
        for r in records {
            for issue in &r.issues {
                let rule = serde_json::to_value(issue.rule)
                    .ok()
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_default();
                *counts.issues.entry((r.listener, rule)).or_default() += 1;
            }
            if is_marker(&r.sql) {
                continue;
            }
            let listener = counts.listeners.entry(r.listener).or_default();
            listener.queries += 1;
            if r.error.is_some() {
                listener.errors += 1;
            }
            let seconds = r.duration_us as f64 / 1_000_000.0;
            listener.seconds += seconds;
            let slot = BUCKETS
                .iter()
                .position(|b| seconds <= *b)
                .unwrap_or(BUCKETS.len());
            listener.buckets[slot] += 1;
        }
    }
}

/// Escapes a label value.
fn label(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

fn header(out: &mut String, name: &str, kind: &str, help: &str) {
    let _ = writeln!(out, "# HELP {name} {help}");
    let _ = writeln!(out, "# TYPE {name} {kind}");
}

/// What one scrape returns.
pub struct Snapshot<'a> {
    pub version: &'a str,
    /// Id, name, engine, running and open connections of each listener.
    pub listeners: Vec<(u64, String, String, bool, usize)>,
    pub dropped_events: u64,
    pub store_bytes: Option<u64>,
    pub event_clients: usize,
    pub event_lagged: u64,
    /// API tokens that expire within a week.
    pub tokens_expiring: usize,
}

impl Metrics {
    pub fn render(&self, s: &Snapshot) -> String {
        let counts = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let names: BTreeMap<u64, String> = s
            .listeners
            .iter()
            .map(|(id, name, ..)| (*id, label(name)))
            .collect();
        let name_of = |id: u64| names.get(&id).cloned().unwrap_or_else(|| id.to_string());
        let mut out = String::new();

        header(
            &mut out,
            "querytap_build_info",
            "gauge",
            "The querytapd version.",
        );
        let _ = writeln!(
            out,
            "querytap_build_info{{version=\"{}\"}} 1",
            label(s.version)
        );

        header(
            &mut out,
            "querytap_listener_up",
            "gauge",
            "1 when the listener runs.",
        );
        for (_, name, engine, up, _) in &s.listeners {
            let _ = writeln!(
                out,
                "querytap_listener_up{{listener=\"{}\",engine=\"{}\"}} {}",
                label(name),
                label(engine),
                u8::from(*up)
            );
        }
        header(
            &mut out,
            "querytap_listener_connections",
            "gauge",
            "Client connections open through the listener.",
        );
        for (_, name, _, _, connections) in &s.listeners {
            let _ = writeln!(
                out,
                "querytap_listener_connections{{listener=\"{}\"}} {connections}",
                label(name)
            );
        }

        header(
            &mut out,
            "querytap_queries_total",
            "counter",
            "Queries captured and stored.",
        );
        for (id, l) in &counts.listeners {
            let _ = writeln!(
                out,
                "querytap_queries_total{{listener=\"{}\"}} {}",
                name_of(*id),
                l.queries
            );
        }
        header(
            &mut out,
            "querytap_query_errors_total",
            "counter",
            "Queries the database answered with an error.",
        );
        for (id, l) in &counts.listeners {
            let _ = writeln!(
                out,
                "querytap_query_errors_total{{listener=\"{}\"}} {}",
                name_of(*id),
                l.errors
            );
        }
        header(
            &mut out,
            "querytap_query_duration_seconds",
            "histogram",
            "How long queries took, from the proxy's view.",
        );
        for (id, l) in &counts.listeners {
            let name = name_of(*id);
            let mut total = 0;
            for (bound, count) in BUCKETS.iter().zip(l.buckets) {
                total += count;
                let _ = writeln!(
                    out,
                    "querytap_query_duration_seconds_bucket{{listener=\"{name}\",le=\"{bound}\"}} {total}"
                );
            }
            total += l.buckets[BUCKETS.len()];
            let _ = writeln!(
                out,
                "querytap_query_duration_seconds_bucket{{listener=\"{name}\",le=\"+Inf\"}} {total}"
            );
            let _ = writeln!(
                out,
                "querytap_query_duration_seconds_sum{{listener=\"{name}\"}} {}",
                l.seconds
            );
            let _ = writeln!(
                out,
                "querytap_query_duration_seconds_count{{listener=\"{name}\"}} {total}"
            );
        }
        header(
            &mut out,
            "querytap_issues_total",
            "counter",
            "Issues the detection rules found.",
        );
        for ((id, rule), count) in &counts.issues {
            let _ = writeln!(
                out,
                "querytap_issues_total{{listener=\"{}\",rule=\"{}\"}} {count}",
                name_of(*id),
                label(rule)
            );
        }

        header(
            &mut out,
            "querytap_dropped_events_total",
            "counter",
            "Captured events dropped because the store writer fell behind.",
        );
        let _ = writeln!(out, "querytap_dropped_events_total {}", s.dropped_events);
        if let Some(bytes) = s.store_bytes {
            header(
                &mut out,
                "querytap_store_bytes",
                "gauge",
                "Bytes the capture store uses on disk.",
            );
            let _ = writeln!(out, "querytap_store_bytes {bytes}");
        }
        header(
            &mut out,
            "querytap_event_clients",
            "gauge",
            "Clients connected to the live event stream.",
        );
        let _ = writeln!(out, "querytap_event_clients {}", s.event_clients);
        header(
            &mut out,
            "querytap_event_lagged_total",
            "counter",
            "Times an event stream client fell behind and was told it lagged.",
        );
        let _ = writeln!(out, "querytap_event_lagged_total {}", s.event_lagged);
        header(
            &mut out,
            "querytap_token_expiring",
            "gauge",
            "API tokens that expire within 7 days.",
        );
        let _ = writeln!(out, "querytap_token_expiring {}", s.tokens_expiring);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::label;

    #[test]
    fn escapes_label_values() {
        assert_eq!(label("a\"b\\c\nd"), "a\\\"b\\\\c\\nd");
    }
}
