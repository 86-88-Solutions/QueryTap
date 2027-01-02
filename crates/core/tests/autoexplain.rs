//! Auto-EXPLAIN and lock lookups of captured SQL Server queries. Needs `QUERYTAP_TEST_SQLSERVER`, for example
//! `sqlserver://sa:password@127.0.0.1:1433`.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use querytap_core::{Secrets, autoexplain, locks, now_ms, secrets::Memory};
use querytap_explain::{Engine, Plan, Target};
use querytap_proxy::mssql::{Client, Credentials};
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

/// A store with a listener for the first server and its EXPLAIN login, `login` or the one
/// from the URL.
fn setup(login: Option<&str>) -> (Store, Arc<dyn Secrets>, Target) {
    let url = std::env::var("QUERYTAP_TEST_SQLSERVER").expect("QUERYTAP_TEST_SQLSERVER");
    let first = url.split(',').next().unwrap();
    let (credentials, address) = first
        .trim_start_matches("sqlserver://")
        .rsplit_once('@')
        .unwrap();
    let (admin, password) = credentials.split_once(':').unwrap();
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
        user: login.unwrap_or(admin).into(),
        database: "master".into(),
        analyze: true,
        ..AutoExplain::default()
    };
    store.set_auto_explain(1, config).unwrap();
    let secrets: Arc<dyn Secrets> = Arc::new(Memory::default());
    autoexplain::set_password(secrets.as_ref(), 1, password).unwrap();
    let target = Target {
        host: host.into(),
        port: def.upstream_port,
        user: admin.into(),
        database: "master".into(),
        password: password.into(),
        tls: None,
    };
    (store, secrets, target)
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs SQL Server"]
async fn explains_slow_sql_server_queries() {
    let (mut store, secrets, _) = setup(None);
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

async fn client(target: &Target) -> Client {
    let credentials = Credentials {
        user: &target.user,
        password: &target.password,
        database: "tempdb",
        application: "test",
    };
    Client::connect(&target.host, target.port, None, credentials)
        .await
        .unwrap()
}

async fn run(client: &mut Client, sql: &str) -> Option<String> {
    let sets = client.query(sql, |_| true).await;
    let sets = sets.unwrap_or_else(|e| panic!("{}", e.message));
    sets.first()?.rows.first()?.first()?.clone()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs SQL Server"]
async fn files_the_blocker_of_a_waiting_query() {
    let (mut store, secrets, target) = setup(Some("qt_core_locks"));
    let mut holder = client(&target).await;
    let create = format!(
        "IF SUSER_ID('qt_core_locks') IS NOT NULL DROP LOGIN qt_core_locks;
         CREATE LOGIN qt_core_locks WITH PASSWORD = '{}'",
        target.password
    );
    run(&mut holder, &create).await;
    run(
        &mut holder,
        "DROP TABLE IF EXISTS qt_core_locks; CREATE TABLE qt_core_locks (id int, email varchar(50));
         INSERT INTO qt_core_locks VALUES (1, 'x'); GRANT SELECT ON qt_core_locks TO public;
         BEGIN TRANSACTION; UPDATE qt_core_locks SET id = 2 WHERE email = 'x'",
    )
    .await;
    let mut waiter = client(&target).await;
    let pid = run(&mut waiter, "SELECT @@SPID").await.unwrap();
    let pid: u32 = pid.parse().unwrap();
    let waiting = tokio::spawn(async move {
        run(&mut waiter, "UPDATE qt_core_locks SET id = 3").await;
    });
    tokio::time::sleep(Duration::from_secs(1)).await;

    let wait = |connection| {
        [
            Event::ConnectionOpened(ConnectionInfo {
                listener: 1,
                connection,
                at_ms: now_ms(),
                client: "127.0.0.1:50000".into(),
                user: None,
                database: None,
                application_name: None,
            }),
            Event::BackendKey {
                listener: 1,
                connection,
                pid,
            },
            Event::QueryWaiting {
                listener: 1,
                connection,
                started_at_ms: 1_000,
                waited_ms: 1_000,
            },
        ]
    };
    store.insert(&wait(1)).unwrap();
    let waits = store.take_waits();
    let store = Arc::new(Mutex::new(store));
    let runtime = tokio::runtime::Handle::current();
    locks::schedule(&runtime, &store, &secrets, waits);
    let mut error = None;
    for _ in 0..100 {
        error = locks::last_error(1);
        if error.is_some() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let error = error.expect("a missing permission");
    assert!(
        error.ends_with("GRANT VIEW SERVER STATE TO [qt_core_locks];"),
        "{error}"
    );

    let mut admin = client(&target).await;
    run(
        &mut admin,
        "USE master; GRANT VIEW SERVER STATE TO qt_core_locks",
    )
    .await;
    // Another connection, since one is looked up once per ten seconds.
    let waits = {
        let mut store = store.lock().unwrap();
        store.insert(&wait(2)).unwrap();
        store.take_waits()
    };
    locks::schedule(&runtime, &store, &secrets, waits);
    for _ in 0..100 {
        if locks::last_error(1).is_none() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert_eq!(locks::last_error(1), None);
    run(&mut holder, "ROLLBACK").await;
    waiting.await.unwrap();

    let Event::Query(mut finished) = query("UPDATE qt_core_locks SET id = 3", &[]) else {
        unreachable!()
    };
    (finished.connection, finished.started_at_ms) = (2, 1_000);
    let mut records = store
        .lock()
        .unwrap()
        .insert(&[Event::Query(finished)])
        .unwrap();
    locks::file(&store, &mut records);
    let issue = records[0]
        .issues
        .iter()
        .find(|i| i.rule == Rule::BlockedByLock)
        .expect("a lock issue");
    assert!(
        issue.detail.contains("row lock on dbo.qt_core_locks"),
        "{}",
        issue.detail
    );
    // The blocker was not captured, so its text comes from the server and is masked here.
    assert!(
        issue.detail.contains("WHERE email = '***'"),
        "{}",
        issue.detail
    );
}
