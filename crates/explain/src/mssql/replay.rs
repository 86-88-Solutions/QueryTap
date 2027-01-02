//! A replay session on SQL Server.

use std::time::Duration;

use querytap_proxy::mssql::Client;

use super::connect;
use crate::replay::STATEMENT_TIMEOUT_SECS;
use crate::{Error, Target};

/// Ends whatever the last statement left open and starts afresh.
const RESET: &str = "IF @@TRANCOUNT > 0 ROLLBACK TRANSACTION; BEGIN TRANSACTION";

pub struct Session {
    target: Target,
    disposable: bool,
    /// `None` after a timeout or a lost connection.
    client: Option<Client>,
}

impl Session {
    pub async fn open(target: &Target, disposable: bool) -> Result<Self, Error> {
        let mut session = Self {
            target: target.clone(),
            disposable,
            client: None,
        };
        session.login().await?;
        Ok(session)
    }

    async fn login(&mut self) -> Result<(), Error> {
        self.client = Some(connect(&self.target, "QueryTap replay").await?);
        self.reset().await;
        if self.client.is_none() {
            return Err(Error::new("The server did not start a transaction."));
        }
        Ok(())
    }

    /// Runs one statement and returns the rows it returned or changed.
    pub async fn run(&mut self, sql: &str) -> Result<u64, String> {
        if self.client.is_none() {
            self.login().await.map_err(|e| e.to_string())?;
        }
        let Some(client) = &mut self.client else {
            return Err("The server closed the connection.".into());
        };
        let limit = Duration::from_secs(STATEMENT_TIMEOUT_SECS);
        match tokio::time::timeout(limit, client.run(sql)).await {
            Ok(result) => result.map_err(|e| {
                // An error without a number is a lost connection.
                if e.code.is_empty() || e.severity == "FATAL" {
                    self.client = None;
                }
                e.message
            }),
            Err(_) => {
                if let Some(client) = self.client.take() {
                    client.cancel().await;
                }
                Err(format!(
                    "The statement took longer than {STATEMENT_TIMEOUT_SECS} seconds."
                ))
            }
        }
    }

    /// Undoes the last statement, unless the target is disposable, and replaces a lost
    /// connection, so the next statement is not timed with a login.
    pub async fn settle(&mut self) {
        if self.client.is_none() {
            let _ = self.login().await;
        } else {
            self.reset().await;
        }
    }

    /// Closes the connection when the rollback fails, which undoes the statement too.
    async fn reset(&mut self) {
        let Some(client) = self.client.as_mut().filter(|_| !self.disposable) else {
            return;
        };
        let limit = Duration::from_secs(STATEMENT_TIMEOUT_SECS);
        let reset = tokio::time::timeout(limit, client.run(RESET)).await;
        if !matches!(reset, Ok(Ok(_))) || !client.in_transaction() {
            self.client = None;
        }
    }
}
