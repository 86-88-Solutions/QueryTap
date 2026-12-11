use std::collections::HashMap;

use crate::window::Window;
use crate::{Issue, MAX_CACHED, Rule, Rules};

type Client = (u64, String);

#[derive(Debug)]
struct Open {
    client: Client,
    queries: usize,
}

#[derive(Debug, Default)]
struct Held {
    open: usize,
    flagged: bool,
}

/// Watches connection lifetimes per client address: how many are open at once and how many
/// closed after only a few queries.
#[derive(Debug, Default)]
pub(crate) struct Connections {
    open: HashMap<u64, Open>,
    held: HashMap<Client, Held>,
    short: HashMap<Client, Window>,
}

/// The client address without its port.
fn host(client: &str) -> &str {
    client.rsplit_once(':').map_or(client, |(h, _)| h)
}

impl Connections {
    pub fn opened(
        &mut self,
        rules: &Rules,
        listener: u64,
        connection: u64,
        client: &str,
    ) -> Option<Issue> {
        let client = (listener, host(client).to_owned());
        let held = self.held.entry(client.clone()).or_default();
        held.open += 1;
        let (open, flag) = (
            held.open,
            !held.flagged && held.open > rules.max_connections_per_client,
        );
        held.flagged |= flag;
        if self.open.len() >= MAX_CACHED {
            self.open.clear();
            self.held.clear();
        }
        let issue = (rules.too_many_connections && flag).then(|| Issue {
            rule: Rule::TooManyConnections,
            detail: format!(
                "{} has {open} open connections, over the {} limit. Lower the pool size.",
                client.1, rules.max_connections_per_client
            ),
        });
        self.open.insert(connection, Open { client, queries: 0 });
        issue
    }

    pub fn query(&mut self, connection: u64) {
        if let Some(o) = self.open.get_mut(&connection) {
            o.queries += 1;
        }
    }

    pub fn closed(&mut self, rules: &Rules, connection: u64, at_ms: u64) -> Option<Issue> {
        let Open { client, queries } = self.open.remove(&connection)?;
        if let Some(held) = self.held.get_mut(&client) {
            held.open -= 1;
            held.flagged &= held.open > rules.max_connections_per_client;
            if held.open == 0 {
                self.held.remove(&client);
            }
        }
        if !rules.connection_churn || queries > rules.connection_churn_queries {
            return None;
        }
        if self.short.len() >= MAX_CACHED {
            self.short.clear();
        }
        let window = rules.connection_churn_window_ms;
        let n = self.short.entry(client.clone()).or_default().hit(
            at_ms,
            window,
            rules.connection_churn_count,
        )?;
        Some(Issue {
            rule: Rule::ConnectionChurn,
            detail: format!(
                "{} opened and closed {n} connections in {} s, each with {} or fewer queries. Use a connection pool.",
                client.1,
                window / 1000,
                rules.connection_churn_queries
            ),
        })
    }
}
