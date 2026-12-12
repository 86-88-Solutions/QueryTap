use crate::Blocking;

const MAX_SQL_CHARS: usize = 500;

/// A session that holds up another one, as the detail text shows it. `connection` is the
/// captured connection the backend maps to, when it is one QueryTap saw. `query` must already be
/// masked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockerView {
    pub pid: i32,
    pub connection: Option<u64>,
    pub query: Option<String>,
}

fn clip(sql: &str) -> String {
    let sql = sql.split_whitespace().collect::<Vec<_>>().join(" ");
    match sql.char_indices().nth(MAX_SQL_CHARS) {
        Some((end, _)) => format!("{}...", &sql[..end]),
        None => sql,
    }
}

/// Text of the blocked-by-lock issue: what waited, on what, and who held it. A line starting
/// with `Blocking session: connection #` names the captured connection of the first mapped
/// blocker, which the window turns into a link.
pub fn blocked_detail(waiting: &str, blocking: &Blocking, blockers: &[BlockerView]) -> String {
    let secs = blocking.waited_ms as f64 / 1000.0;
    let mut lines = vec![format!(
        "Waited {secs:.1} s for {}{}.",
        match &blocking.lock_mode {
            Some(mode) if mode.starts_with(['a', 'e', 'i', 'o', 'u']) => format!("an {mode} lock"),
            Some(mode) => format!("a {mode} lock"),
            None => "a lock".to_owned(),
        },
        blocking
            .relation
            .as_ref()
            .map(|r| format!(" on {r}"))
            .unwrap_or_default()
    )];
    lines.push(format!("Waiting: {}", clip(waiting)));
    for b in blockers {
        let query = b.query.as_deref().map_or("not known".to_owned(), clip);
        lines.push(format!("Blocking (backend {}): {query}", b.pid));
    }
    if let Some(connection) = blockers.iter().find_map(|b| b.connection) {
        lines.push(format!("Blocking session: connection #{connection}"));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blocking() -> Blocking {
        Blocking {
            waiting_pid: 10,
            blocking_pids: vec![20],
            lock_type: Some("transactionid".into()),
            lock_mode: Some("ShareLock".into()),
            relation: Some("orders".into()),
            wait_event: Some("transactionid".into()),
            waited_ms: 4300,
            blockers: Vec::new(),
        }
    }

    #[test]
    fn names_the_lock_and_both_queries() {
        let blockers = [BlockerView {
            pid: 20,
            connection: Some(7),
            query: Some("update orders set a = 1".into()),
        }];
        let text = blocked_detail("update orders\nset a = 2", &blocking(), &blockers);
        assert_eq!(
            text,
            "Waited 4.3 s for a ShareLock lock on orders.\n\
             Waiting: update orders set a = 2\n\
             Blocking (backend 20): update orders set a = 1\n\
             Blocking session: connection #7"
        );
    }

    #[test]
    fn an_unmapped_blocker_has_no_link_line() {
        let blockers = [BlockerView {
            pid: 20,
            connection: None,
            query: None,
        }];
        let text = blocked_detail("select 1", &blocking(), &blockers);
        assert!(text.contains("Blocking (backend 20): not known"));
        assert!(!text.contains("Blocking session"));
    }

    #[test]
    fn long_queries_are_clipped() {
        let long = "x".repeat(900);
        let text = blocked_detail(&long, &Blocking::default(), &[]);
        assert!(text.contains(&format!("{}...", "x".repeat(MAX_SQL_CHARS))));
        assert!(text.starts_with("Waited 0.0 s for a lock."));
    }
}
