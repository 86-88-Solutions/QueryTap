//! The MCP server over a store with a few captured queries.

use std::sync::Arc;

use querytap_core::{Core, Notify, Secrets, now_ms, secrets::Memory};
use querytap_mcp::{Host, Info, LATEST, Reply, handle};
use querytap_proxy::{Event, Protocol, QueryEvent};
use querytap_store::{ListenerDef, QueryRecord};
use serde_json::{Value, json};

struct Quiet;

impl Notify for Quiet {
    fn queries(&self, _: Vec<QueryRecord>) {}
    fn listeners_changed(&self) {}
}

const INFO: Info = Info {
    name: "querytap-test",
    version: "0.0.0",
};

fn core(dir: &tempfile::TempDir) -> Core {
    let secrets: Arc<dyn Secrets> = Arc::new(Memory::default());
    let core = Core::new(
        dir.path(),
        secrets,
        Arc::new(Quiet),
        tokio::runtime::Handle::current(),
    )
    .unwrap();
    let def = ListenerDef {
        id: 0,
        name: "orders".into(),
        engine: Default::default(),
        bind_host: "127.0.0.1".into(),
        bind_port: 6543,
        upstream_host: "db".into(),
        upstream_port: 5432,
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
    core
}

fn query(sql: &str, duration_ms: u64) -> Event {
    Event::Query(QueryEvent {
        listener: 1,
        connection: 1,
        started_at_ms: now_ms(),
        duration_us: duration_ms * 1000,
        sql: sql.into(),
        params: vec![Some("4111 1111 1111 1111".into())],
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

fn rpc(core: &Core, method: &str, params: Value) -> Value {
    match handle(
        core,
        INFO,
        json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params }),
    ) {
        Reply::Json(v) => v,
        Reply::Accepted => panic!("{method} got no reply"),
    }
}

fn meta() -> Value {
    json!({ "io.modelcontextprotocol/protocolVersion": LATEST })
}

/// Calls a tool on the newest protocol and returns its structured result.
fn tool(core: &Core, name: &str, arguments: Value) -> Value {
    let reply = rpc(
        core,
        "tools/call",
        json!({ "name": name, "arguments": arguments, "_meta": meta() }),
    );
    let result = &reply["result"];
    assert_eq!(result["resultType"], "complete", "{reply}");
    assert_eq!(result["isError"], false, "{reply}");
    result["structuredContent"].clone()
}

#[tokio::test(flavor = "multi_thread")]
async fn speaks_both_protocol_eras() {
    let dir = tempfile::tempdir().unwrap();
    let core = core(&dir);

    let discover = rpc(&core, "server/discover", json!({ "_meta": meta() }));
    let result = &discover["result"];
    assert_eq!(result["resultType"], "complete");
    assert_eq!(result["supportedVersions"][0], LATEST);
    assert!(result["capabilities"]["tools"].is_object());
    assert_eq!(
        result["_meta"]["io.modelcontextprotocol/serverInfo"]["name"],
        "querytap-test"
    );

    let old = rpc(
        &core,
        "initialize",
        json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "t", "version": "1" } }),
    );
    assert_eq!(old["result"]["protocolVersion"], "2025-06-18");
    assert!(old["result"].get("resultType").is_none());
    let newest_old = rpc(
        &core,
        "initialize",
        json!({ "protocolVersion": "2099-01-01" }),
    );
    assert_eq!(newest_old["result"]["protocolVersion"], "2025-11-25");

    let unknown = rpc(
        &core,
        "tools/list",
        json!({ "_meta": { "io.modelcontextprotocol/protocolVersion": "2030-01-01" } }),
    );
    assert_eq!(unknown["error"]["code"], -32022);
    assert_eq!(unknown["error"]["data"]["supported"][0], LATEST);

    let tools = rpc(&core, "tools/list", json!({ "_meta": meta() }));
    let names: Vec<&str> = tools["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "list_listeners",
            "list_issues",
            "query_stats",
            "search_queries",
            "get_query",
            "get_plan"
        ]
    );
    for t in tools["result"]["tools"].as_array().unwrap() {
        assert_eq!(t["annotations"]["readOnlyHint"], true);
    }
    assert_eq!(tools["result"]["cacheScope"], "public");

    // Writes and unknown methods aren't there.
    let write = rpc(
        &core,
        "tools/call",
        json!({ "name": "clear_captures", "_meta": meta() }),
    );
    assert_eq!(write["error"]["code"], -32602);
    assert_eq!(
        rpc(&core, "resources/list", json!({}))["error"]["code"],
        -32601
    );

    // Notifications get no answer.
    let note = handle(
        &core,
        INFO,
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
    );
    assert_eq!(note, Reply::Accepted);
}

#[tokio::test(flavor = "multi_thread")]
async fn tools_return_masked_values() {
    let dir = tempfile::tempdir().unwrap();
    let core = core(&dir);
    // Stored raw, as with masking off when they were captured.
    core.store()
        .insert(&[
            query(
                "select id from orders where email = 'jane@example.com'",
                2_000,
            ),
            query("select id from cards where number = $1", 3),
        ])
        .unwrap();

    let listeners = tool(&core, "list_listeners", json!({}));
    assert_eq!(listeners["listeners"][0]["name"], "orders");
    assert_eq!(listeners["listeners"][0]["upstream"], "db:5432");

    let found = tool(&core, "search_queries", json!({}));
    let text = found.to_string();
    assert_eq!(found["queries"].as_array().unwrap().len(), 2, "{text}");
    assert!(!text.contains("jane@example.com"), "{text}");
    assert!(!text.contains("4111"), "{text}");

    // A search can't find a masked value.
    let probe = tool(&core, "search_queries", json!({ "text": "jane" }));
    assert_eq!(probe["queries"], json!([]));

    let slow = tool(&core, "list_issues", json!({ "rule": "slow_query" }));
    let issue = &slow["issues"][0];
    assert_eq!(issue["rule"], "slow_query", "{slow}");
    assert!(!issue.to_string().contains("jane@example.com"));

    let id = issue["latestQueryId"].as_i64().unwrap();
    let one = tool(&core, "get_query", json!({ "id": id }));
    assert_eq!(one["id"], id);
    assert_eq!(one["listener"], "orders");
    assert_eq!(one["hasPlan"], false);
    assert!(!one.to_string().contains("jane@example.com"));

    let stats = tool(&core, "query_stats", json!({ "sinceMinutes": 5 }));
    assert_eq!(stats["shapes"].as_array().unwrap().len(), 2, "{stats}");

    // Tool failures come back as results the model reads.
    let reply = rpc(
        &core,
        "tools/call",
        json!({ "name": "get_plan", "arguments": { "queryId": id } }),
    );
    assert_eq!(reply["result"]["isError"], true);
    assert!(
        reply["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("no saved plan")
    );
    let bad = rpc(
        &core,
        "tools/call",
        json!({ "name": "get_query", "arguments": { "id": "x" } }),
    );
    assert_eq!(bad["result"]["isError"], true);
}

struct Test {
    core: Core,
    token: String,
}

impl Host for Test {
    fn core(&self) -> &Core {
        &self.core
    }
    fn info(&self) -> Info {
        INFO
    }
    fn authorize(&self, token: &str) -> Option<String> {
        (token == self.token).then(|| "tester".into())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn http_needs_a_token_and_a_local_origin() {
    let dir = tempfile::tempdir().unwrap();
    // Made at run time, so no fixed credential sits in the code.
    let token = format!("qtm_{}", now_ms());
    let host = Arc::new(Test {
        core: core(&dir),
        token: token.clone(),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/mcp", listener.local_addr().unwrap());
    tokio::spawn(querytap_mcp::serve(listener, host));
    let http = reqwest::Client::new();
    let body = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });

    let anonymous = http.post(&url).json(&body).send().await.unwrap();
    assert_eq!(anonymous.status(), 401);
    assert_eq!(anonymous.headers()["www-authenticate"], "Bearer");

    let ok = http
        .post(&url)
        .bearer_auth(&token)
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(ok.status(), 200);
    let reply: Value = ok.json().await.unwrap();
    assert_eq!(reply["result"]["tools"].as_array().unwrap().len(), 6);

    let foreign = http
        .post(&url)
        .bearer_auth(&token)
        .header("origin", "https://example.com")
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(foreign.status(), 403);

    let note = json!({ "jsonrpc": "2.0", "method": "notifications/initialized" });
    let accepted = http
        .post(&url)
        .bearer_auth(&token)
        .json(&note)
        .send()
        .await
        .unwrap();
    assert_eq!(accepted.status(), 202);

    let stream = http.get(&url).bearer_auth(&token).send().await.unwrap();
    assert_eq!(stream.status(), 405);

    let version = http
        .post(&url)
        .bearer_auth(&token)
        .header("mcp-protocol-version", "1999-01-01")
        .json(&body)
        .send()
        .await
        .unwrap();
    assert_eq!(version.status(), 400);

    let broken = http
        .post(&url)
        .bearer_auth(&token)
        .header("content-type", "application/json")
        .body("{not json")
        .send()
        .await
        .unwrap();
    assert_eq!(broken.status(), 400);
    let reply: Value = broken.json().await.unwrap();
    assert_eq!(reply["error"]["code"], -32700);

    let untyped = http
        .post(&url)
        .bearer_auth(&token)
        .body(body.to_string())
        .send()
        .await
        .unwrap();
    assert_eq!(untyped.status(), 415);
}
