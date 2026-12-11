//! Needs `QUERYTAP_TEST_PG`, for example `postgres://postgres:postgres@localhost:5432/postgres`.
use querytap_explain::{Engine, Target, explain};
use tokio_postgres::{Config, NoTls, config::Host};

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

async fn client() -> tokio_postgres::Client {
    let (client, conn) = config().connect(NoTls).await.unwrap();
    tokio::spawn(conn);
    client
}

#[tokio::test]
#[ignore = "needs a database"]
async fn explains_without_running() {
    let plan = explain(Engine::Postgres, &target(), "select 1;", false, false)
        .await
        .unwrap();
    assert!(!plan.analyzed);
    assert_eq!(plan.root.kind, "Result");
}

#[tokio::test]
#[ignore = "needs a database"]
async fn analyze_reports_timings() {
    let plan = explain(Engine::Postgres, &target(), "select 1", true, false)
        .await
        .unwrap();
    assert!(plan.analyzed);
    assert!(plan.execution_ms.is_some());
    assert_eq!(plan.root.actual_rows, Some(1.0));
}

#[tokio::test]
#[ignore = "needs a database"]
async fn analyze_on_a_write_needs_confirmation_and_rolls_back() {
    let db = client().await;
    db.batch_execute("drop table if exists explain_t; create table explain_t (a int)")
        .await
        .unwrap();
    let sql = "insert into explain_t values (1), (2)";
    let refused = explain(Engine::Postgres, &target(), sql, true, false).await;
    assert!(refused.unwrap_err().to_string().contains("writes data"));
    let plan = explain(Engine::Postgres, &target(), sql, true, true)
        .await
        .unwrap();
    assert_eq!(plan.root.kind, "Insert");
    let count: i64 = db
        .query_one("select count(*) from explain_t", &[])
        .await
        .unwrap()
        .get(0);
    assert_eq!(count, 0);
    db.batch_execute("drop table explain_t").await.unwrap();
}

#[tokio::test]
#[ignore = "needs a database"]
async fn plain_explain_of_a_write_is_allowed_and_one_statement_only() {
    let plan = explain(
        Engine::Postgres,
        &target(),
        "delete from pg_class where false",
        false,
        false,
    )
    .await
    .unwrap();
    assert_eq!(plan.root.kind, "Delete");
    let two = explain(
        Engine::Postgres,
        &target(),
        "select 1; select 2",
        false,
        false,
    )
    .await;
    assert!(two.is_err());
}

#[tokio::test]
#[ignore = "needs a database"]
async fn server_errors_are_readable() {
    let err = explain(
        Engine::Postgres,
        &target(),
        "select * from nope",
        false,
        false,
    )
    .await
    .unwrap_err();
    assert!(err.to_string().contains("nope"), "{err}");
}

#[tokio::test]
#[ignore = "needs a database"]
async fn a_wrong_password_is_reported() {
    let mut t = target();
    t.password = "wrong".into();
    t.user = "no_such_user".into();
    assert!(
        explain(Engine::Postgres, &t, "select 1", false, false)
            .await
            .is_err()
    );
}
