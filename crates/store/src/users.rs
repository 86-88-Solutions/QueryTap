//! People who sign in to a server with single sign-on, and their sessions. Session secrets are
//! kept as hashes only.

use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use crate::{Result, Store};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct User {
    pub id: i64,
    /// The provider's issuer and subject, such as `https://idp.example.com|1234`.
    pub subject: String,
    pub email: String,
    pub name: String,
    pub role: String,
    pub created_at_ms: u64,
    pub last_sign_in_at_ms: u64,
}

/// The hashes and lifetimes of a new session.
#[derive(Debug, Clone)]
pub struct Session {
    pub hash: String,
    pub refresh_hash: String,
    pub expires_at_ms: u64,
    pub refresh_expires_at_ms: u64,
}

const USER_COLUMNS: &str =
    "u.id, u.subject, u.email, u.name, u.role, u.created_at, u.last_sign_in_at";

fn user(r: &rusqlite::Row<'_>) -> rusqlite::Result<User> {
    Ok(User {
        id: r.get(0)?,
        subject: r.get(1)?,
        email: r.get(2)?,
        name: r.get(3)?,
        role: r.get(4)?,
        created_at_ms: r.get(5)?,
        last_sign_in_at_ms: r.get(6)?,
    })
}

impl Store {
    /// Records a sign-in: adds the user or updates their email, name and role.
    pub fn sign_in(
        &self,
        subject: &str,
        email: &str,
        name: &str,
        role: &str,
        now_ms: u64,
    ) -> Result<User> {
        Ok(self.conn.query_row(
            "insert into users as u (subject, email, name, role, created_at, last_sign_in_at)
             values (?1, ?2, ?3, ?4, ?5, ?5)
             on conflict (subject) do update set
               email = excluded.email, name = excluded.name, role = excluded.role,
               last_sign_in_at = excluded.last_sign_in_at
             returning id, subject, email, name, role, created_at, last_sign_in_at",
            params![subject, email, name, role, now_ms],
            user,
        )?)
    }

    pub fn users(&self) -> Result<Vec<User>> {
        let mut stmt = self.conn.prepare(&format!(
            "select {USER_COLUMNS} from users u order by u.last_sign_in_at desc"
        ))?;
        let rows = stmt.query_map([], user)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Removes a user and ends their sessions. They can sign in again if the provider lets them.
    pub fn remove_user(&self, id: i64) -> Result<bool> {
        Ok(self.conn.execute("delete from users where id = ?", [id])? > 0)
    }

    pub fn add_session(&self, user: i64, session: &Session) -> Result<()> {
        self.conn.execute(
            "insert into sessions (user_id, hash, refresh_hash, expires_at, refresh_expires_at)
             values (?, ?, ?, ?, ?)",
            params![
                user,
                session.hash,
                session.refresh_hash,
                session.expires_at_ms,
                session.refresh_expires_at_ms
            ],
        )?;
        Ok(())
    }

    /// The user behind a current session.
    pub fn session_user(&self, hash: &str, now_ms: u64) -> Result<Option<User>> {
        Ok(self
            .conn
            .query_row(
                &format!(
                    "select {USER_COLUMNS} from sessions s join users u on u.id = s.user_id
                     where s.hash = ? and s.expires_at > ?"
                ),
                params![hash, now_ms],
                user,
            )
            .optional()?)
    }

    /// Swaps a session for a new one if its refresh secret is current. The refresh deadline
    /// carries over, so a chain of refreshes ends when the first sign-in's deadline passes.
    pub fn refresh_session(
        &self,
        refresh_hash: &str,
        hash: &str,
        new_refresh_hash: &str,
        expires_at_ms: u64,
        now_ms: u64,
    ) -> Result<Option<(User, u64)>> {
        let found: Option<(i64, u64)> = self
            .conn
            .query_row(
                "update sessions set hash = ?2, refresh_hash = ?3, expires_at = min(?4, refresh_expires_at)
                 where refresh_hash = ?1 and refresh_expires_at > ?5
                 returning user_id, refresh_expires_at",
                params![refresh_hash, hash, new_refresh_hash, expires_at_ms, now_ms],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((id, refresh_expires)) = found else {
            return Ok(None);
        };
        let user = self.conn.query_row(
            &format!("select {USER_COLUMNS} from users u where u.id = ?"),
            [id],
            user,
        )?;
        Ok(Some((user, refresh_expires)))
    }

    /// Ends the session with this hash. Returns whether there was one.
    pub fn end_session(&self, hash: &str) -> Result<bool> {
        Ok(self
            .conn
            .execute("delete from sessions where hash = ?", [hash])?
            > 0)
    }

    /// Removes sessions that can no longer be refreshed.
    pub fn prune_sessions(&self, now_ms: u64) -> Result<usize> {
        Ok(self.conn.execute(
            "delete from sessions where refresh_expires_at <= ?",
            [now_ms],
        )?)
    }
}

#[cfg(test)]
mod tests {
    use super::Session;
    use crate::Store;

    fn session(n: u8, expires: u64, refresh: u64) -> Session {
        Session {
            hash: format!("h{n}"),
            refresh_hash: format!("r{n}"),
            expires_at_ms: expires,
            refresh_expires_at_ms: refresh,
        }
    }

    #[test]
    fn sign_in_updates_the_same_subject() {
        let store = Store::open_in_memory().unwrap();
        let first = store.sign_in("iss|1", "a@x.io", "A", "viewer", 10).unwrap();
        let again = store
            .sign_in("iss|1", "a@x.io", "Ann", "admin", 20)
            .unwrap();
        assert_eq!(first.id, again.id);
        assert_eq!((again.name.as_str(), again.role.as_str()), ("Ann", "admin"));
        assert_eq!((again.created_at_ms, again.last_sign_in_at_ms), (10, 20));
        assert_eq!(store.users().unwrap().len(), 1);
    }

    #[test]
    fn sessions_expire_refresh_and_end() {
        let store = Store::open_in_memory().unwrap();
        let user = store.sign_in("iss|1", "a@x.io", "A", "viewer", 0).unwrap();
        store.add_session(user.id, &session(1, 100, 1000)).unwrap();
        assert_eq!(store.session_user("h1", 50).unwrap().unwrap().id, user.id);
        assert!(store.session_user("h1", 100).unwrap().is_none(), "expired");

        let (same, deadline) = store
            .refresh_session("r1", "h2", "r2", 5000, 500)
            .unwrap()
            .unwrap();
        assert_eq!((same.id, deadline), (user.id, 1000));
        assert!(
            store
                .refresh_session("r1", "h3", "r3", 600, 500)
                .unwrap()
                .is_none(),
            "used"
        );
        assert!(
            store.session_user("h2", 999).unwrap().is_some(),
            "capped at the deadline"
        );
        assert!(store.session_user("h2", 1000).unwrap().is_none());
        assert!(
            store
                .refresh_session("r2", "h4", "r4", 2000, 1000)
                .unwrap()
                .is_none()
        );

        store.add_session(user.id, &session(5, 100, 1000)).unwrap();
        assert!(store.end_session("h5").unwrap());
        assert!(store.session_user("h5", 1).unwrap().is_none());
        store.add_session(user.id, &session(6, 100, 1000)).unwrap();
        assert!(store.remove_user(user.id).unwrap());
        assert!(
            store.session_user("h6", 1).unwrap().is_none(),
            "removed with the user"
        );
        assert_eq!(store.prune_sessions(2000).unwrap(), 0);
    }
}
