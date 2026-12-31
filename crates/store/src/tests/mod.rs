use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use querytap_proxy::pg::Session;
use querytap_proxy::{Capture, ConnectionInfo, DbError, Engine, Event, Protocol, QueryEvent};

use super::*;

mod autoexplain;
mod delete;
mod encryption;
mod export;
mod issues;
mod listeners;
mod locks;
mod login;
mod masking;
mod nplusone;
mod queries;
mod retention;
mod stats;
mod timeline;
mod trends;
mod tuning;
mod writer;

pub(super) fn opened(connection: u64) -> Event {
    Event::ConnectionOpened(ConnectionInfo {
        listener: 1,
        connection,
        at_ms: 1_000,
        client: "127.0.0.1:50000".into(),
        user: Some("app".into()),
        database: Some("orders".into()),
        application_name: None,
    })
}

pub(super) fn closed(connection: u64, at_ms: u64) -> Event {
    Event::ConnectionClosed {
        listener: 1,
        connection,
        at_ms,
    }
}

pub(super) fn query(connection: u64, started_at_ms: u64, sql: &str) -> Event {
    Event::Query(QueryEvent {
        param_names: Vec::new(),
        listener: 1,
        connection,
        started_at_ms,
        duration_us: 1500,
        sql: sql.into(),
        params: vec![Some("42".into()), None],
        rows: Some(1),
        response: None,
        command: Some("SELECT 1".into()),
        error: None,
        protocol: Protocol::Extended,
        bytes: 0,
        txn_started_at_ms: None,
        idle_in_txn_ms: None,
        params_hash: 0,
        parsed: false,
    })
}

pub(super) fn latest(limit: usize) -> QueryFilter {
    QueryFilter {
        limit,
        ..Default::default()
    }
}

pub(super) fn issue_rules(store: &Store) -> Vec<Rule> {
    let filter = QueryFilter {
        issues_only: true,
        ..latest(10)
    };
    store
        .queries(&filter)
        .unwrap()
        .iter()
        .flat_map(|q| q.issues.iter().map(|i| i.rule))
        .collect()
}

pub(super) fn test_key() -> Key {
    Key::from_hex(&"ab".repeat(32)).unwrap()
}
