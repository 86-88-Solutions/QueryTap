//! Auto-EXPLAIN of a captured SQL Server query. Needs `QUERYTAP_TEST_SQLSERVER`, for example
//! `sqlserver://sa:password@127.0.0.1:1433`.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use querytap_core::{Secrets, autoexplain, now_ms, secrets::Memory};
use querytap_explain::{Engine, Plan};
use querytap_proxy::{ConnectionInfo, Event, Protocol, QueryEvent};
use querytap_store::{AutoExplain, ListenerDef, Rule, Store};

fn query(sql: &str, params: &[(&str, &str)]) -> Event {
    Event::Query(QueryEvent {
        listener: 1,
        connection: 1,
        started_at_ms: now_ms(),
        duration_us: 60_000_000,
        sql: sql.into(),
        params: params.iter().map(|p| Some(p.1.into())).collect(),
        param_names: params.iter().map(|p| p.0.into()).collect(),
        rows: Some(1),
        response: None,
        command: None,
        error: None,
        protocol: Protocol::Extended,
        bytes: 0,
        txn_started_at_ms: None,
        idle_in_txn_ms: None,
        params_hash: 0,
        parsed: false,
    })
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs SQL Server"]
async fn explains_slow_sql_server_queries() {
    let url = std::env::var("QUERYTAP_TEST_SQLSERVER").expect("QUERYTAP_TEST_SQLSERVER");
    let first = url.split(',').next().unwrap();
    let (login, address) = first
        .trim_start_matches("sqlserver://")
        .rsplit_once('@')
        .unwrap();
    let (user, password) = login.split_once(':').unwrap();
    let (host, port) = address.trim_end_matches('/').split_once(':').unwrap();

    let mut store = Store::open_in_memory().unwrap();
    let def = ListenerDef {
        id: 0,
        name: "shop".into(),
        engine: Engine::SqlServer,
        bind_host: "127.0.0.1".into(),
        bind_port: 14330,
        upstream_host: host.into(),
        upstream_port: port.parse().unwrap(),
        tls_mode: "off".into(),
        client_tls: "off".into(),
        client_tls_source: "local".into(),
        auto_start: false,
        tls_ca_file: String::new(),
        tls_client_cert: String::new(),
        tls_client_key: String::new(),
        client_tls_cert: String::new(),
        client_tls_key: String::new(),
        capture: Default::default(),
    };
    store.save_listener(&def).unwrap();
    let config = AutoExplain {
        enabled: true,
        user: user.into(),
        database: "master".into(),
        analyze: true,
        ..AutoExplain::default()
    };
    store.set_auto_explain(1, config).unwrap();
    let secrets: Arc<dyn Secrets> = Arc::new(Memory::default());
    autoexplain::set_password(secrets.as_ref(), 1, password).unwrap();

    let records = store
        .insert(&[
            Event::ConnectionOpened(ConnectionInfo {
                listener: 1,
                connection: 1,
                at_ms: now_ms(),
                client: "127.0.0.1:50000".into(),
                user: None,
                database: None,
                application_name: None,
            }),
            query(
                "SET NOCOUNT ON; SELECT name FROM sys.objects WHERE name = @name",
                &[("@name nvarchar", "sysallocunits")],
            ),
            query("EXEC sp_who @loginame = @who", &[("@who nvarchar", "sa")]),
        ])
        .unwrap();
    assert!(
        records
            .iter()
            .all(|r| r.issues.iter().any(|i| i.rule == Rule::SlowQuery))
    );
    let store = Arc::new(Mutex::new(store));
    let runtime = tokio::runtime::Handle::current();
    autoexplain::schedule(&runtime, &store, &secrets, &records);

    for (record, analyzed) in records.iter().zip([true, false]) {
        let mut plan = None;
        for _ in 0..100 {
            plan = store.lock().unwrap().plan(record.id).unwrap();
            if plan.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let plan: Plan = serde_json::from_value(plan.expect("a plan")).unwrap();
        assert_eq!(plan.engine, Engine::SqlServer);
        assert_eq!(plan.analyzed, analyzed);
        let history = store.lock().unwrap().plan_history(record.id).unwrap();
        assert_eq!(history.len(), 1);
    }
}
