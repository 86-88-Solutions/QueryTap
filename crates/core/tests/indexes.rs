//! Index suggestions across shapes, checked against a real table's indexes. Needs
//! `QUERYTAP_TEST_PG`, for example `postgres://postgres:postgres@localhost:5432/postgres`.

use std::sync::Arc;

use querytap_core::indexes::WhatIfState;
use querytap_core::{Core, Notify, Secrets, now_ms, secrets::Memory};
use querytap_explain::{Engine, Options, Target, explain};
use querytap_proxy::{ConnectionInfo, Event, Protocol, QueryEvent};
use querytap_store::{AutoExplain, ListenerDef, QueryRecord};
use tokio_postgres::{Config, NoTls, config::Host};

struct Quiet;

impl Notify for Quiet {
    fn queries(&self, _: Vec<QueryRecord>) {}
    fn listeners_changed(&self) {}
}

fn config() -> Config {
    std::env::var("QUERYTAP_TEST_PG")
        .expect("QUERYTAP_TEST_PG")
        .parse()
        .unwrap()
}

fn target() -> Target {
    let c = config();
    let host = match &c.get_hosts()[0] {
        Host::Tcp(host) => host.clone(),
        #[cfg(unix)]
        Host::Unix(_) => panic!("use a tcp host"),
    };
    Target {
        host,
        port: c.get_ports()[0],
        user: c.get_user().unwrap().into(),
        database: c.get_dbname().unwrap().into(),
        password: String::from_utf8(c.get_password().unwrap().to_vec()).unwrap(),
        tls: None,
    }
}

fn query(sql: &str) -> Event {
    Event::Query(QueryEvent {
        param_names: Vec::new(),
        listener: 1,
        connection: 1,
        started_at_ms: now_ms(),
        duration_us: 50_000,
        sql: sql.into(),
        params: Vec::new(),
        rows: Some(1),
        response: None,
        command: Some("SELECT 1".into()),
        error: None,
        protocol: Protocol::Simple,
        bytes: 0,
        txn_started_at_ms: None,
        idle_in_txn_ms: None,
        params_hash: 0,
        parsed: false,
    })
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs a database"]
async fn shapes_share_one_suggestion_and_an_existing_index_hides_it() {
    let (db, conn) = config().connect(NoTls).await.unwrap();
    tokio::spawn(conn);
    db.batch_execute(
        "drop table if exists qt_advice;
         create table qt_advice (id int, a int, b int);
         insert into qt_advice select g, g % 1000, g % 7 from generate_series(1, 100000) g;
         analyze qt_advice;",
    )
    .await
    .unwrap();

    let t = target();
    let dir = tempfile::tempdir().unwrap();
    let secrets: Arc<dyn Secrets> = Arc::new(Memory::default());
    let core = Core::new(
        dir.path(),
        &querytap_store::Key::random().unwrap(),
        secrets,
        Arc::new(Quiet),
        tokio::runtime::Handle::current(),
    )
    .unwrap();
    let def = ListenerDef {
        id: 0,
        name: "pg".into(),
        engine: Default::default(),
        bind_host: "127.0.0.1".into(),
        bind_port: 6544,
        upstream_host: t.host.clone(),
        upstream_port: t.port,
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
    core.store().save_listener(&def).unwrap();
    core.set_explain_password(1, &t.password).unwrap();
    core.store()
        .set_auto_explain(
            1,
            AutoExplain {
                enabled: true,
                user: t.user.clone(),
                database: t.database.clone(),
                ..Default::default()
            },
        )
        .unwrap();

    // Two shapes that filter on the same leading column, each with a kept plan.
    let records = core
        .store()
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
            query("select * from qt_advice where a = 5"),
            query("select * from qt_advice where a = 5 and b > 3"),
        ])
        .unwrap();
    for r in &records {
        let plan = explain(Engine::Postgres, &t, &r.sql, Options::default())
            .await
            .unwrap();
        core.store().save_plan(r.id, &plan, None, &[]).unwrap();
    }

    let report = core.index_suggestions(1).await.unwrap();
    assert!(report.checked, "{report:?}");
    assert_eq!(report.suggestions.len(), 1, "{report:?}");
    let advice = &report.suggestions[0];
    assert_eq!(advice.sql, "CREATE INDEX ON qt_advice (a, b);");
    assert_eq!(advice.shapes.len(), 2);
    // HypoPG, when the server has it: CI sets QUERYTAP_TEST_HYPOPG.
    let hypopg = db
        .batch_execute("create extension if not exists hypopg")
        .await;
    if std::env::var_os("QUERYTAP_TEST_HYPOPG").is_some() {
        hypopg.as_ref().expect("HypoPG is installed");
    }
    if hypopg.is_ok() {
        let report = core.index_suggestions(1).await.unwrap();
        assert_eq!(report.what_if, WhatIfState::Checked, "{report:?}");
        let what_if = report.suggestions[0].what_if.as_ref().unwrap();
        assert!(what_if.after < what_if.before, "{what_if:?}");
        assert!(what_if.shapes.iter().all(|s| s.uses_index), "{what_if:?}");
        db.batch_execute("drop extension hypopg").await.unwrap();
    }
    let report = core.index_suggestions(1).await.unwrap();
    assert_eq!(report.what_if, WhatIfState::Unavailable, "{report:?}");
    assert_eq!(report.suggestions[0].what_if, None);

    db.batch_execute("create index qt_advice_a_b on qt_advice (a, b)")
        .await
        .unwrap();
    let report = core.index_suggestions(1).await.unwrap();
    assert!(report.suggestions.is_empty(), "{report:?}");
    assert_eq!(
        report.covered[0].covered_by.as_ref().unwrap().name,
        "qt_advice_a_b"
    );
    db.batch_execute("drop table qt_advice").await.unwrap();
}
