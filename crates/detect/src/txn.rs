use std::collections::HashMap;

use crate::{Issue, Rule, Rules, Runtime};

/// Flags a statement that arrives after the connection sat idle inside a transaction.
pub(crate) fn idle_in_transaction(rules: &Rules, runtime: &Runtime) -> Option<Issue> {
    let idle = runtime
        .idle_in_txn_ms
        .filter(|i| *i >= rules.idle_in_transaction_ms)?;
    rules.idle_in_transaction.then(|| Issue {
        rule: Rule::IdleInTransaction,
        detail: format!(
            "Idle in a transaction for {} ms, over the {} ms limit.",
            idle, rules.idle_in_transaction_ms
        ),
    })
}

/// Counts the statements of each open transaction, once per connection.
#[derive(Debug, Default)]
pub(crate) struct Chatty {
    /// Connection to (start of its transaction, statements so far, flagged).
    open: HashMap<u64, (u64, usize, bool)>,
}

impl Chatty {
    pub fn record(&mut self, rules: &Rules, connection: u64, runtime: &Runtime) -> Option<Issue> {
        let begun = runtime.txn_started_at_ms?;
        let entry = self.open.entry(connection).or_insert((begun, 0, false));
        if entry.0 != begun {
            *entry = (begun, 0, false);
        }
        entry.1 += 1;
        if !rules.chatty_transaction || entry.2 || entry.1 < rules.chatty_transaction_statements {
            return None;
        }
        entry.2 = true;
        Some(Issue {
            rule: Rule::ChattyTransaction,
            detail: format!(
                "{} statements in one transaction, over the {} limit. Batch them or use a set-based statement.",
                entry.1, rules.chatty_transaction_statements
            ),
        })
    }

    pub fn forget(&mut self, connection: u64) {
        self.open.remove(&connection);
    }
}
