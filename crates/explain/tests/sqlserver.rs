//! `EXPLAIN` against real SQL Server instances. Run with
//! `QUERYTAP_TEST_SQLSERVER=sqlserver://sa:password@127.0.0.1:1433`, several separated by
//! commas, then `cargo test -p querytap-explain --test sqlserver -- --ignored`.

use querytap_explain::indexes::table_indexes;
use querytap_explain::{Engine, Kind, Options, Plan, PlanNode, Target, explain};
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
