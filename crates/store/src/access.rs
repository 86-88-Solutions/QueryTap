//! API tokens and the audit log of a server. Tokens are kept as hashes only.

use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use crate::{Result, Store};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Token {
    pub id: i64,
    pub name: String,
    pub role: String,
    pub created_at_ms: u64,
    pub last_used_at_ms: Option<u64>,
    /// The address of the last call.
    pub last_used_from: Option<String>,
    pub expires_at_ms: Option<u64>,
    /// Until when the secret from before the last rotation still works.
    pub old_secret_until_ms: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuditEntry {
    pub id: i64,
    pub at_ms: u64,
    /// The token name or the signed-in user.
    pub actor: String,
    pub action: String,
    pub detail: String,
    pub address: Option<String>,
}

const TOKEN_COLUMNS: &str =
    "id, name, role, created_at, last_used_at, last_used_from, expires_at, old_hash_until";

fn token(r: &rusqlite::Row<'_>) -> rusqlite::Result<Token> {
    Ok(Token {
        id: r.get(0)?,
        name: r.get(1)?,
        role: r.get(2)?,
        created_at_ms: r.get(3)?,
        last_used_at_ms: r.get(4)?,
        last_used_from: r.get(5)?,
        expires_at_ms: r.get(6)?,
        old_secret_until_ms: r.get(7)?,
    })
}

impl Store {
    pub fn add_token(
        &self,
        name: &str,
        role: &str,
        hash: &str,
        now_ms: u64,
        expires_at_ms: Option<u64>,
    ) -> Result<Token> {
        Ok(self.conn.query_row(
            &format!(
                "insert into tokens (name, role, hash, created_at, expires_at)
                 values (?, ?, ?, ?, ?) returning {TOKEN_COLUMNS}"
            ),
            params![name, role, hash, now_ms, expires_at_ms],
            token,
        )?)
    }

    pub fn tokens(&self) -> Result<Vec<Token>> {
        let mut stmt = self
            .conn
            .prepare(&format!("select {TOKEN_COLUMNS} from tokens order by id"))?;
        let rows = stmt.query_map([], token)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// The token with this hash, if it has not expired, or whose secret from before its last
    /// rotation this is, within the grace period. Marks it as used from `address`.
    pub fn use_token(
        &self,
        hash: &str,
        now_ms: u64,
        address: Option<&str>,
    ) -> Result<Option<Token>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "update tokens set last_used_at = ?2, last_used_from = coalesce(?3, last_used_from)
                     where (hash = ?1 or (old_hash = ?1 and old_hash_until > ?2))
                       and (expires_at is null or expires_at > ?2)
                     returning {TOKEN_COLUMNS}"
                ),
                params![hash, now_ms, address],
                token,
            )
            .optional()?)
    }

    /// Gives a token a new secret. The old one keeps working until `grace_until_ms`. Returns
    /// `None` if there is no such token.
    pub fn rotate_token(
        &self,
        id: i64,
        new_hash: &str,
        grace_until_ms: u64,
    ) -> Result<Option<Token>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "update tokens set old_hash = hash, old_hash_until = ?3, hash = ?2
                     where id = ?1 returning {TOKEN_COLUMNS}"
                ),
                params![id, new_hash, grace_until_ms],
                token,
            )
            .optional()?)
    }

    /// Removes a token. Returns whether there was one.
    pub fn revoke_token(&self, id: i64) -> Result<bool> {
        Ok(self.conn.execute("delete from tokens where id = ?", [id])? > 0)
    }

    pub fn audit(
        &self,
        at_ms: u64,
        actor: &str,
        action: &str,
        detail: &str,
        address: Option<&str>,
    ) -> Result<()> {
        self.conn.execute(
            "insert into audit_log (at, actor, action, detail, address) values (?, ?, ?, ?, ?)",
            params![at_ms, actor, action, detail, address],
        )?;
        Ok(())
    }

    /// Newest first, at most `limit` entries older than `before` when it is set.
    pub fn audit_log(&self, before: Option<i64>, limit: usize) -> Result<Vec<AuditEntry>> {
        let mut stmt = self.conn.prepare(
            "select id, at, actor, action, detail, address from audit_log
             where id < ? order by id desc limit ?",
        )?;
        let rows = stmt.query_map(params![before.unwrap_or(i64::MAX), limit as i64], |r| {
            Ok(AuditEntry {
                id: r.get(0)?,
                at_ms: r.get(1)?,
                actor: r.get(2)?,
                action: r.get(3)?,
                detail: r.get(4)?,
                address: r.get(5)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Removes audit entries older than `cutoff_ms`.
    pub fn prune_audit(&self, cutoff_ms: u64) -> Result<usize> {
        Ok(self
            .conn
            .execute("delete from audit_log where at < ?", [cutoff_ms])?)
    }
}

#[cfg(test)]
mod tests {
    use crate::Store;

    #[test]
    fn tokens_work_until_revoked_or_expired() {
        let store = Store::open_in_memory().unwrap();
        let ci = store.add_token("ci", "viewer", "h1", 10, None).unwrap();
        store.add_token("old", "admin", "h2", 10, Some(20)).unwrap();
        assert_eq!(
            store
                .use_token("h1", 15, None)
                .unwrap()
                .unwrap()
                .last_used_at_ms,
            Some(15)
        );
        assert!(store.use_token("h2", 15, None).unwrap().is_some());
        assert!(
            store.use_token("h2", 25, None).unwrap().is_none(),
            "expired"
        );
        assert!(store.use_token("nope", 15, None).unwrap().is_none());
        assert!(store.add_token("dup", "viewer", "h1", 10, None).is_err());
        assert!(store.revoke_token(ci.id).unwrap());
        assert!(store.use_token("h1", 30, None).unwrap().is_none());
        assert_eq!(store.tokens().unwrap().len(), 1);
    }

    #[test]
    fn rotated_tokens_keep_the_old_secret_for_the_grace_period() {
        let store = Store::open_in_memory().unwrap();
        let ci = store.add_token("ci", "viewer", "old", 10, None).unwrap();
        let rotated = store.rotate_token(ci.id, "new", 100).unwrap().unwrap();
        assert_eq!(rotated.old_secret_until_ms, Some(100));
        let used = store
            .use_token("old", 50, Some("10.0.0.5"))
            .unwrap()
            .unwrap();
        assert_eq!(used.last_used_from.as_deref(), Some("10.0.0.5"));
        assert!(store.use_token("new", 60, None).unwrap().is_some());
        // An address-less call keeps the last address.
        assert_eq!(
            store.tokens().unwrap()[0].last_used_from.as_deref(),
            Some("10.0.0.5")
        );
        assert!(
            store.use_token("old", 100, None).unwrap().is_none(),
            "grace over"
        );
        assert!(store.use_token("new", 100, None).unwrap().is_some());
        assert!(store.rotate_token(99, "x", 1).unwrap().is_none());
    }

    #[test]
    fn audit_log_pages_newest_first() {
        let store = Store::open_in_memory().unwrap();
        for i in 0..5 {
            store
                .audit(i, "admin", "save_listener", &format!("#{i}"), None)
                .unwrap();
        }
        let page = store.audit_log(None, 2).unwrap();
        assert_eq!(page.iter().map(|e| e.at_ms).collect::<Vec<_>>(), [4, 3]);
        let next = store.audit_log(Some(page[1].id), 10).unwrap();
        assert_eq!(next.len(), 3);
        assert_eq!(store.prune_audit(3).unwrap(), 3);
        assert_eq!(store.audit_log(None, 10).unwrap().len(), 2);
    }
}
