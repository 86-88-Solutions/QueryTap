//! `EXPLAIN` against real SQL Server instances. Run with
//! `QUERYTAP_TEST_SQLSERVER=sqlserver://sa:password@127.0.0.1:1433`, several separated by
//! commas, then `cargo test -p querytap-explain --test sqlserver -- --ignored`.

use querytap_explain::indexes::table_indexes;
use querytap_explain::replay::{Pace, Progress, Report, Settings, SkipReason, Statement, replay};
use std::sync::Arc;
use std::time::Duration;

use querytap_explain::{
    Blocking, Engine, Kind, Options, Plan, PlanNode, Target, blocking, explain,
};
use querytap_proxy::mssql::{Client, Credentials};
use querytap_proxy::{TlsConfig, TlsMode, Upstream};

struct Server {
    host: String,
    port: u16,
    user: String,
    password: String,
}

fn servers() -> Vec<Server> {
    std::env::var("QUERYTAP_TEST_SQLSERVER")
        .expect("set QUERYTAP_TEST_SQLSERVER to sqlserver://user:password@host:port")
        .split(',')
        .map(|url| {
            let (login, address) = url
                .trim_start_matches("sqlserver://")
                .rsplit_once('@')
                .unwrap();
            let (user, password) = login.split_once(':').unwrap();
            let (host, port) = address.split_once(':').unwrap();
            Server {
                host: host.into(),
                port: port.trim_end_matches('/').parse().unwrap(),
                user: user.into(),
                password: password.into(),
            }
        })
        .collect()
}

impl Server {
    fn target(&self, database: &str) -> Target {
        Target {
            host: self.host.clone(),
            port: self.port,
            user: self.user.clone(),
            database: database.into(),
            password: self.password.clone(),
            tls: None,
        }
    }

    async fn client(&self, database: &str) -> Client {
        let credentials = Credentials {
            user: &self.user,
            password: &self.password,
            database,
            application: "test",
        };
        Client::connect(&self.host, self.port, None, credentials)
            .await
            .unwrap()
    }

    /// A fresh database with an `orders` table of 30,000 rows.
    async fn setup(&self, name: &str) -> Client {
        let mut client = self.client("master").await;
        for sql in [
            format!("IF DB_ID('{name}') IS NOT NULL ALTER DATABASE {name} SET SINGLE_USER WITH ROLLBACK IMMEDIATE"),
            format!("DROP DATABASE IF EXISTS {name}"),
            format!("CREATE DATABASE {name}"),
            format!("USE {name}"),
            "CREATE TABLE orders (id int IDENTITY PRIMARY KEY, customer_id int, code varchar(20),
                note varchar(200), total decimal(10, 2))"
                .into(),
            "INSERT INTO orders (customer_id, code, note, total)
             SELECT TOP 30000 n % 10, CONCAT('c', n), REPLICATE('x', 100), n % 97
             FROM (SELECT ROW_NUMBER() OVER (ORDER BY (SELECT 1)) n
                   FROM sys.all_columns a CROSS JOIN sys.all_columns b) t"
                .into(),
            "CREATE INDEX by_customer ON orders (customer_id); CREATE INDEX by_code ON orders (code)"
                .into(),
        ] {
            run(&mut client, &sql).await;
        }
        client
    }
}

async fn run(client: &mut Client, sql: &str) -> Vec<Vec<Option<String>>> {
    let sets = client.query(sql, |_| true).await;
    // Not the statement: one of them has a password.
    let sets = sets.unwrap_or_else(|e| panic!("{}", e.message));
    sets.into_iter().next().map(|s| s.rows).unwrap_or_default()
}

async fn count(client: &mut Client) -> String {
    let rows = run(client, "SELECT COUNT(*) FROM orders").await;
    rows[0][0].clone().unwrap()
}

const ANALYZE: Options = Options {
    analyze: true,
    buffers: false,
    confirm_writes: true,
};

async fn plan(target: &Target, sql: &str, options: Options) -> Plan {
    explain(Engine::SqlServer, target, sql, options)
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"))
}

fn nodes(plan: &Plan) -> Vec<&PlanNode> {
    fn walk<'a>(node: &'a PlanNode, out: &mut Vec<&'a PlanNode>) {
        out.push(node);
        node.children.iter().for_each(|c| walk(c, out));
    }
    let mut out = Vec::new();
    walk(&plan.root, &mut out);
    out
}

fn find<'a>(plan: &'a Plan, kind: &str) -> &'a PlanNode {
    nodes(plan)
        .into_iter()
        .find(|n| n.kind.starts_with(kind))
        .unwrap_or_else(|| panic!("no {kind} in {plan:#?}"))
}

fn detail<'a>(node: &'a PlanNode, label: &str) -> &'a str {
    let found = node.details.iter().find(|d| d.label == label);
    &found
        .unwrap_or_else(|| panic!("no {label} in {node:#?}"))
        .value
}

fn finding(plan: &Plan, kind: Kind) -> &str {
    let found = plan.findings.iter().find(|f| f.kind == kind);
    &found
        .unwrap_or_else(|| panic!("no {kind:?} in {plan:#?}"))
        .detail
}

#[tokio::test]
#[ignore = "needs SQL Server"]
async fn estimates_without_running() {
    for server in servers() {
        let mut client = server.setup("explain_estimate").await;
        let target = server.target("explain_estimate");
        let options = Options::default();

        let p = plan(
            &target,
            "SELECT * FROM orders o WHERE o.total = 5;",
            options,
        )
        .await;
        assert!(!p.analyzed);
        let scan = find(&p, "Clustered Index Scan");
        assert_eq!(scan.relation.as_deref(), Some("orders o"));
        assert!(detail(scan, "Predicate").starts_with("[o].[total]="));
        assert_eq!(detail(scan, "Rows Examined"), "30000");
        assert!(finding(&p, Kind::FullScan).starts_with("Full scan of orders o, cost 0."));

        let p = plan(&target, "SELECT id FROM orders WHERE code = 'c7'", options).await;
        let seek = find(&p, "Index Seek");
        assert!(detail(seek, "Seek Predicate").starts_with("[orders].[code] = "));
        assert_eq!(p.findings, []);

        let sql = "SET NOCOUNT ON; DELETE FROM orders; SELECT id FROM orders WHERE id > 5";
        let p = plan(&target, sql, options).await;
        assert_eq!(p.root.kind, "Batch");
        assert_eq!(p.root.children.len(), 2);
        assert_eq!(count(&mut client).await, "30000");
    }
}

#[tokio::test]
#[ignore = "needs SQL Server"]
async fn analyzes_and_rolls_back() {
    for server in servers() {
        let mut client = server.setup("explain_analyze").await;
        let target = server.target("explain_analyze");

        let sql =
            "UPDATE orders SET total = 1 WHERE customer_id = 3; DELETE FROM orders WHERE id < 100";
        let p = plan(&target, sql, ANALYZE).await;
        assert!(p.analyzed && p.execution_ms.is_some());
        assert_eq!(p.root.children[1].actual_rows, Some(99.0));
        assert_eq!(count(&mut client).await, "30000");

        let e = explain(
            Engine::SqlServer,
            &target,
            "DELETE FROM orders COMMIT",
            ANALYZE,
        )
        .await;
        assert!(e.unwrap_err().to_string().contains("COMMIT"));
        let e = explain(
            Engine::SqlServer,
            &target,
            "DELETE FROM orders; SELECT 1 / 0",
            ANALYZE,
        );
        assert!(e.await.unwrap_err().to_string().contains("Divide by zero"));
        assert_eq!(count(&mut client).await, "30000");

        // The inner side ran 3000 times, one row each.
        let sql =
            "SELECT SUM(LEN(note)) FROM orders WITH (INDEX(by_customer)) WHERE customer_id = 3
                   OPTION (MAXDOP 1)";
        let p = plan(&target, sql, ANALYZE).await;
        let lookup = find(&p, "Key Lookup");
        assert_eq!(
            (lookup.loops, lookup.actual_rows),
            (Some(3000.0), Some(1.0))
        );
        assert!(finding(&p, Kind::KeyLookup).contains("The index lacks [orders].[note]."));
    }
}

#[tokio::test]
#[ignore = "needs SQL Server"]
async fn finds_conversions_spills_and_bad_estimates() {
    for server in servers() {
        let mut client = server.setup("explain_findings").await;
        // Newer levels know how many rows a table variable has.
        let old = "ALTER DATABASE explain_findings SET COMPATIBILITY_LEVEL = 140";
        run(&mut client, old).await;
        let target = server.target("explain_findings");

        // The collation decides whether a Unicode value still allows a seek.
        let sql = "SELECT id FROM orders WHERE code COLLATE SQL_Latin1_General_CP1_CI_AS = N'c7'";
        let p = plan(&target, sql, Options::default()).await;
        let found = finding(&p, Kind::ImplicitConversion);
        assert!(found.contains("CONVERT_IMPLICIT(nvarchar(20)"), "{found}");

        let sql = "DECLARE @t TABLE (id int, note varchar(200));
                   INSERT @t SELECT id, note FROM orders;
                   SELECT * FROM @t ORDER BY note, id OPTION (MAXDOP 1)";
        let p = plan(&target, sql, ANALYZE).await;
        assert!(finding(&p, Kind::TempdbSpill).contains("Sort spilled to disk"));
        finding(&p, Kind::BadEstimate);
    }
}

#[tokio::test]
#[ignore = "needs SQL Server"]
async fn reads_parallel_plans() {
    for server in servers() {
        server.setup("explain_parallel").await;
        let sql =
            "SELECT a.customer_id, COUNT_BIG(*) FROM orders a JOIN orders b ON a.total = b.total
                   WHERE a.note LIKE '%x' GROUP BY a.customer_id
                   OPTION (QUERYTRACEON 8649)";
        let p = plan(&server.target("explain_parallel"), sql, ANALYZE).await;
        assert!(
            detail(&p.root, "Degree of Parallelism")
                .parse::<u32>()
                .unwrap()
                > 1
        );
        find(&p, "Parallelism (Gather Streams)");
        let scan = find(&p, "Clustered Index Scan");
        assert_eq!((scan.loops, scan.actual_rows), (Some(1.0), Some(30_000.0)));
    }
}

#[tokio::test]
#[ignore = "needs SQL Server"]
async fn names_the_missing_grant() {
    for server in servers() {
        let mut client = server.setup("explain_grant").await;
        // A database user of its own needs no server login.
        run(
            &mut client,
            "IF SUSER_ID('qt_reader') IS NOT NULL DROP LOGIN qt_reader",
        )
        .await;
        let create = format!(
            "CREATE LOGIN qt_reader WITH PASSWORD = '{}'; CREATE USER qt_reader;
             ALTER ROLE db_datareader ADD MEMBER qt_reader",
            server.password
        );
        run(&mut client, &create).await;
        let target = Target {
            user: "qt_reader".into(),
            ..server.target("explain_grant")
        };
        for analyze in [false, true] {
            let options = Options {
                analyze,
                ..Options::default()
            };
            let e = explain(Engine::SqlServer, &target, "SELECT id FROM orders", options).await;
            let e = e.unwrap_err().to_string();
            let grant = "USE [explain_grant]; GRANT SHOWPLAN TO [qt_reader];";
            assert!(e.ends_with(grant), "{e}");
        }
        run(&mut client, "GRANT SHOWPLAN TO qt_reader").await;
        plan(&target, "SELECT id FROM orders", ANALYZE).await;

        let wrong = Target {
            password: "wrong".into(),
            ..server.target("explain_grant")
        };
        let e = explain(Engine::SqlServer, &wrong, "SELECT 1", Options::default()).await;
        assert!(e.unwrap_err().to_string().contains("Login failed"));
    }
}

#[tokio::test]
#[ignore = "needs SQL Server"]
async fn explains_over_tls() {
    let config = TlsConfig {
        mode: TlsMode::NoVerify,
        ..TlsConfig::default()
    };
    for server in servers() {
        let target = Target {
            tls: Upstream::new(&server.host, &config).unwrap(),
            ..server.target("master")
        };
        plan(&target, "SELECT name FROM sys.objects", ANALYZE).await;
    }
}

#[tokio::test]
#[ignore = "needs SQL Server"]
async fn suggests_indexes() {
    for server in servers() {
        let mut client = server.setup("explain_indexes").await;
        let target = server.target("explain_indexes");
        let options = Options::default();
        let suggestion = async |sql: &str| {
            let p = plan(&target, sql, options).await;
            let found: Vec<_> = p
                .findings
                .into_iter()
                .filter(|f| f.index.is_some())
                .collect();
            assert!(found.len() <= 1, "{sql}: {found:?}");
            found
                .into_iter()
                .next()
                .map(|f| (f.suggestion.unwrap(), f.detail))
        };

        let filter = "SELECT * FROM orders WHERE total = 5";
        let (sql, _) = suggestion(filter).await.unwrap();
        let create = "CREATE INDEX [idx_orders_total] ON [dbo].[orders] ([total])";
        assert!(sql.starts_with(create), "{sql}");

        let report = "SELECT o.code FROM orders o JOIN orders p ON p.id = o.customer_id
                      WHERE o.total = 5 AND o.note > 'y'";
        let (sql, detail) = suggestion(report).await.unwrap();
        assert!(sql.contains("([total], [note]) INCLUDE ("), "{sql}");
        assert!(
            detail.contains("SQL Server expects it to cut the cost by"),
            "{detail}"
        );

        let lookup =
            "SELECT SUM(LEN(note)) FROM orders WITH (INDEX(by_customer)) WHERE customer_id = 3";
        let (sql, detail) = suggestion(lookup).await.unwrap();
        assert!(sql.ends_with("([customer_id]) INCLUDE ([note]);"), "{sql}");
        let extend = "Or add INCLUDE ([note]) to the existing index by_customer (customer_id).";
        assert!(detail.ends_with(extend), "{detail}");

        run(
            &mut client,
            &format!("{create} INCLUDE (customer_id, code, note)"),
        )
        .await;
        assert_eq!(suggestion(filter).await, None);
        let found = table_indexes(Engine::SqlServer, &target, Some("dbo"), "orders").await;
        let found = found.unwrap();
        let by = |name: &str| found.iter().find(|i| i.name.starts_with(name)).unwrap();
        assert_eq!(by("idx_orders_total").columns, ["total"]);
        assert_eq!(
            by("idx_orders_total").include,
            ["customer_id", "code", "note"]
        );
        assert_eq!(by("PK_").include.len(), 5);
    }
}

async fn spid(client: &mut Client) -> i32 {
    let rows = run(client, "SELECT @@SPID").await;
    rows[0][0].as_deref().unwrap().parse().unwrap()
}

/// Runs `hold` in an open transaction and `wait` in a second session, and returns what a lookup
/// says about the second one while it waits, and the id of the first.
async fn blocked(
    server: &Server,
    database: &str,
    target: &Target,
    hold: &str,
    wait: &str,
) -> (Result<Blocking, String>, i32) {
    let mut holder = server.client(database).await;
    run(&mut holder, &format!("BEGIN TRANSACTION; {hold}")).await;
    let mut waiter = server.client(database).await;
    let waiter_pid = spid(&mut waiter).await;
    let wait = format!("SET LOCK_TIMEOUT 20000; BEGIN TRANSACTION; {wait}; ROLLBACK");
    let waiting = tokio::spawn(async move {
        run(&mut waiter, &wait).await;
        waiter
    });
    let look = || blocking(Engine::SqlServer, target, waiter_pid);
    let mut found = Err("no lock wait found".to_owned());
    for _ in 0..50 {
        match look().await {
            Ok(Some(b)) => found = Ok(b),
            Ok(None) => {
                tokio::time::sleep(Duration::from_millis(100)).await;
                continue;
            }
            Err(e) => found = Err(e.to_string()),
        }
        break;
    }
    let holder_pid = spid(&mut holder).await;
    run(&mut holder, "ROLLBACK").await;
    let _waiter = waiting.await.unwrap();
    if found.is_ok() {
        assert_eq!(look().await.unwrap(), None);
    }
    (found, holder_pid)
}

#[tokio::test]
#[ignore = "needs SQL Server"]
async fn finds_the_session_that_holds_a_lock() {
    for server in servers() {
        let mut admin = server.setup("explain_locks").await;
        run(&mut admin, "CREATE SCHEMA [odd]]name]").await;
        run(
            &mut admin,
            "CREATE TABLE [odd]]name].heap (id int, total int);
             INSERT INTO [odd]]name].heap VALUES (1, 1)",
        )
        .await;
        let target = server.target("master");
        let cases = [
            (
                "UPDATE orders SET total = 1 WHERE id = 1",
                "UPDATE orders SET total = 2 WHERE id = 1",
                "dbo.orders",
                "row",
            ),
            (
                "UPDATE [odd]]name].heap SET total = 2",
                "UPDATE [odd]]name].heap SET total = 3",
                "odd]name.heap",
                "row",
            ),
            (
                "SELECT COUNT(*) FROM orders WITH (TABLOCKX)",
                "UPDATE orders SET total = 2 WHERE id = 1",
                "dbo.orders",
                "intention exclusive table",
            ),
            (
                "ALTER TABLE orders ADD extra int",
                "SELECT TOP 1 id FROM orders",
                "dbo.orders",
                "table",
            ),
        ];
        for (hold, wait, table, mode) in cases {
            let (found, holder) = blocked(&server, "explain_locks", &target, hold, wait).await;
            let found = found.unwrap_or_else(|e| panic!("{}: {hold}: {e}", server.port));
            assert_eq!(found.blocking_pids, [holder], "{hold}");
            assert_eq!(found.relation.as_deref(), Some(table), "{hold}: {found:?}");
            assert!(
                found.lock_mode.as_deref().unwrap().ends_with(mode),
                "{found:?}"
            );
            assert!(found.wait_event.as_deref().unwrap().starts_with("LCK_M_"));
            let [blocker] = &found.blockers[..] else {
                panic!("{found:?}");
            };
            assert_eq!(blocker.state.as_deref(), Some("sleeping"));
            assert!(
                blocker.query.as_deref().unwrap().ends_with(hold),
                "{blocker:?}"
            );
        }

        // A blocker that still runs shows the statement it is at, not the whole batch.
        let mut busy = server.client("explain_locks").await;
        let running = tokio::spawn(async move {
            run(
                &mut busy,
                "BEGIN TRANSACTION;
                 EXEC sp_executesql N'UPDATE orders SET total = @t WHERE id = 1;
                     WAITFOR DELAY ''00:00:05''', N'@t decimal(9,2)', @t = 3;
                 ROLLBACK",
            )
            .await;
        });
        tokio::time::sleep(Duration::from_secs(1)).await;
        let mut waiter = server.client("explain_locks").await;
        let pid = spid(&mut waiter).await;
        let waiting = tokio::spawn(async move {
            run(&mut waiter, "UPDATE orders SET total = 2 WHERE id = 1").await;
        });
        tokio::time::sleep(Duration::from_secs(1)).await;
        let found = blocking(Engine::SqlServer, &target, pid).await.unwrap();
        let found = found.expect("a lock wait");
        assert_eq!(
            found.blockers[0].query.as_deref(),
            Some("WAITFOR DELAY '00:00:05'")
        );
        assert!((500..5_000).contains(&found.waited_ms), "{found:?}");
        running.await.unwrap();
        waiting.await.unwrap();
    }
}

#[tokio::test]
#[ignore = "needs SQL Server"]
async fn names_the_table_under_optimized_locking() {
    for server in servers() {
        let mut admin = server.setup("explain_optimized").await;
        let version = run(
            &mut admin,
            "SELECT CAST(SERVERPROPERTY('ProductMajorVersion') AS int)",
        )
        .await;
        if version[0][0].as_deref().unwrap().parse::<u32>().unwrap() < 17 {
            continue;
        }
        for option in ["ACCELERATED_DATABASE_RECOVERY", "OPTIMIZED_LOCKING"] {
            run(
                &mut admin,
                &format!(
                    "ALTER DATABASE explain_optimized SET {option} = ON WITH ROLLBACK IMMEDIATE"
                ),
            )
            .await;
        }
        let (found, holder) = blocked(
            &server,
            "explain_optimized",
            &server.target("master"),
            "UPDATE orders SET total = 1 WHERE id = 1",
            "UPDATE orders SET total = 2 WHERE id = 1",
        )
        .await;
        let found = found.unwrap();
        assert_eq!(found.lock_type.as_deref(), Some("xact"));
        assert_eq!(found.blocking_pids, [holder]);
        assert_eq!(found.relation.as_deref(), Some("dbo.orders"));
    }
}

#[tokio::test]
#[ignore = "needs SQL Server"]
async fn a_lock_lookup_names_the_missing_grant() {
    for server in servers() {
        let mut admin = server.setup("explain_lock_grant").await;
        run(
            &mut admin,
            "IF SUSER_ID('qt_locks') IS NOT NULL DROP LOGIN qt_locks",
        )
        .await;
        let create = format!(
            "CREATE LOGIN qt_locks WITH PASSWORD = '{}'; CREATE USER qt_locks;
             ALTER ROLE db_datareader ADD MEMBER qt_locks",
            server.password
        );
        run(&mut admin, &create).await;
        let target = Target {
            user: "qt_locks".into(),
            ..server.target("explain_lock_grant")
        };
        let hold = "UPDATE orders SET total = 1 WHERE id = 1";
        let wait = "UPDATE orders SET total = 2 WHERE id = 1";
        let look = || blocked(&server, "explain_lock_grant", &target, hold, wait);
        let e = look().await.0.unwrap_err();
        let grant = "USE master; GRANT VIEW SERVER STATE TO [qt_locks];";
        assert!(e.ends_with(grant), "{e}");

        run(&mut admin, grant).await;
        let (found, holder) = look().await;
        let found = found.unwrap();
        assert_eq!(found.blocking_pids, [holder]);
        assert_eq!(found.relation.as_deref(), Some("dbo.orders"));
        assert!(found.blockers[0].query.as_deref().unwrap().ends_with(hold));
    }
}

fn captured(sql: &str, params: &[(&str, &str)], rows: Option<u64>) -> Statement {
    Statement {
        connection: 1,
        started_at_ms: 0,
        duration_us: 5,
        sql: sql.into(),
        params: params.iter().map(|p| Some(p.1.to_owned())).collect(),
        param_names: params.iter().map(|p| p.0.to_owned()).collect(),
        rows,
        failed: false,
        fingerprint: sql.into(),
    }
}

async fn replayed(target: &Target, statements: &[Statement], disposable: bool) -> Report {
    let settings = Settings {
        pace: Pace::Fast,
        disposable,
    };
    let progress = Arc::new(Progress::default());
    replay(
        Engine::SqlServer,
        target.clone(),
        statements.to_vec(),
        settings,
        progress,
    )
    .await
    .unwrap()
}

/// What every table of the database holds, and the next number of its sequence.
async fn contents(client: &mut Client) -> Vec<Option<String>> {
    let mut all = Vec::new();
    for sql in [
        "SELECT CHECKSUM_AGG(CHECKSUM(*)) FROM orders",
        "SELECT COUNT(*) FROM orders",
        "SELECT COUNT(*) FROM sys.tables",
        "SELECT CAST(current_value AS int) FROM sys.sequences",
    ] {
        all.push(run(client, sql).await[0][0].clone());
    }
    all
}

#[tokio::test]
#[ignore = "needs SQL Server"]
async fn replay_changes_nothing_unless_the_target_is_disposable() {
    for server in servers() {
        let mut client = server.setup("explain_replay").await;
        run(
            &mut client,
            "CREATE SEQUENCE numbers AS int START WITH 1; CREATE TABLE copied (id int)",
        )
        .await;
        run(
            &mut client,
            "CREATE PROCEDURE cheaper @id int AS UPDATE orders SET total = 0 WHERE id = @id",
        )
        .await;
        let reads = [
            captured(
                "SELECT id FROM orders WHERE code = @code AND customer_id = @c",
                &[("@code nvarchar", "c5"), ("@c", "5")],
                Some(1),
            ),
            captured(
                "SET NOCOUNT ON; SELECT TOP (@n) id FROM orders ORDER BY id; SELECT 1",
                &[("@n", "7")],
                Some(8),
            ),
            captured("SELECT id FROM missing", &[], Some(1)),
        ];
        let writes = [
            captured("UPDATE orders SET total = 0", &[], Some(30_000)),
            captured("EXEC cheaper @id = @id", &[("@id", "1")], Some(1)),
            captured(
                "SELECT id FROM orders DELETE FROM orders WHERE id = 2",
                &[],
                None,
            ),
            captured(
                "INSERT INTO copied SELECT NEXT VALUE FOR numbers",
                &[],
                Some(1),
            ),
            captured("SELECT NEXT VALUE FOR numbers", &[], Some(1)),
            captured("BEGIN TRANSACTION", &[], Some(0)),
            captured("DELETE FROM orders WHERE id = 3", &[], Some(1)),
            captured("ROLLBACK TRANSACTION", &[], Some(0)),
            captured("DROP TABLE copied", &[], Some(0)),
        ];
        let all: Vec<_> = reads.iter().chain(&writes).cloned().collect();
        let target = server.target("explain_replay");

        let before = contents(&mut client).await;
        let report = replayed(&target, &all, false).await;
        assert_eq!(contents(&mut client).await, before);
        assert_eq!((report.replayed, report.skipped), (3, 9), "{report:?}");
        assert!(report.skips.iter().all(|s| s.reason == SkipReason::Writes));
        for shape in &report.shapes {
            assert_eq!(shape.row_differences, 0, "{shape:?}");
            let missing = shape.fingerprint.contains("missing");
            assert_eq!(shape.errors_after, u64::from(missing), "{shape:?}");
        }

        let report = replayed(&target, &all, true).await;
        assert_eq!((report.replayed, report.skipped), (12, 0), "{report:?}");
        for shape in &report.shapes {
            let missing = shape.fingerprint.contains("missing");
            assert_eq!(shape.errors_after, u64::from(missing), "{shape:?}");
            assert_eq!(shape.row_differences, 0, "{shape:?}");
        }
        let gone = run(
            &mut client,
            "SELECT COUNT(*) FROM orders WHERE id IN (2, 3)",
        )
        .await;
        assert_eq!(
            gone[0][0].as_deref(),
            Some("1"),
            "the captured rollback ran"
        );
        let zeroed = run(&mut client, "SELECT COUNT(*) FROM orders WHERE total <> 0").await;
        assert_eq!(zeroed[0][0].as_deref(), Some("0"));
    }
}

#[tokio::test]
#[ignore = "needs SQL Server"]
async fn replay_goes_on_after_a_lost_connection() {
    for server in servers() {
        let target = server.target("master");
        let statements = [
            // Severity 20 and up closes the connection.
            captured("SELECT 1 RAISERROR('stop', 20, 1) WITH LOG", &[], None),
            captured("SELECT 1", &[], Some(1)),
        ];
        for disposable in [false, true] {
            let report = replayed(&target, &statements, disposable).await;
            let errors = |sql: &str| {
                let shape = report.shapes.iter().find(|s| s.fingerprint == sql);
                shape.unwrap().errors_after
            };
            assert_eq!(errors(&statements[0].sql), 1);
            assert_eq!(errors("SELECT 1"), 0, "{report:?}");
        }
    }
}
