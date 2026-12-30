//! Ask AI: sends a query, its plan and its findings to a language model and returns the answer.
//! Shared by the desktop app (key in the OS keychain) and querytapd (an optional team key).
//! Nothing is sent until someone asks.

mod topics;

use std::time::Duration;

use querytap_proxy::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub use topics::{
    CONTEXT_TOKENS, IndexFacts, QueryLine, ReplayFacts, ShapeLine, TimelineFacts, Topic, WaitLine,
    index_prompt, regressions, replay_prompt, timeline_prompt, topic_prompt,
};

const TIMEOUT: Duration = Duration::from_secs(60);
const ANTHROPIC_URL: &str = "https://api.anthropic.com/v1/messages";
const ANTHROPIC_VERSION: &str = "2023-06-01";
const MAX_TOKENS: u32 = 2048;
/// Plans and SQL beyond this many characters are cut, so a huge statement cannot blow the limit.
const MAX_TEXT: usize = 24_000;

const SYSTEM: &str = "You are a database performance expert helping a developer who watches the \
traffic between their application and a SQL database. Answer in Markdown. Cover three things, in \
this order, under short headings: what the query does, why it is slow or was flagged, and a \
suggested fix. Put every SQL statement in a fenced ```sql block. Parameter values and literals \
may be masked as placeholders; do not guess them. Write SQL for the database the message names, \
in its syntax and with features its version has. Be concrete and brief.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Anthropic,
    Openai,
    Local,
}

/// The non-secret settings. The key is not here.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub kind: Option<Kind>,
    /// The preset the form was filled from, so the form can show it again.
    pub preset: String,
    pub base_url: String,
    pub model: String,
}

impl Settings {
    pub fn needs_key(&self) -> bool {
        self.kind != Some(Kind::Local)
    }

    pub fn complete(&self) -> bool {
        match self.kind {
            None => false,
            Some(Kind::Anthropic) => !self.model.trim().is_empty(),
            Some(_) => !self.model.trim().is_empty() && !self.base_url.trim().is_empty(),
        }
    }
}

/// What the app knows about the thing the user asks about.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Request {
    pub query_id: Option<i64>,
    /// A plan shown in the app, when it is not the stored one.
    pub plan: Option<Value>,
    /// Findings of the issue the user asks about.
    pub findings: Vec<Finding>,
    /// What the question is about. A query unless an analysis view says otherwise.
    pub topic: Topic,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Finding {
    pub rule: String,
    pub detail: String,
}

/// The facts a prompt is built from. All of them are already masked by the capture layer.
#[derive(Debug, Clone, Default)]
pub struct Context {
    pub sql: String,
    /// Only set when masking is on.
    pub params: Option<Vec<Option<String>>>,
    pub plan: Option<Value>,
    pub findings: Vec<Finding>,
    pub duration_us: Option<u64>,
    pub rows: Option<u64>,
    /// The listener's engine.
    pub engine: Engine,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Prompt {
    pub system: String,
    pub user: String,
}

/// What the confirmation dialog shows: the prompt, and the request body exactly as it will be
/// sent, when the provider is known. The API key travels in a header, never in the body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub system: String,
    pub user: String,
    pub body: Option<String>,
}

impl Preview {
    pub fn new(prompt: Prompt, settings: Option<&Settings>) -> Self {
        let body = settings
            .filter(|s| s.complete())
            .map(|s| build_request(s, None, &prompt).body_text());
        Self {
            system: prompt.system,
            user: prompt.user,
            body,
        }
    }
}

/// Gathers what a prompt needs from the store. `view` and `view_plan` let a server mask
/// values again for a viewer; the app passes them through.
pub fn context(
    store: &querytap_store::Store,
    engine_of: impl Fn(u64) -> Engine,
    request: Request,
    view: impl Fn(querytap_store::QueryRecord) -> querytap_store::QueryRecord,
    view_plan: impl Fn(Value) -> Value,
) -> Result<Context, String> {
    let err = |e: querytap_store::Error| e.to_string();
    let mut ctx = Context {
        plan: request.plan,
        findings: request.findings,
        ..Default::default()
    };
    let Some(id) = request.query_id else {
        return Err("There is no query to ask about.".into());
    };
    let found = store
        .queries(&querytap_store::QueryFilter {
            before: Some(id + 1),
            after: Some(id - 1),
            limit: 1,
            ..Default::default()
        })
        .map_err(err)?;
    let q = view(
        found
            .into_iter()
            .next()
            .ok_or("This query is no longer stored.")?,
    );
    // The stored SQL and values are already masked. With masking off, values are not sent.
    let masking = store.masking().map_err(err)?;
    ctx.params = (masking.mode != querytap_store::MaskMode::Off).then(|| q.params.clone());
    ctx.sql = q.sql.to_string();
    ctx.duration_us = Some(q.duration_us);
    ctx.rows = q.rows;
    ctx.engine = engine_of(q.listener);
    if ctx.plan.is_none() {
        ctx.plan = store.plan(id).map_err(err)?;
    }
    ctx.plan = ctx.plan.map(view_plan);
    if ctx.findings.is_empty() {
        ctx.findings = q
            .issues
            .iter()
            .map(|i| Finding {
                rule: i.rule.as_str().to_owned(),
                detail: i.detail.clone(),
            })
            .collect();
    }
    Ok(ctx)
}

fn clip(text: &str) -> String {
    if text.chars().count() <= MAX_TEXT {
        return text.to_owned();
    }
    let cut: String = text.chars().take(MAX_TEXT).collect();
    format!("{cut}\n... (cut)")
}

fn plan_text(node: &Value, depth: usize, out: &mut String) {
    let text = |k: &str| node.get(k).and_then(Value::as_str);
    let num = |k: &str| node.get(k).and_then(Value::as_f64);
    out.push_str(&"  ".repeat(depth));
    out.push_str(text("kind").unwrap_or("?"));
    if let Some(relation) = text("relation") {
        out.push_str(&format!(" on {relation}"));
    }
    if let Some(cost) = num("totalCost") {
        out.push_str(&format!(" cost={cost}"));
    }
    if let Some(rows) = num("rows") {
        out.push_str(&format!(" rows={rows}"));
    }
    if let Some(ms) = num("actualMs") {
        out.push_str(&format!(" actual_ms={ms}"));
    }
    if let Some(rows) = num("actualRows") {
        out.push_str(&format!(" actual_rows={rows}"));
    }
    if let Some(loops) = num("loops") {
        out.push_str(&format!(" loops={loops}"));
    }
    out.push('\n');
    for detail in node
        .get("details")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let label = detail.get("label").and_then(Value::as_str).unwrap_or("");
        let value = detail.get("value").and_then(Value::as_str).unwrap_or("");
        out.push_str(&format!("{}  {label}: {value}\n", "  ".repeat(depth)));
    }
    for child in node
        .get("children")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        plan_text(child, depth + 1, out);
    }
}

/// The database as the prompt names it: the engine, and the version when a plan carries it.
fn database(engine: Engine, plan: Option<&Value>) -> String {
    let version = plan
        .and_then(|p| p.get("serverVersion"))
        .and_then(Value::as_str);
    match (engine, version) {
        (Engine::Postgres, Some(v)) => format!("PostgreSQL {v}"),
        (Engine::Postgres, None) => "PostgreSQL".to_owned(),
        // MariaDB reports versions such as `11.8.2-MariaDB-ubu2404`.
        (Engine::MySql, Some(v)) if v.contains("MariaDB") => {
            format!("MariaDB {}", v.split("-MariaDB").next().unwrap_or(v))
        }
        (Engine::MySql, Some(v)) => format!("MySQL {}", v.split('-').next().unwrap_or(v)),
        (Engine::MySql, None) => "MySQL or MariaDB".to_owned(),
        (Engine::SqlServer, Some(v)) => format!("SQL Server {v}"),
        (Engine::SqlServer, None) => "SQL Server".to_owned(),
    }
}

/// The prompt, as it will be sent. The confirmation dialog shows exactly this.
pub fn build_prompt(ctx: &Context) -> Prompt {
    let mut user = format!("Database: {}\n\n", database(ctx.engine, ctx.plan.as_ref()));
    user.push_str("Query:\n```sql\n");
    user.push_str(&clip(ctx.sql.trim()));
    user.push_str("\n```\n");
    if let Some(us) = ctx.duration_us {
        user.push_str(&format!("\nDuration: {:.1} ms\n", us as f64 / 1000.0));
    }
    if let Some(rows) = ctx.rows {
        user.push_str(&format!("Rows: {rows}\n"));
    }
    if let Some(params) = ctx.params.as_ref().filter(|p| !p.is_empty()) {
        user.push_str("\nParameters (masked as set in QueryTap):\n");
        for (i, p) in params.iter().enumerate() {
            // MySQL placeholders are `?`, numbered here in the order they appear.
            let name = match ctx.engine {
                Engine::Postgres => format!("${}", i + 1),
                Engine::MySql => format!("? #{}", i + 1),
                Engine::SqlServer => format!("Parameter {}", i + 1),
            };
            match p {
                Some(v) => user.push_str(&format!("{name} = {v}\n")),
                None => user.push_str(&format!("{name} = NULL\n")),
            }
        }
    }
    if let Some(plan) = &ctx.plan {
        let mut text = String::new();
        plan_text(plan.get("root").unwrap_or(plan), 0, &mut text);
        let kind = if plan.get("analyzed").and_then(Value::as_bool) == Some(true) {
            "EXPLAIN ANALYZE"
        } else {
            "EXPLAIN"
        };
        user.push_str(&format!("\nPlan ({kind}):\n```\n{}```\n", clip(&text)));
    }
    if !ctx.findings.is_empty() {
        user.push_str("\nFindings from QueryTap:\n");
        for f in &ctx.findings {
            user.push_str(&format!("- {}: {}\n", f.rule, f.detail));
        }
    }
    user.push_str("\nExplain what this query does, why it is slow or flagged, and suggest a fix.");
    Prompt {
        system: SYSTEM.to_owned(),
        user,
    }
}

fn loopback(url: &reqwest::Url) -> bool {
    matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
}

fn client(url: &reqwest::Url) -> Result<reqwest::Client, String> {
    let mut builder = reqwest::Client::builder().timeout(TIMEOUT);
    if loopback(url) {
        builder = builder.no_proxy();
    }
    builder
        .build()
        .map_err(|e| format!("Could not set up the HTTP client: {e}"))
}

fn join(base: &str, path: &str) -> String {
    format!("{}/{path}", base.trim().trim_end_matches('/'))
}

/// A request ready to send: URL, headers and JSON body.
#[derive(Debug, Clone, PartialEq)]
pub struct Built {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Value,
}

impl Built {
    /// The body as the bytes that go on the wire, which the preview shows too.
    pub fn body_text(&self) -> String {
        serde_json::to_string(&self.body).unwrap_or_default()
    }
}

pub fn build_request(settings: &Settings, key: Option<&str>, prompt: &Prompt) -> Built {
    match settings.kind {
        Some(Kind::Anthropic) => Built {
            url: ANTHROPIC_URL.to_owned(),
            headers: vec![
                ("x-api-key".into(), key.unwrap_or_default().to_owned()),
                ("anthropic-version".into(), ANTHROPIC_VERSION.into()),
            ],
            body: json!({
                "model": settings.model,
                "max_tokens": MAX_TOKENS,
                "system": prompt.system,
                "messages": [{"role": "user", "content": prompt.user}],
            }),
        },
        _ => {
            let mut headers = vec![];
            if let Some(key) = key.filter(|k| !k.is_empty()) {
                headers.push(("authorization".into(), format!("Bearer {key}")));
            }
            Built {
                url: join(&settings.base_url, "chat/completions"),
                headers,
                body: json!({
                    "model": settings.model,
                    "max_tokens": MAX_TOKENS,
                    "messages": [
                        {"role": "system", "content": prompt.system},
                        {"role": "user", "content": prompt.user},
                    ],
                }),
            }
        }
    }
}

/// Pulls the text out of either response style.
pub fn answer_text(kind: Kind, body: &Value) -> Option<String> {
    let text = match kind {
        Kind::Anthropic => body
            .get("content")?
            .as_array()?
            .iter()
            .filter_map(|b| b.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n"),
        _ => body
            .pointer("/choices/0/message/content")?
            .as_str()?
            .to_owned(),
    };
    Some(text).filter(|t| !t.trim().is_empty())
}

fn failure(status: reqwest::StatusCode, body: &str) -> String {
    let detail = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| {
            v.pointer("/error/message")
                .or_else(|| v.get("error"))
                .or_else(|| v.get("message"))
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .unwrap_or_else(|| body.chars().take(300).collect());
    let what = match status.as_u16() {
        401 | 403 => "The provider rejected the API key.",
        404 => {
            "The provider does not know this URL or model. Check the base URL and the model name."
        }
        429 => "The provider says you sent too many requests or are out of quota. Try again later.",
        500..=599 => "The provider had an error. Try again later.",
        _ => "The provider refused the request.",
    };
    if detail.trim().is_empty() {
        format!("{what} (HTTP {})", status.as_u16())
    } else {
        format!("{what} (HTTP {}: {})", status.as_u16(), detail.trim())
    }
}

fn transport(e: reqwest::Error) -> String {
    if e.is_timeout() {
        "The provider did not answer within 60 seconds.".into()
    } else if e.is_connect() {
        "Could not connect to the provider. Check the base URL, your network, and that a local \
         runner is running."
            .into()
    } else {
        format!("The request failed: {}", e.without_url())
    }
}

async fn post(built: &Built) -> Result<Value, String> {
    let url: reqwest::Url = built
        .url
        .parse()
        .map_err(|_| format!("{} is not a valid URL.", built.url))?;
    let mut req = client(&url)?
        .post(url)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .body(built.body_text());
    for (k, v) in &built.headers {
        req = req.header(k, v);
    }
    let res = req.send().await.map_err(transport)?;
    let status = res.status();
    let text = res.text().await.map_err(transport)?;
    if !status.is_success() {
        return Err(failure(status, &text));
    }
    serde_json::from_str(&text).map_err(|_| "The provider sent a reply that is not JSON.".into())
}

pub async fn ask(
    settings: &Settings,
    key: Option<&str>,
    prompt: &Prompt,
) -> Result<String, String> {
    let kind = settings
        .kind
        .ok_or("Choose a provider in Settings > Ask AI.")?;
    let body = post(&build_request(settings, key, prompt)).await?;
    answer_text(kind, &body).ok_or_else(|| "The model sent back no text.".into())
}

/// Sends a tiny request to check the URL, the key and the model.
pub async fn test(settings: &Settings, key: Option<&str>) -> Result<(), String> {
    let prompt = Prompt {
        system: "Reply with the single word ok.".into(),
        user: "ping".into(),
    };
    let mut built = build_request(settings, key, &prompt);
    built.body["max_tokens"] = json!(8);
    let kind = settings.kind.ok_or("Choose a provider first.")?;
    let body = post(&built).await?;
    answer_text(kind, &body)
        .map(|_| ())
        .ok_or_else(|| "The provider answered, but sent back no text.".into())
}

/// The models a local runner or an OpenAI-compatible host lists, from `GET {base}/models`.
pub async fn models(base_url: &str, key: Option<&str>) -> Result<Vec<String>, String> {
    let url: reqwest::Url = join(base_url, "models")
        .parse()
        .map_err(|_| format!("{base_url} is not a valid URL."))?;
    let mut req = client(&url)?.get(url);
    if let Some(key) = key.filter(|k| !k.is_empty()) {
        req = req.bearer_auth(key);
    }
    let res = req.send().await.map_err(transport)?;
    let status = res.status();
    let text = res.text().await.map_err(transport)?;
    if !status.is_success() {
        return Err(failure(status, &text));
    }
    let body: Value =
        serde_json::from_str(&text).map_err(|_| "The provider sent a reply that is not JSON.")?;
    let mut ids: Vec<String> = body
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|m| m.get("id").and_then(Value::as_str).map(str::to_owned))
        .collect();
    ids.sort();
    Ok(ids)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn ctx() -> Context {
        Context {
            sql: "select * from orders where id = $1".into(),
            params: Some(vec![Some("42".into()), None]),
            plan: Some(json!({
                "analyzed": false,
                "root": {"kind": "Seq Scan", "relation": "orders", "details": [],
                         "totalCost": 12.5, "rows": 100, "children": []},
            })),
            findings: vec![Finding {
                rule: "full_scan".into(),
                detail: "Seq Scan on orders".into(),
            }],
            duration_us: Some(1500),
            rows: Some(1),
            engine: Engine::Postgres,
        }
    }

    #[test]
    fn prompt_names_the_database() {
        assert!(
            build_prompt(&ctx())
                .user
                .starts_with("Database: PostgreSQL\n")
        );
        let mut c = ctx();
        c.engine = Engine::MySql;
        c.sql = "select * from orders where id = ?".into();
        let p = build_prompt(&c).user;
        assert!(p.starts_with("Database: MySQL or MariaDB\n"), "{p}");
        assert!(p.contains("? #1 = 42"));
        c.plan = Some(
            json!({"serverVersion": "11.8.2-MariaDB-ubu2404", "root": {"kind": "Table scan"}}),
        );
        assert!(
            build_prompt(&c)
                .user
                .starts_with("Database: MariaDB 11.8.2\n")
        );
        c.plan = Some(json!({"serverVersion": "8.4.7", "root": {"kind": "Table scan"}}));
        assert!(build_prompt(&c).user.starts_with("Database: MySQL 8.4.7\n"));
    }

    #[test]
    fn prompt_has_sql_params_plan_and_findings() {
        let p = build_prompt(&ctx()).user;
        assert!(p.contains("select * from orders where id = $1"));
        assert!(p.contains("$1 = 42"));
        assert!(p.contains("$2 = NULL"));
        assert!(p.contains("Seq Scan on orders cost=12.5 rows=100"));
        assert!(p.contains("- full_scan: Seq Scan on orders"));
        assert!(p.contains("Duration: 1.5 ms"));
    }

    #[test]
    fn prompt_has_no_params_when_withheld() {
        let mut c = ctx();
        c.params = None;
        let p = build_prompt(&c).user;
        assert!(!p.contains("Parameters"));
        assert!(!p.contains("42"));
    }

    #[test]
    fn long_text_is_cut() {
        let c = Context {
            sql: "x".repeat(MAX_TEXT + 10),
            ..Default::default()
        };
        assert!(build_prompt(&c).user.contains("(cut)"));
    }

    fn settings(kind: Kind, base: &str) -> Settings {
        Settings {
            kind: Some(kind),
            preset: String::new(),
            base_url: base.into(),
            model: "m1".into(),
        }
    }

    #[test]
    fn anthropic_request_shape() {
        let prompt = build_prompt(&ctx());
        let r = build_request(&settings(Kind::Anthropic, ""), Some("sk-x"), &prompt);
        assert_eq!(r.url, "https://api.anthropic.com/v1/messages");
        assert!(r.headers.contains(&("x-api-key".into(), "sk-x".into())));
        assert!(
            r.headers
                .contains(&("anthropic-version".into(), "2023-06-01".into()))
        );
        assert_eq!(r.body["model"], "m1");
        assert_eq!(r.body["system"], prompt.system);
        assert_eq!(r.body["messages"][0]["role"], "user");
        assert_eq!(r.body["messages"][0]["content"], prompt.user);
        assert!(r.body["max_tokens"].is_number());
    }

    #[test]
    fn openai_request_shape() {
        let prompt = build_prompt(&ctx());
        let r = build_request(
            &settings(Kind::Openai, "https://openrouter.ai/api/v1/"),
            Some("k"),
            &prompt,
        );
        assert_eq!(r.url, "https://openrouter.ai/api/v1/chat/completions");
        assert_eq!(r.headers, vec![("authorization".into(), "Bearer k".into())]);
        assert_eq!(r.body["messages"][0]["role"], "system");
        assert_eq!(r.body["messages"][1]["content"], prompt.user);
        let local = build_request(
            &settings(Kind::Local, "http://localhost:11434/v1"),
            None,
            &prompt,
        );
        assert!(local.headers.is_empty());
    }

    #[test]
    fn reads_both_answer_styles() {
        let a = json!({"content": [{"type": "text", "text": "hi"}]});
        assert_eq!(answer_text(Kind::Anthropic, &a).as_deref(), Some("hi"));
        let o = json!({"choices": [{"message": {"content": "yo"}}]});
        assert_eq!(answer_text(Kind::Openai, &o).as_deref(), Some("yo"));
        assert_eq!(answer_text(Kind::Openai, &json!({})), None);
    }

    /// Serves one canned reply and hands back the raw request it got.
    async fn serve(reply: &'static str) -> (String, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/v1", listener.local_addr().unwrap());
        let task = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                let n = sock.read(&mut chunk).await.unwrap();
                buf.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&buf).into_owned();
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let len = head
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .map(|v| v.trim().parse::<usize>().unwrap())
                        })
                        .unwrap_or(0);
                    if body.len() >= len {
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
            let head = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                reply.len()
            );
            sock.write_all(head.as_bytes()).await.unwrap();
            String::from_utf8_lossy(&buf).into_owned()
        });
        (base, task)
    }

    #[tokio::test]
    async fn asks_an_openai_compatible_server() {
        let (base, got) = serve(r#"{"choices":[{"message":{"content":"Answer text"}}]}"#).await;
        let s = settings(Kind::Local, &base);
        let text = ask(&s, None, &build_prompt(&ctx())).await.unwrap();
        assert_eq!(text, "Answer text");
        let raw = got.await.unwrap();
        assert!(raw.starts_with("POST /v1/chat/completions"));
        let body: Value = serde_json::from_str(raw.split_once("\r\n\r\n").unwrap().1).unwrap();
        assert_eq!(body["model"], "m1");
        assert_eq!(body["messages"][0]["role"], "system");
    }

    #[test]
    fn query_prompt_snapshot() {
        crate::topics::tests::snapshot("query", &build_prompt(&ctx()));
    }

    #[tokio::test]
    async fn the_preview_body_is_what_goes_on_the_wire() {
        let (base, got) = serve(r#"{"choices":[{"message":{"content":"ok"}}]}"#).await;
        let s = settings(Kind::Openai, &base);
        let prompt = build_prompt(&ctx());
        let preview = Preview::new(prompt.clone(), Some(&s));
        ask(&s, Some("secret-key"), &prompt).await.unwrap();
        let raw = got.await.unwrap();
        let (head, body) = raw.split_once("\r\n\r\n").unwrap();
        assert_eq!(Some(body), preview.body.as_deref());
        // The key goes in a header, so the preview never shows it.
        assert!(head.contains("secret-key") && !body.contains("secret-key"));
        let anthropic = Preview::new(prompt, Some(&settings(Kind::Anthropic, "")));
        assert!(
            anthropic
                .body
                .unwrap()
                .starts_with(r#"{"max_tokens":2048,"messages":"#)
        );
        assert_eq!(Preview::new(build_prompt(&ctx()), None).body, None);
    }

    #[test]
    fn requests_without_a_topic_ask_about_a_query() {
        let r: Request = serde_json::from_value(json!({"queryId": 4})).unwrap();
        assert_eq!(r.topic, Topic::Query);
        let r: Request = serde_json::from_value(json!({
            "topic": {"kind": "timeline", "fromMs": 1, "untilMs": 2, "lockWait": 9}
        }))
        .unwrap();
        assert_eq!(r.topic.label(), "lock wait");
    }

    #[tokio::test]
    async fn lists_models() {
        let (base, got) = serve(r#"{"data":[{"id":"b"},{"id":"a"}]}"#).await;
        assert_eq!(models(&base, None).await.unwrap(), vec!["a", "b"]);
        assert!(got.await.unwrap().starts_with("GET /v1/models"));
    }

    #[tokio::test]
    async fn explains_a_refused_connection() {
        let s = settings(Kind::Local, "http://127.0.0.1:1/v1");
        let err = ask(&s, None, &build_prompt(&ctx())).await.unwrap_err();
        assert!(err.contains("Could not connect"), "{err}");
    }

    #[test]
    fn failure_messages_are_plain() {
        let m = failure(
            reqwest::StatusCode::UNAUTHORIZED,
            r#"{"error":{"message":"bad key"}}"#,
        );
        assert!(m.contains("rejected the API key") && m.contains("bad key"));
    }
}
