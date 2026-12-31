use rusqlite::params;
use serde::{Deserialize, Serialize};

use querytap_proxy::{CaptureLevel, Engine};

use crate::{Result, Store};

/// A listener as the user configured it. `id` is 0 until it is first saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListenerDef {
    pub id: u64,
    pub name: String,
    /// The wire protocol: `postgres`, `mysql` for MySQL and MariaDB, or `sqlserver`.
    #[serde(default)]
    pub engine: Engine,
    pub bind_host: String,
    pub bind_port: u16,
    pub upstream_host: String,
    pub upstream_port: u16,
    pub auto_start: bool,
    /// `off`, `no-verify` or `verify`.
    pub tls_mode: String,
    /// Paths to PEM files. Empty when unset.
    pub tls_ca_file: String,
    pub tls_client_cert: String,
    pub tls_client_key: String,
    /// `off`, `allow` or `require`: whether clients may use TLS to reach this listener.
    pub client_tls: String,
    /// Where the client certificate comes from: `local` (QueryTap's CA), `ca` (the user's CA files
    /// sign it) or `certificate` (used as is). Paths to PEM files, empty for `local`.
    pub client_tls_source: String,
    pub client_tls_cert: String,
    pub client_tls_key: String,
    #[serde(default)]
    pub capture: CaptureLevel,
}

impl Store {
    pub fn listeners(&self) -> Result<Vec<ListenerDef>> {
        let mut stmt = self.conn.prepare_cached(
            "select id, name, bind_host, bind_port, upstream_host, upstream_port, auto_start,
             tls_mode, tls_ca_file, tls_client_cert, tls_client_key, capture, client_tls,
             client_tls_source, client_tls_cert, client_tls_key, engine
             from listeners order by name, id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(ListenerDef {
                id: r.get(0)?,
                name: r.get(1)?,
                bind_host: r.get(2)?,
                bind_port: r.get(3)?,
                upstream_host: r.get(4)?,
                upstream_port: r.get(5)?,
                auto_start: r.get(6)?,
                tls_mode: r.get(7)?,
                tls_ca_file: r.get(8)?,
                tls_client_cert: r.get(9)?,
                tls_client_key: r.get(10)?,
                capture: CaptureLevel::parse(&r.get::<_, String>(11)?).unwrap_or_default(),
                client_tls: r.get(12)?,
                client_tls_source: r.get(13)?,
                client_tls_cert: r.get(14)?,
                client_tls_key: r.get(15)?,
                engine: Engine::parse(&r.get::<_, String>(16)?).unwrap_or_default(),
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Inserts a new listener or updates an existing one, and returns it with its id.
    pub fn save_listener(&mut self, def: &ListenerDef) -> Result<ListenerDef> {
        let id = self.conn.query_row(
            "insert into listeners
             (id, name, bind_host, bind_port, upstream_host, upstream_port, auto_start,
              tls_mode, tls_ca_file, tls_client_cert, tls_client_key, capture, client_tls,
              client_tls_source, client_tls_cert, client_tls_key, engine)
             values (nullif(?1, 0), ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
             on conflict (id) do update set name = ?2, bind_host = ?3, bind_port = ?4,
               upstream_host = ?5, upstream_port = ?6, auto_start = ?7,
               tls_mode = ?8, tls_ca_file = ?9, tls_client_cert = ?10, tls_client_key = ?11,
               capture = ?12, client_tls = ?13,
               client_tls_source = ?14, client_tls_cert = ?15, client_tls_key = ?16, engine = ?17
             returning id",
            params![
                def.id,
                def.name,
                def.bind_host,
                def.bind_port,
                def.upstream_host,
                def.upstream_port,
                def.auto_start,
                def.tls_mode,
                def.tls_ca_file,
                def.tls_client_cert,
                def.tls_client_key,
                def.capture.as_str(),
                def.client_tls,
                def.client_tls_source,
                def.client_tls_cert,
                def.client_tls_key,
                def.engine.as_str()
            ],
            |r| r.get(0),
        )?;
        self.load_dialects()?;
        Ok(ListenerDef { id, ..def.clone() })
    }

    /// Reads each listener's engine, so queries are parsed in its SQL syntax.
    pub(crate) fn load_dialects(&mut self) -> Result<()> {
        let mut stmt = self
            .conn
            .prepare_cached("select id, engine from listeners")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, u64>(0)?, r.get::<_, String>(1)?)))?;
        let mut dialects = std::collections::HashMap::new();
        for row in rows {
            let (id, engine) = row?;
            let dialect = match Engine::parse(&engine) {
                Some(Engine::MySql) => querytap_detect::Dialect::MySql,
                Some(Engine::SqlServer) => querytap_detect::Dialect::SqlServer,
                Some(Engine::Postgres) | None => querytap_detect::Dialect::Postgres,
            };
            dialects.insert(id, dialect);
        }
        drop(stmt);
        self.dialects = dialects;
        Ok(())
    }

    /// Deletes a listener. Its captured queries stay.
    pub fn delete_listener(&self, id: u64) -> Result<()> {
        self.conn
            .execute("delete from listeners where id = ?", [id])?;
        Ok(())
    }
}
