//! `EXPLAIN` against real MySQL and MariaDB servers. Run with
//! `QUERYTAP_TEST_MYSQL=mysql://root:root@127.0.0.1:3306/` and/or
//! `QUERYTAP_TEST_MARIADB=mysql://root:root@127.0.0.1:3307/`, then
//! `cargo test -p querytap-explain --test mysql -- --ignored`.

use mysql_async::prelude::*;
use mysql_async::{Conn, Opts};
use querytap_explain::{Engine, Kind, Plan, PlanNode, Target, explain, findings};
use querytap_proxy::{TlsConfig, TlsMode, Upstream};

fn servers() -> Vec<(&'static str, Opts)> {
    let found: Vec<_> = ["QUERYTAP_TEST_MYSQL", "QUERYTAP_TEST_MARIADB"]
        .into_iter()
        .filter_map(|var| {
            let url = std::env::var(var).ok()?;
            Some((var, Opts::from_url(&url).expect("mysql:// URL")))
        })
        .collect();
    assert!(
        !found.is_empty(),
        "set QUERYTAP_TEST_MYSQL or QUERYTAP_TEST_MARIADB to mysql://user:password@host:port/"
    );
    found
}

fn target(opts: &Opts, database: &str) -> Target {
    Target {
        host: opts.ip_or_hostname().to_string(),
        port: opts.tcp_port(),
        user: opts.user().unwrap_or("root").to_owned(),
        database: database.to_owned(),
        password: opts.pass().unwrap_or_default().to_owned(),
        tls: None,
    }
}

/// A fresh database `name` with an `orders` table of `rows` rows, indexed on `customer_id`.
async fn setup(opts: &Opts, name: &str, rows: u32) -> Conn {
    let mut conn = Conn::new(opts.clone()).await.unwrap();
    conn.query_drop(format!(
        "DROP DATABASE IF EXISTS {name}; CREATE DATABASE {name}; USE {name};
         CREATE TABLE orders (id INT PRIMARY KEY AUTO_INCREMENT, customer_id INT,
             status VARCHAR(20), total DECIMAL(10,2), KEY customer_id (customer_id))"
    ))
    .await
    .unwrap();
    let mut done = 0;
    while done < rows {
        let batch = (rows - done).min(1000);
        let values: Vec<String> = (done..done + batch)
            .map(|i| {
                let status = if i % 50 == 0 { "open" } else { "done" };
                format!("({}, '{status}', {}.50)", i % 300, i % 97)
            })
            .collect();
        conn.query_drop(format!(
            "INSERT INTO orders (customer_id, status, total) VALUES {}",
            values.join(",")
        ))
        .await
        .unwrap();
        done += batch;
    }
    conn.query_drop("ANALYZE TABLE orders").await.unwrap();
    conn
}

fn walk<'a>(node: &'a PlanNode, out: &mut Vec<&'a PlanNode>) {
    out.push(node);
    for child in &node.children {
        walk(child, out);
    }
}

fn nodes(plan: &Plan) -> Vec<&PlanNode> {
    let mut out = Vec::new();
    walk(&plan.root, &mut out);
    out
}

#[tokio::test]
#[ignore = "needs a database"]
async fn full_scans_get_an_index_suggestion() {
    for (name, opts) in servers() {
        setup(&opts, "qt_explain_scan", 20_000).await;
        let t = target(&opts, "qt_explain_scan");
        let plan = explain(
            Engine::MySql,
            &t,
            "select * from orders o where o.status = 'open';",
            run_as(false, false),
        )
        .await
        .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(!plan.analyzed, "{name}");
        assert_eq!(plan.engine, Engine::MySql);
        let scan = nodes(&plan)
            .into_iter()
            .find(|n| n.kind == "Table scan")
            .unwrap_or_else(|| panic!("{name}: no table scan in {plan:#?}"));
        assert_eq!(scan.table.as_ref().unwrap().name, "orders", "{name}");
        let found = findings(&plan);
        let full = found
            .iter()
            .find(|f| f.kind == Kind::FullScan)
            .unwrap_or_else(|| panic!("{name}: no full scan finding in {plan:#?}"));
        let suggestion = full.suggestion.as_deref().unwrap_or_default();
        assert!(
            suggestion.starts_with("CREATE INDEX idx_orders_status ON ")
                && suggestion.ends_with("orders (status);"),
            "{name}: {suggestion}"
        );
    }
}

#[tokio::test]
#[ignore = "needs a database"]
async fn analyze_reports_timings_for_index_lookups() {
    for (name, opts) in servers() {
        setup(&opts, "qt_explain_analyze", 2_000).await;
        let t = target(&opts, "qt_explain_analyze");
        let plan = explain(
            Engine::MySql,
            &t,
            "select * from orders where customer_id = 3",
            run_as(true, false),
        )
        .await
        .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(plan.analyzed, "{name}");
        let lookup = nodes(&plan)
            .into_iter()
            .find(|n| n.kind == "Index lookup")
            .unwrap_or_else(|| panic!("{name}: no index lookup in {plan:#?}"));
        assert!(lookup.actual_rows.is_some(), "{name}: {lookup:#?}");
        assert!(lookup.actual_ms.is_some(), "{name}: {lookup:#?}");
        assert!(findings(&plan).is_empty(), "{name}");
    }
}

#[tokio::test]
#[ignore = "needs a database"]
async fn analyze_on_a_write_needs_confirmation_and_rolls_back() {
    for (name, opts) in servers() {
        let mut conn = setup(&opts, "qt_explain_write", 100).await;
        let t = target(&opts, "qt_explain_write");
        let sql = "update orders set total = 0 where customer_id = 1";
        let refused = explain(Engine::MySql, &t, sql, run_as(true, false)).await;
        assert!(
            refused.unwrap_err().to_string().contains("writes data"),
            "{name}"
        );
        explain(Engine::MySql, &t, sql, run_as(true, true))
            .await
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let zeroed: Option<i64> = conn
            .query_first("SELECT COUNT(*) FROM orders WHERE total = 0")
            .await
            .unwrap();
        assert_eq!(zeroed, Some(0), "{name}: the update was not rolled back");
    }
}

#[tokio::test]
#[ignore = "needs a database"]
async fn server_errors_are_readable() {
    for (name, opts) in servers() {
        setup(&opts, "qt_explain_errors", 0).await;
        let t = target(&opts, "qt_explain_errors");
        let e = explain(
            Engine::MySql,
            &t,
            "select * from missing",
            run_as(false, false),
        )
        .await
        .unwrap_err()
        .to_string();
        assert!(e.contains("missing"), "{name}: {e}");
        let mut bad = target(&opts, "qt_explain_errors");
        bad.password = format!("{}-not-it", t.password);
        let e = explain(Engine::MySql, &bad, "select 1", run_as(false, false))
            .await
            .unwrap_err()
            .to_string();
        assert!(
            e.starts_with("Could not log in: Access denied"),
            "{name}: {e}"
        );
    }
}

#[tokio::test]
#[ignore = "needs a database"]
async fn logs_in_with_and_without_tls() {
    for (name, opts) in servers() {
        let mut conn = setup(&opts, "qt_explain_login", 10).await;
        // The login from the test URL: caching_sha2_password on MySQL 8.4, native on MariaDB.
        conn.query_drop("FLUSH PRIVILEGES").await.unwrap();
        let mut t = target(&opts, "qt_explain_login");
        // The first login after FLUSH PRIVILEGES needs the full exchange: RSA without TLS.
        for _ in 0..2 {
            explain(
                Engine::MySql,
                &t,
                "select * from orders",
                run_as(false, false),
            )
            .await
            .unwrap_or_else(|e| panic!("{name} plain: {e}"));
        }
        conn.query_drop("FLUSH PRIVILEGES").await.unwrap();
        let config = TlsConfig {
            mode: TlsMode::NoVerify,
            ..TlsConfig::default()
        };
        t.tls = Upstream::new(&t.host, &config).unwrap();
        for _ in 0..2 {
            explain(
                Engine::MySql,
                &t,
                "select * from orders",
                run_as(false, false),
            )
            .await
            .unwrap_or_else(|e| panic!("{name} TLS: {e}"));
        }
    }
}

#[tokio::test]
#[ignore = "needs a database"]
async fn finds_the_session_that_holds_a_row_lock() {
    for (name, opts) in servers() {
        let mut holder = setup(&opts, "qt_explain_locks", 10).await;
        holder
            .query_drop("SET SESSION innodb_lock_wait_timeout = 20")
            .await
            .unwrap();
        holder.query_drop("BEGIN").await.unwrap();
        holder
            .query_drop("UPDATE orders SET total = 1 WHERE id = 1")
            .await
            .unwrap();
        let mut waiter = Conn::new(opts.clone()).await.unwrap();
        waiter.query_drop("USE qt_explain_locks").await.unwrap();
        let waiter_id = waiter.id();
        let wait = tokio::spawn(async move {
            let _ = waiter
                .query_drop("UPDATE orders SET total = 2 WHERE id = 1")
                .await;
        });
        let t = target(&opts, "qt_explain_locks");
        let mut found = None;
        for _ in 0..50 {
            found = querytap_explain::blocking(Engine::MySql, &t, waiter_id as i32)
                .await
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            if found.is_some() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        let found = found.unwrap_or_else(|| panic!("{name}: no lock wait found"));
        assert_eq!(found.blocking_pids, [holder.id() as i32], "{name}");
        assert_eq!(
            found.relation.as_deref(),
            Some("qt_explain_locks.orders"),
            "{name}"
        );
        assert!(
            found
                .lock_mode
                .as_deref()
                .unwrap_or_default()
                .starts_with("exclusive"),
            "{name}: {found:?}"
        );
        assert_eq!(found.blockers.len(), 1, "{name}");
        let mariadb = holder.server_version().0 >= 10;
        if !mariadb {
            // MySQL keeps the last statement of an idle session.
            assert_eq!(
                found.blockers[0].query.as_deref(),
                Some("UPDATE orders SET total = 1 WHERE id = 1"),
                "{name}"
            );
        }
        holder.query_drop("ROLLBACK").await.unwrap();
        wait.await.unwrap();
        // Nothing waits any more. MariaDB refreshes its InnoDB tables at most every 100 ms.
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        let none = querytap_explain::blocking(Engine::MySql, &t, waiter_id as i32)
            .await
            .unwrap();
        assert!(none.is_none(), "{name}");
    }
}

fn run_as(analyze: bool, confirm_writes: bool) -> querytap_explain::Options {
    querytap_explain::Options {
        analyze,
        confirm_writes,
        ..Default::default()
    }
}

async fn plan_of(name: &str, t: &Target, sql: &str) -> Plan {
    explain(Engine::MySql, t, sql, run_as(false, false))
        .await
        .unwrap_or_else(|e| panic!("{name}: {e}"))
}

fn found_kind<'a>(name: &str, plan: &'a Plan, kind: Kind) -> &'a PlanNode {
    let f = plan
        .findings
        .iter()
        .find(|f| f.kind == kind)
        .unwrap_or_else(|| panic!("{name}: no {kind:?} in {plan:#?}"));
    nodes(plan)[f.node]
}

#[tokio::test]
#[ignore = "needs a database"]
async fn findings_for_sorts_temporary_tables_and_joins() {
    for (name, opts) in servers() {
        setup(&opts, "qt_explain_findings", 5_000).await;
        let t = target(&opts, "qt_explain_findings");
        let run = |sql| plan_of(name, &t, sql);

        let plan = run("select * from orders order by total").await;
        let sort = found_kind(name, &plan, Kind::Filesort);
        assert_eq!(sort.kind, "Sort", "{name}");

        let plan = run("select status, count(*) from orders group by status").await;
        found_kind(name, &plan, Kind::TemporaryTable);

        let plan = run(
            "select count(*) from orders a join orders b on a.total = b.total \
             where a.customer_id = 1",
        )
        .await;
        let join = found_kind(name, &plan, Kind::JoinWithoutIndex);
        assert!(!join.kind.is_empty(), "{name}");

        // An index that matches the ORDER BY needs no filesort.
        let plan = run("select id from orders order by id limit 5").await;
        assert!(
            !plan.findings.iter().any(|f| f.kind == Kind::Filesort),
            "{name}: {plan:#?}"
        );
    }
}

#[tokio::test]
#[ignore = "needs a database"]
async fn replay_reads_only_unless_the_target_is_disposable() {
    use std::sync::Arc;

    use querytap_explain::replay::{Pace, Progress, Settings, SkipReason, Statement, replay};

    for (name, opts) in servers() {
        let mut conn = setup(&opts, "qt_replay", 300).await;
        let statement = |sql: &str, params: &[&str], rows| Statement {
            connection: 1,
            started_at_ms: 0,
            duration_us: 5,
            sql: sql.into(),
            params: params.iter().map(|p| Some((*p).to_owned())).collect(),
            param_names: Vec::new(),
            rows,
            failed: false,
            fingerprint: sql.into(),
        };
        let statements = vec![
            statement(
                "select id from orders where customer_id = ?",
                &["3"],
                Some(1),
            ),
            statement("update orders set total = 0", &[], None),
        ];
        let run = |disposable| {
            let t = target(&opts, "qt_replay");
            let statements = statements.clone();
            async move {
                let settings = Settings {
                    pace: Pace::Fast,
                    disposable,
                };
                replay(
                    Engine::MySql,
                    t,
                    statements,
                    settings,
                    Arc::new(Progress::default()),
                )
                .await
                .unwrap_or_else(|e| panic!("{name}: {e}"))
            }
        };
        let report = run(false).await;
        assert_eq!(report.replayed, 1, "{name}: {report:?}");
        assert_eq!(report.skips[0].reason, SkipReason::Writes, "{name}");
        let read = &report.shapes[0];
        assert_eq!(
            (read.errors_after, read.row_differences),
            (0, 0),
            "{name}: {read:?}"
        );
        let zeroed: Option<i64> = conn
            .query_first("SELECT COUNT(*) FROM orders WHERE total = 0")
            .await
            .unwrap();
        assert_eq!(zeroed, Some(0), "{name}: a write reached the target");

        let report = run(true).await;
        assert_eq!(report.replayed, 2, "{name}");
        let zeroed: Option<i64> = conn
            .query_first("SELECT COUNT(*) FROM orders WHERE total = 0")
            .await
            .unwrap();
        assert_eq!(zeroed, Some(300), "{name}");
    }
}
