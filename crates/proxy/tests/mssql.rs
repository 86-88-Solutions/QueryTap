//! End-to-end tests against real SQL Server instances. Set `QUERYTAP_TEST_SQLSERVER` to one or
//! more `sqlserver://user:password@host:port`, separated by commas, then run
//! `cargo test -p querytap-proxy --test mssql -- --ignored`.

use std::sync::Arc;
use std::time::Duration;

use querytap_proxy::{
    Capture, CaptureLevel, Engine, Event, Listener, ListenerConfig, MaskConfig, MaskMode,
    QueryEvent, TlsConfig, TlsMode, channel,
};
use tiberius::{AuthMethod, Client, Config, EncryptionLevel};
use tokio::net::TcpStream;
use tokio::sync::mpsc::Receiver;
use tokio_util::compat::{Compat, TokioAsyncWriteCompatExt};

type Sql = Client<Compat<TcpStream>>;

struct Server {
    user: String,
    password: String,
    addr: String,
}

fn servers() -> Vec<Server> {
    let urls = std::env::var("QUERYTAP_TEST_SQLSERVER")
        .expect("set QUERYTAP_TEST_SQLSERVER to sqlserver://user:password@host:port");
    urls.split(',')
        .map(|url| {
            let rest = url.strip_prefix("sqlserver://").expect("sqlserver:// URL");
            let (login, addr) = rest.rsplit_once('@').expect("user:password@");
            let (user, password) = login.split_once(':').expect("user:password");
            Server {
                user: user.into(),
                password: password.into(),
                addr: addr.trim_end_matches('/').into(),
            }
        })
        .collect()
}

struct Proxy {
    listener: Listener,
    events: Receiver<Event>,
}

async fn start(upstream: &str, level: CaptureLevel, waiting_after: Option<Duration>) -> Proxy {
    let (sink, events) = channel(1024);
    let mask = MaskConfig {
        mode: MaskMode::Off,
        ..MaskConfig::default()
    };
    let config = ListenerConfig {
        id: 1,
        engine: Engine::SqlServer,
        bind: "127.0.0.1:0".parse().unwrap(),
        upstream: upstream.into(),
        capture: Capture::new(level, &mask).unwrap(),
        tls: TlsConfig {
            mode: TlsMode::Off,
            ..TlsConfig::default()
        },
        client_tls: None,
        waiting_after,
    };
    let listener = Listener::start(config, sink).await.unwrap();
    Proxy { listener, events }
}

async fn connect(addr: &str, server: &Server) -> tiberius::Result<Sql> {
    let mut config = Config::new();
    config.authentication(AuthMethod::sql_server(&server.user, &server.password));
    config.encryption(EncryptionLevel::NotSupported);
    config.application_name("querytap-test");
    config.database("tempdb");
    let tcp = TcpStream::connect(addr).await?;
    tcp.set_nodelay(true)?;
    Client::connect(config, tcp.compat_write()).await
}

impl Proxy {
    async fn client(&self, server: &Server) -> Sql {
        connect(&self.listener.local_addr().to_string(), server)
            .await
            .unwrap()
    }

    async fn until(&mut self, done: impl Fn(&Event) -> bool) -> Vec<Event> {
        let mut seen = Vec::new();
        let deadline = tokio::time::sleep(Duration::from_secs(10));
        tokio::pin!(deadline);
        loop {
            tokio::select! {
                Some(event) = self.events.recv() => {
                    assert!(!matches!(event, Event::DecoderError { .. }), "{event:?}");
                    let stop = done(&event);
                    seen.push(event);
                    if stop {
                        return seen;
                    }
                }
                () = &mut deadline => panic!("timed out; saw {seen:#?}"),
            }
        }
    }

    async fn query(&mut self, sql: &str) -> QueryEvent {
        let events = self
            .until(|e| matches!(e, Event::Query(q) if &*q.sql == sql))
            .await;
        match events.into_iter().last() {
            Some(Event::Query(q)) => q,
            _ => unreachable!(),
        }
    }
}

async fn run(client: &mut Sql, sql: &str) -> tiberius::Result<Vec<Vec<tiberius::Row>>> {
    client.simple_query(sql).await?.into_results().await
}

#[tokio::test]
#[ignore = "needs QUERYTAP_TEST_SQLSERVER"]
async fn captures_batches_and_connection_info() {
    for server in servers() {
        let mut proxy = start(&server.addr, CaptureLevel::Responses, None).await;
        let mut client = proxy.client(&server).await;
        let rows = run(&mut client, "select @@spid as spid").await.unwrap();
        let spid: i16 = rows[0][0].get(0).unwrap();
        let sql = "select 1 as n, N'a' as s union all select 2, null; select 3 as m";
        assert_eq!(run(&mut client, sql).await.unwrap().len(), 2);

        let events = proxy
            .until(|e| matches!(e, Event::Query(q) if &*q.sql == sql))
            .await;
        let opened = events.iter().find_map(|e| match e {
            Event::ConnectionOpened(info) => Some(info),
            _ => None,
        });
        let opened = opened.expect("ConnectionOpened");
        assert_eq!(opened.user.as_ref(), Some(&server.user));
        assert_eq!(opened.database.as_deref(), Some("tempdb"));
        assert_eq!(opened.application_name.as_deref(), Some("querytap-test"));
        assert!(
            events
                .iter()
                .any(|e| matches!(e, Event::BackendKey { pid, .. } if *pid == spid as u32))
        );
        let Some(Event::Query(q)) = events.last() else {
            unreachable!()
        };
        assert_eq!(q.rows, Some(3));
        assert_eq!(q.command.as_deref(), Some("SELECT 3"));
        let response = q.response.as_ref().unwrap();
        assert_eq!(response.columns, ["n", "s"]);
        assert_eq!(
            response.rows,
            [
                vec![Some("1".into()), Some("a".into())],
                vec![Some("2".into()), None]
            ]
        );
        assert!(response.truncated);
    }
}

#[tokio::test]
#[ignore = "needs QUERYTAP_TEST_SQLSERVER"]
async fn reads_every_type_like_the_server_does() {
    // Each value next to the text the server itself makes of it.
    let values = [
        ("cast(200 as tinyint)", "varchar(50)"),
        ("cast(-300 as smallint)", "varchar(50)"),
        ("cast(-9000000000 as bigint)", "varchar(50)"),
        ("cast(1 as bit)", "varchar(50)"),
        ("cast(-12345.678 as decimal(28, 3))", "varchar(50)"),
        ("cast(-1.5 as smallmoney)", "varchar(50), 2"),
        ("cast(922337203685477.5807 as money)", "varchar(50), 2"),
        ("cast(0.25 as float)", "varchar(50)"),
        ("cast(-0.5 as real)", "varchar(50)"),
        ("cast('2024-02-29' as date)", "varchar(50)"),
        ("cast('23:59:59.1234567' as time)", "varchar(50)"),
        (
            "cast('2024-12-31T23:59:59.997' as datetime)",
            "varchar(50), 121",
        ),
        (
            "cast('2024-12-31T23:58:00' as smalldatetime)",
            "varchar(50), 120",
        ),
        (
            "cast('0001-01-01T00:00:00.12' as datetime2(2))",
            "varchar(50)",
        ),
        (
            "cast('2024-01-01 00:30:00 +02:00' as datetimeoffset(0))",
            "varchar(50)",
        ),
        (
            "cast('6F9619FF-8B86-D011-B42D-00C04FC964FF' as uniqueidentifier)",
            "varchar(50)",
        ),
        ("0xDEADBEEF", "varchar(50), 1"),
        ("N'żółć 🐘'", "nvarchar(50)"),
        ("cast('plain' as varchar(max))", "varchar(50)"),
        ("cast('old' as text)", "varchar(50)"),
        ("cast(N'old ż' as ntext)", "nvarchar(50)"),
        ("cast('<a>1</a>' as xml)", "nvarchar(50)"),
        (
            "cast(cast(1.50 as decimal(5, 2)) as sql_variant)",
            "varchar(50)",
        ),
        ("cast(N'var' as sql_variant)", "varchar(50)"),
        ("cast(null as int)", "varchar(50)"),
    ];
    let list: Vec<_> = values
        .iter()
        .map(|(value, to)| {
            let (kind, style) = to
                .split_once("), ")
                .map_or((*to, String::new()), |(k, s)| (k, format!(", {s}")));
            let kind = format!("{})", kind.trim_end_matches(')'));
            format!("select {value} as v, convert({kind}, {value}{style}) as t")
        })
        .collect();
    for server in servers() {
        let mut proxy = start(&server.addr, CaptureLevel::Responses, None).await;
        let mut client = proxy.client(&server).await;
        for sql in &list {
            run(&mut client, sql).await.unwrap();
            let q = proxy.query(sql).await;
            let row = &q.response.unwrap().rows[0];
            assert_eq!(row[0], row[1], "{sql}");
        }
    }
}

#[tokio::test]
#[ignore = "needs QUERYTAP_TEST_SQLSERVER"]
async fn captures_parameters_and_procedures() {
    for server in servers() {
        let mut proxy = start(&server.addr, CaptureLevel::Parameters, None).await;
        let mut client = proxy.client(&server).await;
        let sql = "select @P1 + 1, @P2, @P3";
        let none: Option<i32> = None;
        client
            .query(sql, &[&41i32, &"bob", &none])
            .await
            .unwrap()
            .into_results()
            .await
            .unwrap();
        let q = proxy.query(sql).await;
        assert_eq!(q.params, [Some("41".into()), Some("bob".into()), None]);
        assert_eq!(q.param_names, ["@P1", "@P2", "@P3"]);
        assert_eq!(q.rows, Some(1));

        // Handles from the server's own answers, through nested procedures.
        run(
            &mut client,
            "create procedure #inner as select 1 as a; select 2 as b",
        )
        .await
        .unwrap();
        run(
            &mut client,
            "create procedure #outer as exec #inner; exec #inner; select 3 as c",
        )
        .await
        .unwrap();
        run(&mut client, "exec #outer").await.unwrap();
        assert_eq!(proxy.query("exec #outer").await.rows, Some(5));
    }
}

#[tokio::test]
#[ignore = "needs QUERYTAP_TEST_SQLSERVER"]
async fn captures_errors_writes_and_transactions() {
    for server in servers() {
        let mut proxy = start(&server.addr, CaptureLevel::Parameters, None).await;
        let mut client = proxy.client(&server).await;
        let missing = "select * from querytap_missing_table";
        let direct = run(&mut client, missing).await.unwrap_err();
        let error = proxy.query(missing).await.error.unwrap();
        assert_eq!(error.code, "208");
        assert!(direct.to_string().contains(&error.message));

        let insert = "insert into #t values (1, 1), (2, 2)";
        let update = "update #t set v = v + 1";
        for sql in [
            "create table #t (id int primary key, v int)",
            "begin tran",
            insert,
            update,
            "commit",
            "select 1 as after",
        ] {
            run(&mut client, sql).await.unwrap();
        }
        let started = proxy.query("begin tran").await.txn_started_at_ms;
        assert!(started.is_some());
        let q = proxy.query(insert).await;
        assert_eq!(q.rows, Some(2));
        assert_eq!(q.command.as_deref(), Some("INSERT 2"));
        let q = proxy.query(update).await;
        assert_eq!(q.txn_started_at_ms, started);
        assert!(q.idle_in_txn_ms.is_some());
        assert_eq!(proxy.query("commit").await.txn_started_at_ms, started);
        let q = proxy.query("select 1 as after").await;
        assert_eq!(q.txn_started_at_ms, None);
    }
}

#[tokio::test]
#[ignore = "needs QUERYTAP_TEST_SQLSERVER"]
async fn large_results_match_a_direct_connection() {
    let sql = "select top 20000 a.object_id, a.name, replicate(cast('x' as varchar(max)), \
               case when row_number() over (order by a.object_id, b.object_id) % 4000 = 0 \
               then 300000 else 5 end) as big \
               from master.sys.all_objects a cross join master.sys.all_objects b \
               order by a.object_id, b.object_id";
    let read = |rows: Vec<Vec<tiberius::Row>>| -> Vec<(i32, String, String)> {
        let text = |r: &tiberius::Row, i| r.get::<&str, _>(i).unwrap().to_owned();
        rows[0]
            .iter()
            .map(|r| (r.get(0).unwrap(), text(r, 1), text(r, 2)))
            .collect()
    };
    for server in servers() {
        let mut proxy = start(&server.addr, CaptureLevel::Responses, None).await;
        let mut client = proxy.client(&server).await;
        let mut direct = connect(&server.addr, &server).await.unwrap();
        let through = read(run(&mut client, sql).await.unwrap());
        assert!(through == read(run(&mut direct, sql).await.unwrap()));
        let q = proxy.query(sql).await;
        assert_eq!(q.rows, Some(20_000));
        assert!(q.bytes > 1_500_000);
        let response = q.response.unwrap();
        assert!(response.truncated);
        assert_eq!(response.rows.len(), 100);
    }
}

#[tokio::test]
#[ignore = "needs QUERYTAP_TEST_SQLSERVER"]
async fn reports_waiting_queries() {
    for server in servers() {
        let wait = Some(Duration::from_millis(200));
        let mut proxy = start(&server.addr, CaptureLevel::Parameters, wait).await;
        let mut client = proxy.client(&server).await;
        let sql = "waitfor delay '00:00:00.6'";
        run(&mut client, sql).await.unwrap();
        let events = proxy
            .until(|e| matches!(e, Event::Query(q) if &*q.sql == sql))
            .await;
        assert!(
            events
                .iter()
                .any(|e| matches!(e, Event::QueryWaiting { waited_ms, .. } if *waited_ms >= 200))
        );
    }
}

#[tokio::test]
async fn an_unreachable_server_gives_a_login_error() {
    let proxy = start("127.0.0.1:1", CaptureLevel::Parameters, None).await;
    let server = Server {
        user: "app".into(),
        password: String::new(),
        addr: String::new(),
    };
    let addr = proxy.listener.local_addr().to_string();
    let error = connect(&addr, &server).await.err().unwrap().to_string();
    assert!(
        error.contains("QueryTap could not reach 127.0.0.1:1"),
        "{error}"
    );
}

#[tokio::test]
async fn refuses_tls_settings() {
    let (sink, _events) = channel(1);
    let config = ListenerConfig {
        id: 1,
        engine: Engine::SqlServer,
        bind: "127.0.0.1:0".parse().unwrap(),
        upstream: "localhost:1433".into(),
        capture: Arc::default(),
        tls: TlsConfig::default(),
        client_tls: None,
        waiting_after: None,
    };
    assert!(Listener::start(config, sink).await.is_err());
}
