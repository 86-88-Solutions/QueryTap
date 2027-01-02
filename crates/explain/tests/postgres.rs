//! Needs `QUERYTAP_TEST_PG`, for example `postgres://postgres:postgres@localhost:5432/postgres`.
use querytap_explain::{Engine, Kind, Target, blocking, explain, findings};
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
    let plan = explain(
        Engine::Postgres,
        &target(),
        "select 1;",
        run_as(false, false),
    )
    .await
    .unwrap();
    assert!(!plan.analyzed);
    assert_eq!(plan.root.kind, "Result");
}

#[tokio::test]
#[ignore = "needs a database"]
async fn analyze_reports_timings() {
    let plan = explain(Engine::Postgres, &target(), "select 1", run_as(true, false))
        .await
        .unwrap();
    assert!(plan.analyzed);
    assert!(plan.execution_ms.is_some());
    assert_eq!(plan.root.actual_rows, Some(1.0));
}

#[tokio::test]
#[ignore = "needs a database"]
async fn buffers_report_blocks_per_node() {
    let options = querytap_explain::Options {
        analyze: true,
        buffers: true,
        ..Default::default()
    };
    let plan = explain(
        Engine::Postgres,
        &target(),
        "select count(*) from pg_class",
        options,
    )
    .await
    .unwrap();
    let buffers = plan.root.buffers.expect("buffers on the root");
    assert!(buffers.shared_hit + buffers.shared_read > 0);
    let plain = explain(
        Engine::Postgres,
        &target(),
        "select count(*) from pg_class",
        run_as(true, false),
    )
    .await
    .unwrap();
    assert!(plain.root.buffers.is_none());
}

#[tokio::test]
#[ignore = "needs a database"]
async fn analyze_on_a_write_needs_confirmation_and_rolls_back() {
    let db = client().await;
    db.batch_execute("drop table if exists explain_t; create table explain_t (a int)")
        .await
        .unwrap();
    let sql = "insert into explain_t values (1), (2)";
    let refused = explain(Engine::Postgres, &target(), sql, run_as(true, false)).await;
    assert!(refused.unwrap_err().to_string().contains("writes data"));
    let plan = explain(Engine::Postgres, &target(), sql, run_as(true, true))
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
        run_as(false, false),
    )
    .await
    .unwrap();
    assert_eq!(plan.root.kind, "Delete");
    let two = explain(
        Engine::Postgres,
        &target(),
        "select 1; select 2",
        run_as(false, false),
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
        run_as(false, false),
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
        explain(Engine::Postgres, &t, "select 1", run_as(false, false))
            .await
            .is_err()
    );
}

#[tokio::test]
#[ignore = "needs a database"]
async fn findings_flag_a_scan_of_a_big_table_and_a_bad_estimate() {
    let db = client().await;
    db.batch_execute(
        "drop table if exists explain_big;
         create table explain_big (a int, b int);
         insert into explain_big select i, 0 from generate_series(1, 50000) i;
         analyze explain_big;
         update explain_big set b = 1 where a <= 20000;",
    )
    .await
    .unwrap();
    let sql = "select * from explain_big where b = 1";
    let plain = explain(Engine::Postgres, &target(), sql, run_as(false, false))
        .await
        .unwrap();
    let kinds: Vec<_> = findings(&plain).iter().map(|f| f.kind).collect();
    assert_eq!(kinds, [Kind::FullScan]);
    let scan = &findings(&plain)[0];
    assert_eq!(
        scan.suggestion.as_deref(),
        Some("CREATE INDEX ON explain_big (b);")
    );
    assert!(
        scan.detail
            .ends_with("Suggested index: CREATE INDEX ON explain_big (b);")
    );
    let analyzed = explain(Engine::Postgres, &target(), sql, run_as(true, false))
        .await
        .unwrap();
    let kinds: Vec<_> = findings(&analyzed).iter().map(|f| f.kind).collect();
    assert!(kinds.contains(&Kind::FullScan) && kinds.contains(&Kind::BadEstimate));
    db.batch_execute("drop table explain_big").await.unwrap();
}

#[tokio::test]
#[ignore = "needs a database"]
async fn a_full_scan_with_a_mixed_filter_suggests_equality_then_range() {
    let db = client().await;
    db.batch_execute(
        "drop table if exists explain_orders;
         create table explain_orders (id int, status text, total int, note text);
         insert into explain_orders select i, case when i % 100 = 0 then 'open' else 'done' end, i, 'x'
           from generate_series(1, 60000) i;
         analyze explain_orders;",
    )
    .await
    .unwrap();
    let sql =
        "select * from explain_orders where total > 100 and status = 'open' and lower(note) = 'x'";
    let plan = explain(Engine::Postgres, &target(), sql, run_as(false, false))
        .await
        .unwrap();
    let found = findings(&plan);
    assert_eq!(found[0].kind, Kind::FullScan);
    assert_eq!(
        found[0].suggestion.as_deref(),
        Some("CREATE INDEX ON explain_orders (status, total);")
    );
    db.batch_execute("drop table explain_orders").await.unwrap();
}

#[tokio::test]
#[ignore = "needs a database"]
async fn reports_the_session_that_blocks_another() {
    let holder = client().await;
    let waiter = client().await;
    holder
        .batch_execute(
            "drop table if exists lock_t; create table lock_t (a int primary key, b int);
             insert into lock_t values (1, 0)",
        )
        .await
        .unwrap();
    let pid_of = async |c: &tokio_postgres::Client| -> i32 {
        c.query_one("select pg_backend_pid()", &[])
            .await
            .unwrap()
            .get(0)
    };
    let (holder_pid, waiter_pid) = (pid_of(&holder).await, pid_of(&waiter).await);
    holder
        .batch_execute("begin; update lock_t set b = 1 where a = 1")
        .await
        .unwrap();
    let blocked = tokio::spawn(async move {
        waiter
            .batch_execute("update lock_t set b = 2 where a = 1")
            .await
            .unwrap();
    });

    let mut found = None;
    for _ in 0..50 {
        found = blocking(Engine::Postgres, &target(), waiter_pid)
            .await
            .unwrap();
        if found.is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    let found = found.expect("the waiting session is reported as blocked");
    assert_eq!(found.waiting_pid, waiter_pid);
    assert_eq!(found.blocking_pids, [holder_pid]);
    assert!(found.lock_mode.is_some());
    assert_eq!(found.blockers.len(), 1);
    assert_eq!(found.blockers[0].pid, holder_pid);
    assert!(
        found.blockers[0]
            .query
            .as_deref()
            .unwrap()
            .contains("update lock_t")
    );
    // A session that waits on nobody is not reported.
    assert!(
        blocking(Engine::Postgres, &target(), holder_pid)
            .await
            .unwrap()
            .is_none()
    );

    holder.batch_execute("rollback").await.unwrap();
    blocked.await.unwrap();
    holder.batch_execute("drop table lock_t").await.unwrap();
}

fn run_as(analyze: bool, confirm_writes: bool) -> querytap_explain::Options {
    querytap_explain::Options {
        analyze,
        confirm_writes,
        ..Default::default()
    }
}

/// A login with session settings that make the planner pick the plan a finding is about.
async fn role(
    client: &tokio_postgres::Client,
    name: &str,
    table: &str,
    settings: &[(&str, &str)],
) -> Target {
    let mut target = target();
    client
        .batch_execute(&format!(
            "do $$ begin if not exists (select from pg_roles where rolname = '{name}') then \
             create role {name} login; end if; end $$;
             alter role {name} password '{name}';
             grant select on {table} to {name};"
        ))
        .await
        .unwrap();
    for (key, value) in settings {
        client
            .batch_execute(&format!("alter role {name} set {key} = '{value}'"))
            .await
            .unwrap();
    }
    // A throwaway role: its name is its password, so no real login reaches the SQL.
    target.user = name.into();
    target.password = name.into();
    target
}

async fn found(target: &Target, sql: &str, kind: Kind) -> (querytap_explain::Plan, usize) {
    let plan = explain(Engine::Postgres, target, sql, run_as(true, false))
        .await
        .unwrap();
    let f = plan
        .findings
        .iter()
        .find(|f| f.kind == kind)
        .unwrap_or_else(|| panic!("no {kind:?} in {:#?}", plan.findings));
    let node = f.node;
    (plan, node)
}

fn node_at(plan: &querytap_explain::Plan, index: usize) -> &querytap_explain::PlanNode {
    fn walk<'a>(n: &'a querytap_explain::PlanNode, out: &mut Vec<&'a querytap_explain::PlanNode>) {
        out.push(n);
        n.children.iter().for_each(|c| walk(c, out));
    }
    let mut all = Vec::new();
    walk(&plan.root, &mut all);
    all[index]
}

#[tokio::test]
#[ignore = "needs a database"]
async fn findings_from_real_plans() {
    let client = client().await;
    client
        .batch_execute(
            "drop table if exists qt_findings;
             create table qt_findings (id int primary key, a int, b int);
             insert into qt_findings select g, g % 100, g % 1000 from generate_series(1, 200000) g;
             create index on qt_findings (a);
             analyze qt_findings;",
        )
        .await
        .unwrap();
    let default = role(&client, "qt_findings_plain", "qt_findings", &[]).await;
    let low_mem = role(
        &client,
        "qt_findings_low_mem",
        "qt_findings",
        &[("work_mem", "64kB"), ("enable_mergejoin", "off")],
    )
    .await;
    let loops = role(
        &client,
        "qt_findings_loops",
        "qt_findings",
        &[("enable_hashjoin", "off"), ("enable_mergejoin", "off")],
    )
    .await;
    let parallel = role(
        &client,
        "qt_findings_parallel",
        "qt_findings",
        &[
            ("max_parallel_workers", "0"),
            ("parallel_setup_cost", "0"),
            ("parallel_tuple_cost", "0"),
            ("min_parallel_table_scan_size", "0"),
        ],
    )
    .await;

    let sql = "select * from generate_series(1, 100000) g order by g desc";
    let (plan, i) = found(&low_mem, sql, Kind::SortSpill).await;
    assert_eq!(node_at(&plan, i).kind, "Sort");

    let sql = "select count(*) from generate_series(1, 100000) a \
               join generate_series(1, 100000) b on a = b";
    let (plan, i) = found(&low_mem, sql, Kind::HashBatches).await;
    assert_eq!(node_at(&plan, i).kind, "Hash");

    let sql = "select count(*) from generate_series(1, 20000) g join qt_findings f on f.id = g";
    let (plan, i) = found(&loops, sql, Kind::ManyLoops).await;
    assert_eq!(node_at(&plan, i).kind, "Nested Loop");

    let sql = "select * from qt_findings where a = 1 and b = 5";
    let (plan, i) = found(&default, sql, Kind::FilterDropsRows).await;
    assert!(node_at(&plan, i).kind.contains("Scan"));

    let sql = "select count(*) from qt_findings";
    let (plan, i) = found(&parallel, sql, Kind::WorkersNotLaunched).await;
    assert!(node_at(&plan, i).kind.starts_with("Gather"));

    let sql = "select (select count(*) from qt_findings f where f.id = g) \
               from generate_series(1, 2000) g";
    let (plan, i) = found(&default, sql, Kind::SubplanPerRow).await;
    assert!(
        node_at(&plan, i)
            .details
            .iter()
            .any(|d| d.value == "SubPlan 1")
    );

    // A plain plan of a small query has none of these.
    let plan = explain(Engine::Postgres, &default, "select 1", run_as(true, false))
        .await
        .unwrap();
    assert!(plan.findings.is_empty(), "{:#?}", plan.findings);
}

#[tokio::test]
#[ignore = "needs a database"]
async fn a_full_scan_with_a_covering_index_says_why_instead_of_suggesting() {
    let client = client().await;
    client
        .batch_execute(
            "drop table if exists qt_covered;
             create table qt_covered (id int primary key, a int, b int);
             insert into qt_covered select g, g % 100, g % 1000 from generate_series(1, 200000) g;
             analyze qt_covered;",
        )
        .await
        .unwrap();
    let no_index = role(
        &client,
        "qt_covered_no_index",
        "qt_covered",
        &[
            ("enable_indexscan", "off"),
            ("enable_bitmapscan", "off"),
            ("enable_indexonlyscan", "off"),
        ],
    )
    .await;
    let sql = "select * from qt_covered where b = 7";
    let plan = explain(Engine::Postgres, &no_index, sql, run_as(false, false))
        .await
        .unwrap();
    let scan = plan
        .findings
        .iter()
        .find(|f| f.kind == Kind::FullScan)
        .unwrap();
    assert_eq!(
        scan.suggestion.as_deref(),
        Some("CREATE INDEX ON qt_covered (b);")
    );

    client
        .batch_execute("create index qt_covered_b on qt_covered (b)")
        .await
        .unwrap();
    let plan = explain(Engine::Postgres, &no_index, sql, run_as(false, false))
        .await
        .unwrap();
    let scan = plan
        .findings
        .iter()
        .find(|f| f.kind == Kind::FullScan)
        .unwrap();
    assert_eq!(scan.suggestion, None, "{scan:?}");
    assert!(
        scan.detail.contains("already has index qt_covered_b (b)"),
        "{}",
        scan.detail
    );
}

mod replay {
    use std::sync::Arc;

    use querytap_explain::Engine;
    use querytap_explain::replay::{Pace, Progress, Settings, SkipReason, Statement, replay};

    use super::{client, target};

    fn statement(connection: u64, at: u64, sql: &str, params: &[&str], us: u64) -> Statement {
        Statement {
            connection,
            started_at_ms: at,
            duration_us: us,
            sql: sql.into(),
            params: params.iter().map(|p| Some((*p).to_owned())).collect(),
            param_names: Vec::new(),
            rows: Some(1),
            failed: false,
            fingerprint: sql.into(),
        }
    }

    async fn run(statements: Vec<Statement>, disposable: bool) -> querytap_explain::replay::Report {
        let settings = Settings {
            pace: Pace::Fast,
            disposable,
        };
        replay(
            Engine::Postgres,
            target(),
            statements,
            settings,
            Arc::new(Progress::default()),
        )
        .await
        .unwrap()
    }

    const LOOKUP: &str = "select count(*) from qt_replay where a = $1";

    #[tokio::test]
    #[ignore = "needs a database"]
    async fn an_added_index_shows_as_a_faster_shape() {
        let db = client().await;
        db.batch_execute(
            "drop table if exists qt_replay;
             create table qt_replay (id int, a int);
             insert into qt_replay select g, g % 1000 from generate_series(1, 300000) g;
             analyze qt_replay;",
        )
        .await
        .unwrap();
        let session = |us| -> Vec<Statement> {
            (0..20)
                .map(|i| statement(1 + i % 2, i, LOOKUP, &[&(i * 7).to_string()], us))
                .collect()
        };
        let before = run(session(0), false).await;
        assert_eq!(before.replayed, 20);
        let shape = &before.shapes[0];
        assert_eq!(
            (shape.calls, shape.errors_after, shape.row_differences),
            (20, 0, 0)
        );
        let per_call = shape.after_us / 20;

        db.batch_execute("create index on qt_replay (a)")
            .await
            .unwrap();
        // Sets hint bits and the visibility map, so the lookups are index-only and stay far
        // faster than the full scans, even on a busy runner.
        db.batch_execute("vacuum qt_replay").await.unwrap();
        let after = run(session(per_call), false).await;
        let shape = &after.shapes[0];
        assert!(
            shape.after_us * 3 < shape.before_us,
            "expected the index to make it faster: {shape:?}"
        );
    }

    #[tokio::test]
    #[ignore = "needs a database"]
    async fn writes_reach_only_a_disposable_target() {
        let db = client().await;
        db.batch_execute(
            "drop table if exists qt_replay_w;
             create table qt_replay_w (a int);
             insert into qt_replay_w values (1);
             create or replace function qt_replay_bump() returns int language sql as
               'update qt_replay_w set a = a + 1 returning a';",
        )
        .await
        .unwrap();
        let statements = vec![
            statement(1, 0, "update qt_replay_w set a = 100", &[], 5),
            // Parses as a read, but writes: the read-only session refuses it.
            statement(1, 1, "select qt_replay_bump()", &[], 5),
            statement(2, 2, "select a from qt_replay_w where a > $1", &["***"], 5),
        ];
        let report = run(statements.clone(), false).await;
        let reasons: Vec<_> = report.skips.iter().map(|s| (s.reason, s.count)).collect();
        assert!(reasons.contains(&(SkipReason::Writes, 1)), "{reasons:?}");
        assert!(reasons.contains(&(SkipReason::Masked, 1)), "{reasons:?}");
        let bump = &report.shapes[0];
        assert_eq!(bump.errors_after, 1, "{bump:?}");
        assert!(
            bump.first_error.as_deref().unwrap().contains("read-only"),
            "{bump:?}"
        );
        let a: i32 = db
            .query_one("select a from qt_replay_w", &[])
            .await
            .unwrap()
            .get(0);
        assert_eq!(a, 1, "nothing was written");

        let report = run(statements, true).await;
        assert_eq!(report.replayed, 2);
        let a: i32 = db
            .query_one("select a from qt_replay_w", &[])
            .await
            .unwrap()
            .get(0);
        assert_eq!(a, 101, "a disposable target takes the writes");
    }
}

mod what_if {
    use querytap_explain::whatif::{WhatIf, what_if};
    use querytap_explain::{Engine, IndexSuggestion};

    use super::{client, target};

    /// Installs HypoPG, or returns false when the server doesn't have it. CI sets
    /// QUERYTAP_TEST_HYPOPG so a missing extension fails there.
    async fn hypopg(client: &tokio_postgres::Client) -> bool {
        match client
            .batch_execute("create extension if not exists hypopg")
            .await
        {
            Ok(()) => true,
            Err(e) if std::env::var_os("QUERYTAP_TEST_HYPOPG").is_none() => {
                eprintln!("skipping the HypoPG test: {e}");
                false
            }
            Err(e) => panic!("HypoPG is needed: {e}"),
        }
    }

    #[tokio::test]
    #[ignore = "needs a database with HypoPG"]
    async fn a_hypothetical_index_lowers_the_cost_and_no_real_index_is_made() {
        let client = client().await;
        if !hypopg(&client).await {
            return;
        }
        client
            .batch_execute(
                "drop table if exists qt_whatif;
                 create table qt_whatif (id int, a int, pad text);
                 insert into qt_whatif select g, g % 5000, repeat('x', 50) from generate_series(1, 200000) g;
                 analyze qt_whatif;",
            )
            .await
            .unwrap();
        let index = IndexSuggestion {
            schema: None,
            table: "qt_whatif".into(),
            columns: vec!["a".into()],
            include: Vec::new(),
        };
        let queries = vec![
            "select * from qt_whatif where a = 42".to_string(),
            "select * from qt_whatif where nope = 1".to_string(),
        ];
        let WhatIf::Checked(costs) = what_if(Engine::Postgres, &target(), &index, &queries)
            .await
            .unwrap()
        else {
            panic!("HypoPG is installed");
        };
        let cost = costs[0].as_ref().unwrap();
        assert!(cost.uses_index, "{cost:?}");
        assert!(cost.after < cost.before / 10.0, "{cost:?}");
        assert!(costs[1].as_ref().unwrap_err().contains("nope"), "{costs:?}");
        let real: i64 = client
            .query_one(
                "select count(*) from pg_indexes where tablename = 'qt_whatif'",
                &[],
            )
            .await
            .unwrap()
            .get(0);
        assert_eq!(real, 0, "no real index is created");

        client.batch_execute("drop extension hypopg").await.unwrap();
        let missing = what_if(Engine::Postgres, &target(), &index, &queries)
            .await
            .unwrap();
        assert_eq!(missing, WhatIf::Unavailable);
        client.batch_execute("drop table qt_whatif").await.unwrap();
    }
}
