//! Client certificates a server issued or revoked, for mutual TLS.

use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use crate::{Result, Store};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientCertRecord {
    /// Upper-case hex.
    pub serial: String,
    /// Empty for a certificate this server did not issue.
    pub name: String,
    pub issued_at_ms: Option<u64>,
    pub expires_at_ms: Option<u64>,
    pub revoked_at_ms: Option<u64>,
}

impl Store {
    pub fn add_client_cert(
        &self,
        serial: &str,
        name: &str,
        issued_at_ms: u64,
        expires_at_ms: u64,
    ) -> Result<()> {
        self.conn.execute(
            "insert into client_certs (serial, name, issued_at, expires_at) values (?, ?, ?, ?)",
            params![serial.to_uppercase(), name, issued_at_ms, expires_at_ms],
        )?;
        Ok(())
    }

    /// Newest first.
    pub fn client_certs(&self) -> Result<Vec<ClientCertRecord>> {
        let mut stmt = self.conn.prepare(
            "select serial, name, issued_at, expires_at, revoked_at from client_certs
             order by coalesce(issued_at, revoked_at) desc",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(ClientCertRecord {
                serial: r.get(0)?,
                name: r.get(1)?,
                issued_at_ms: r.get(2)?,
                expires_at_ms: r.get(3)?,
                revoked_at_ms: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Blocks a certificate by serial, also one this server did not issue. Returns the name
    /// when it was not revoked before.
    pub fn revoke_client_cert(&self, serial: &str, now_ms: u64) -> Result<Option<String>> {
        let serial = serial.trim().replace(':', "").to_uppercase();
        Ok(self
            .conn
            .query_row(
                "insert into client_certs (serial, name, revoked_at) values (?1, '', ?2)
                 on conflict (serial) do update set revoked_at = ?2 where revoked_at is null
                 returning name",
                params![serial, now_ms],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub fn client_cert_revoked(&self, serial: &str) -> Result<bool> {
        Ok(self
            .conn
            .query_row(
                "select 1 from client_certs where serial = ? and revoked_at is not null",
                [serial.to_uppercase()],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn revokes_issued_and_unknown_serials_once() {
        let store = Store::open_in_memory().unwrap();
        store.add_client_cert("ab01", "laptop", 10, 100).unwrap();
        assert!(!store.client_cert_revoked("AB01").unwrap());
        assert_eq!(
            store.revoke_client_cert("ab:01", 20).unwrap().as_deref(),
            Some("laptop")
        );
        assert!(store.client_cert_revoked("ab01").unwrap());
        assert_eq!(
            store.revoke_client_cert("AB01", 30).unwrap(),
            None,
            "already"
        );
        assert_eq!(
            store.revoke_client_cert("ff", 40).unwrap().as_deref(),
            Some("")
        );
        assert!(store.client_cert_revoked("FF").unwrap());
        let certs = store.client_certs().unwrap();
        assert_eq!(certs.len(), 2);
        assert_eq!(certs[1].revoked_at_ms, Some(20));
    }
}
