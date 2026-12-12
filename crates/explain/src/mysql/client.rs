//! Connects to MySQL and MariaDB with the mysql_async library and runs text queries, with the
//! listener's TLS settings.

use mysql_async::prelude::*;
use mysql_async::{ClientIdentity, Conn, OptsBuilder, SslOpts, Value};
use querytap_proxy::{TlsConfig, TlsMode};
use rustls::RootCertStore;
use rustls::pki_types::CertificateDer;

use crate::{Error, Target};

fn fail(e: mysql_async::Error) -> Error {
    match e {
        mysql_async::Error::Server(e) => Error::new(e.message),
        mysql_async::Error::Io(e) => Error::new(format!("Could not reach the database: {e}")),
        other => Error::new(other.to_string()),
    }
}

/// The system's trusted roots that rustls accepts, each as DER.
fn native_roots() -> Vec<CertificateDer<'static>> {
    rustls_native_certs::load_native_certs()
        .certs
        .into_iter()
        .filter(|cert| RootCertStore::empty().add(cert.clone()).is_ok())
        .collect()
}

/// The listener's upstream TLS settings in mysql_async's terms: the same trust store (system
/// roots plus the custom CA), certificate checks and client certificate as the proxy uses.
fn ssl_opts(config: &TlsConfig) -> SslOpts {
    let mut ssl = SslOpts::default();
    match config.mode {
        TlsMode::Off => {}
        TlsMode::NoVerify => {
            ssl = ssl
                .with_danger_accept_invalid_certs(true)
                .with_danger_skip_domain_validation(true);
        }
        TlsMode::Verify => {
            let mut roots: Vec<_> = native_roots()
                .into_iter()
                .map(|der| der.to_vec().into())
                .collect();
            if let Some(path) = &config.ca_file {
                roots.push(path.clone().into());
            }
            // The proxy trusts the system roots, not a bundled list.
            ssl = ssl.with_disable_built_in_roots(true).with_root_certs(roots);
        }
    }
    if let (Some(cert), Some(key)) = (&config.client_cert, &config.client_key) {
        ssl = ssl.with_client_identity(Some(ClientIdentity::new(
            cert.clone().into(),
            key.clone().into(),
        )));
    }
    ssl
}

fn text(value: Value) -> Option<String> {
    match value {
        Value::NULL => None,
        Value::Bytes(b) => Some(String::from_utf8_lossy(&b).into_owned()),
        Value::Int(n) => Some(n.to_string()),
        Value::UInt(n) => Some(n.to_string()),
        Value::Float(n) => Some(n.to_string()),
        Value::Double(n) => Some(n.to_string()),
        other => Some(other.as_sql(true).trim_matches('\'').to_owned()),
    }
}

pub struct Client {
    conn: Conn,
    pub server_version: String,
}

impl Client {
    pub fn mariadb(&self) -> bool {
        self.server_version.contains("MariaDB")
    }

    pub async fn connect(target: &Target) -> Result<Self, Error> {
        // mysql_async's TLS uses the process-wide rustls provider. Builds that turn on more
        // than one provider have no default, so pick the one the proxy uses.
        #[allow(deprecated)] // only the post-quantum groups are missing, as in the proxy
        let _ = rustls::crypto::ring::default_provider().install_default();
        let mut opts = OptsBuilder::default()
            .ip_or_hostname(target.host.clone())
            .tcp_port(target.port)
            .user(Some(target.user.clone()))
            .pass(Some(target.password.clone()))
            .db_name((!target.database.is_empty()).then(|| target.database.clone()))
            .prefer_socket(false)
            .connect_attribute("program_name", "QueryTap EXPLAIN");
        if let Some(config) = target
            .tls_config
            .as_ref()
            .filter(|c| c.mode != TlsMode::Off)
        {
            opts = opts.ssl_opts(ssl_opts(config));
        }
        let mut conn = Conn::new(opts).await.map_err(|e| match e {
            mysql_async::Error::Server(e) => Error::new(format!("Could not log in: {}", e.message)),
            other => fail(other),
        })?;
        let server_version: String = conn
            .query_first("SELECT VERSION()")
            .await
            .map_err(fail)?
            .unwrap_or_default();
        Ok(Self {
            conn,
            server_version,
        })
    }

    /// Runs a statement with the text protocol. The rows of a result set, each value as text;
    /// no rows for a statement that only answers OK.
    pub async fn query(&mut self, sql: &str) -> Result<Vec<Vec<Option<String>>>, Error> {
        let rows: Vec<mysql_async::Row> = self.conn.query(sql).await.map_err(fail)?;
        Ok(rows
            .into_iter()
            .map(|row| row.unwrap().into_iter().map(text).collect())
            .collect())
    }
}
