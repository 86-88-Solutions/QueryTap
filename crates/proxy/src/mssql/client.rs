//! A small client for the lookups QueryTap makes itself, such as `EXPLAIN`.

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::conn::{connect, sign_in};
use super::login::{Credentials, login_message, prelogin};
use super::packet::{ATTENTION, SQL_BATCH, encode};
use super::tokens::{Token, Tokens};
use crate::event::DbError;
use crate::listener::Io;
use crate::tls::Upstream;

/// The changes of session state that start and end a transaction.
const TRANSACTION_CHANGES: [u8; 3] = [8, 9, 10];
/// The size of the header that names the transaction a request belongs to.
const TRANSACTION_HEADER: u32 = 18;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResultSet {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
}

/// A connection signed in with a SQL login.
pub struct Client {
    stream: Box<dyn Io>,
    tokens: Tokens,
    /// The id of the open transaction, 0 for none.
    transaction: u64,
}

impl Client {
    pub async fn connect(
        host: &str,
        port: u16,
        tls: Option<&Upstream>,
        credentials: Credentials<'_>,
    ) -> Result<Self, String> {
        let address = if host.contains(':') {
            format!("[{host}]:{port}")
        } else {
            format!("{host}:{port}")
        };
        let mut prelogin = prelogin();
        let (server, _) = connect(&address, host, tls, &mut prelogin).await?;
        let login = login_message(host, credentials);
        let (stream, reply) = sign_in(server, &login, tls, &mut prelogin)
            .await
            .map_err(|e| e.to_string())??;
        let mut client = Self {
            stream,
            tokens: Tokens::keep_all(),
            transaction: 0,
        };
        let mut answer = Vec::new();
        client
            .tokens
            .push(&reply, &mut answer)
            .map_err(|e| e.to_string())?;
        for token in answer {
            match token {
                Token::LoggedIn(_) => return Ok(client),
                Token::Error(e) => return Err(e.message),
                _ => {}
            }
        }
        Err("the server did not accept the login".into())
    }

    /// Runs one batch and returns the result sets `keep` picks by their column names. The rows
    /// of the others are dropped as they arrive.
    pub async fn query(
        &mut self,
        sql: &str,
        keep: impl Fn(&[String]) -> bool,
    ) -> Result<Vec<ResultSet>, DbError> {
        Ok(self.execute(sql, keep).await?.0)
    }

    /// Runs one batch and returns how many rows it returned, or else changed, as a captured
    /// statement counts them.
    pub async fn run(&mut self, sql: &str) -> Result<u64, DbError> {
        Ok(self.execute(sql, |_| false).await?.1)
    }

    pub fn in_transaction(&self) -> bool {
        self.transaction != 0
    }

    async fn execute(
        &mut self,
        sql: &str,
        keep: impl Fn(&[String]) -> bool,
    ) -> Result<(Vec<ResultSet>, u64), DbError> {
        let lost = |e: &dyn std::fmt::Display| DbError {
            severity: "ERROR".into(),
            code: String::new(),
            message: format!("lost the connection: {e}"),
        };
        let mut batch = Vec::with_capacity(sql.len() * 2 + 22);
        batch.extend_from_slice(&(TRANSACTION_HEADER + 4).to_le_bytes());
        batch.extend_from_slice(&TRANSACTION_HEADER.to_le_bytes());
        batch.extend_from_slice(&2u16.to_le_bytes());
        batch.extend_from_slice(&self.transaction.to_le_bytes());
        batch.extend_from_slice(&1u32.to_le_bytes());
        batch.extend(sql.encode_utf16().flat_map(u16::to_le_bytes));
        self.stream
            .write_all(&encode(SQL_BATCH, &batch))
            .await
            .map_err(|e| lost(&e))?;
        self.stream.flush().await.map_err(|e| lost(&e))?;

        let mut sets: Vec<ResultSet> = Vec::new();
        let mut keeping = false;
        // Set from a result set until its end, which repeats the number of rows.
        let mut returning = false;
        let (mut returned, mut changed) = (None, 0);
        let mut error = None;
        let mut buffer = vec![0; 32 << 10];
        let mut tokens = Vec::new();
        loop {
            let n = self.stream.read(&mut buffer).await.map_err(|e| lost(&e))?;
            if n == 0 {
                return Err(error.unwrap_or_else(|| lost(&"the server closed it")));
            }
            self.tokens
                .push(&buffer[..n], &mut tokens)
                .map_err(|e| lost(&e))?;
            for token in tokens.drain(..) {
                match token {
                    Token::Columns(columns) => {
                        returned.get_or_insert(0);
                        returning = true;
                        keeping = keep(&columns);
                        if keeping {
                            sets.push(ResultSet {
                                columns,
                                rows: Vec::new(),
                            });
                        }
                    }
                    Token::Row { cells, .. } => {
                        *returned.get_or_insert(0) += 1;
                        if let (true, Some(cells), Some(set)) = (keeping, cells, sets.last_mut()) {
                            set.rows.push(cells);
                        }
                    }
                    Token::Done(done) => {
                        if !std::mem::take(&mut returning) {
                            changed += done.rows.unwrap_or(0);
                        }
                    }
                    Token::Change(kind, id) if TRANSACTION_CHANGES.contains(&kind) => {
                        self.transaction = id;
                    }
                    Token::Error(e) => {
                        error.get_or_insert(e);
                    }
                    Token::End(_) => {
                        return error.map_or(Ok((sets, returned.unwrap_or(changed))), Err);
                    }
                    _ => {}
                }
            }
        }
    }

    /// Asks the server to stop what it runs, then closes the connection.
    pub async fn cancel(mut self) {
        let _ = self.stream.write_all(&encode(ATTENTION, &[])).await;
        let _ = self.stream.shutdown().await;
    }
}
