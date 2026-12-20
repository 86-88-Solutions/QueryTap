//! API tokens and roles. A token is `qtp_` plus 32 random bytes in base62, kept as a SHA-256
//! hash. Roles apply to the whole server.

use std::path::Path;

use querytap_store::{Store, Token};

use crate::config::TokenPolicy;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const PREFIX: &str = "qtp_";
const INITIAL_NAME: &str = "initial admin";
pub const INITIAL_FILE: &str = "initial-admin-token";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Viewer,
    Operator,
    Admin,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Viewer => "viewer",
            Self::Operator => "operator",
            Self::Admin => "admin",
        }
    }

    pub fn parse(name: &str) -> Result<Self, String> {
        [Self::Viewer, Self::Operator, Self::Admin]
            .into_iter()
            .find(|r| r.as_str() == name)
            .ok_or_else(|| format!("{name} is not a role. Use viewer, operator or admin."))
    }
}

/// Who is calling: a token's name and role.
#[derive(Debug, Clone)]
pub struct Caller {
    pub name: String,
    pub role: Role,
}

/// The least role that may run a command.
pub fn needed(command: &str) -> Role {
    if crate::write::ADMIN.contains(&command) {
        return Role::Admin;
    }
    if crate::write::OPERATOR.contains(&command) {
        return Role::Operator;
    }
    match command {
        // The test box hashes any value with the server's key.
        "tokens" | "create_token" | "rotate_token" | "revoke_token" | "audit_log"
        | "audit_actions" | "verify_audit" | "users" | "remove_user" | "count_deletable"
        | "test_masking" => Role::Admin,
        // Replays hold unmasked statements and errors.
        "replay_preview" | "replay_status" => Role::Operator,
        _ => Role::Viewer,
    }
}

pub fn hash(token: &str) -> String {
    Sha256::digest(token.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn generate() -> Result<String, String> {
    random(PREFIX)
}

/// `prefix` plus 32 random bytes in base62.
pub fn random(prefix: &str) -> Result<String, String> {
    const ALPHABET: &[u8] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    // Base62 of the 256-bit number, so every token has the same 43 characters.
    let mut digits = Vec::with_capacity(43);
    let mut n = bytes.to_vec();
    for _ in 0..43 {
        let mut rem = 0u32;
        for b in &mut n {
            let cur = (rem << 8) | u32::from(*b);
            *b = (cur / 62) as u8;
            rem = cur % 62;
        }
        digits.push(ALPHABET[rem as usize]);
    }
    digits.reverse();
    Ok(format!("{prefix}{}", String::from_utf8_lossy(&digits)))
}

const DAY_MS: u64 = 24 * 60 * 60 * 1000;
const HOUR_MS: u64 = 60 * 60 * 1000;
/// Tokens that expire within this many days get a warning.
pub const EXPIRING_DAYS: u64 = 7;

/// When a new token expires under the `[api.tokens]` policy. `days` of `None` takes the
/// default, capped at `max_days`. 0 means never, which only works when there is no `max_days`.
pub fn expiry(policy: &TokenPolicy, days: Option<u32>, now_ms: u64) -> Result<Option<u64>, String> {
    let days = days.unwrap_or(match policy.max_days {
        Some(max) if policy.default_days == 0 || policy.default_days > max => max,
        _ => policy.default_days,
    });
    match (days, policy.max_days) {
        (0, Some(max)) => Err(format!(
            "Tokens must expire within {max} days on this server."
        )),
        (0, None) => Ok(None),
        (d, Some(max)) if d > max => Err(format!(
            "Tokens must expire within {max} days on this server."
        )),
        (d, _) => Ok(Some(now_ms + u64::from(d) * DAY_MS)),
    }
}

/// Creates a token and returns it in plain text with its record. The plain text is not kept.
pub fn create(
    store: &Store,
    policy: &TokenPolicy,
    name: &str,
    role: Role,
    expires_days: Option<u32>,
    now_ms: u64,
) -> Result<(String, Token), String> {
    if name.trim().is_empty() {
        return Err("Give the token a name.".into());
    }
    let expires = expiry(policy, expires_days, now_ms)?;
    let token = generate()?;
    let record = store
        .add_token(name.trim(), role.as_str(), &hash(&token), now_ms, expires)
        .map_err(|e| e.to_string())?;
    Ok((token, record))
}

/// Gives a token a new secret and returns it in plain text. The old secret keeps working for
/// `rotate_grace_hours`.
pub fn rotate(
    store: &Store,
    policy: &TokenPolicy,
    id: i64,
    now_ms: u64,
) -> Result<(String, Token), String> {
    let token = generate()?;
    let grace = now_ms + u64::from(policy.rotate_grace_hours) * HOUR_MS;
    let record = store
        .rotate_token(id, &hash(&token), grace)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("No token has id {id}."))?;
    Ok((token, record))
}

/// Tokens that expire within [`EXPIRING_DAYS`] and have not expired yet.
pub fn expiring(store: &Store, now_ms: u64) -> Vec<Token> {
    let until = now_ms + EXPIRING_DAYS * DAY_MS;
    store
        .tokens()
        .unwrap_or_default()
        .into_iter()
        .filter(|t| t.expires_at_ms.is_some_and(|e| e > now_ms && e <= until))
        .collect()
}

/// The caller behind a token or a sign-in session, if it is known and current. `address` is
/// kept as where the token was last used from.
pub fn check(store: &Store, token: &str, now_ms: u64, address: Option<&str>) -> Option<Caller> {
    if token.starts_with(crate::sso::SESSION_PREFIX) {
        let user = store.session_user(&hash(token), now_ms).ok()??;
        return Some(Caller {
            role: Role::parse(&user.role).ok()?,
            name: user.email,
        });
    }
    if !token.starts_with(PREFIX) {
        return None;
    }
    let record = store.use_token(&hash(token), now_ms, address).ok()??;
    Some(Caller {
        role: Role::parse(&record.role).ok()?,
        name: record.name,
    })
}

/// On first start, with no tokens yet, writes one admin token to `<data dir>/initial-admin-token`.
pub fn bootstrap(
    store: &Store,
    policy: &TokenPolicy,
    data_dir: &Path,
    now_ms: u64,
) -> Result<Option<String>, String> {
    if !store.tokens().map_err(|e| e.to_string())?.is_empty() {
        return Ok(None);
    }
    // It follows the expiry policy too. `querytapd token create` makes a new one if it lapses.
    let (token, _) = create(store, policy, INITIAL_NAME, Role::Admin, None, now_ms)?;
    let path = data_dir.join(INITIAL_FILE);
    write_private(&path, &token).map_err(|e| format!("Could not write {}: {e}", path.display()))?;
    Ok(Some(path.display().to_string()))
}

#[cfg(unix)]
fn write_private(path: &Path, value: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let _ = std::fs::remove_file(path);
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)?
        .write_all(format!("{value}\n").as_bytes())
}

#[cfg(not(unix))]
fn write_private(path: &Path, value: &str) -> std::io::Result<()> {
    std::fs::write(path, format!("{value}\n"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy() -> TokenPolicy {
        TokenPolicy::default()
    }

    #[test]
    fn tokens_check_by_hash_and_role() {
        let store = Store::open_in_memory().unwrap();
        let (token, record) = create(&store, &policy(), " ci ", Role::Viewer, Some(1), 0).unwrap();
        assert!(token.starts_with(PREFIX) && token.len() == PREFIX.len() + 43);
        assert!(
            token[PREFIX.len()..]
                .chars()
                .all(|c| c.is_ascii_alphanumeric())
        );
        assert_eq!(record.name, "ci");
        let caller = check(&store, &token, 10, None).unwrap();
        assert_eq!((caller.name.as_str(), caller.role), ("ci", Role::Viewer));
        assert!(check(&store, &token, 2 * DAY_MS, None).is_none(), "expired");
        assert!(check(&store, "qtp_wrong", 10, None).is_none());
        assert!(create(&store, &policy(), " ", Role::Admin, None, 0).is_err());
        let (other, _) = create(&store, &policy(), "ci", Role::Viewer, None, 0).unwrap();
        assert_ne!(token, other);
    }

    #[test]
    fn roles_order_and_parse() {
        assert!(Role::Admin > Role::Operator && Role::Operator > Role::Viewer);
        assert_eq!(Role::parse("operator").unwrap(), Role::Operator);
        assert!(Role::parse("root").is_err());
        assert_eq!(needed("audit_log"), Role::Admin);
        assert_eq!(needed("verify_audit"), Role::Admin);
        assert_eq!(needed("queries"), Role::Viewer);
    }

    #[test]
    fn bootstrap_writes_one_admin_token() {
        let dir = std::env::temp_dir().join(format!("querytapd-boot-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let store = Store::open_in_memory().unwrap();
        let path = bootstrap(&store, &policy(), &dir, 0).unwrap().unwrap();
        let token = std::fs::read_to_string(&path).unwrap();
        assert_eq!(
            check(&store, token.trim(), 1, None).unwrap().role,
            Role::Admin
        );
        assert_eq!(bootstrap(&store, &policy(), &dir, 0).unwrap(), None);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn the_policy_sets_and_limits_expiry() {
        let mut policy = policy();
        assert_eq!(expiry(&policy, None, 0).unwrap(), Some(90 * DAY_MS));
        assert_eq!(expiry(&policy, Some(0), 0).unwrap(), None, "never");
        assert_eq!(expiry(&policy, Some(400), 0).unwrap(), Some(400 * DAY_MS));
        policy.max_days = Some(30);
        assert!(expiry(&policy, Some(0), 0).is_err());
        assert!(expiry(&policy, Some(31), 0).is_err());
        assert_eq!(expiry(&policy, Some(30), 0).unwrap(), Some(30 * DAY_MS));
        assert_eq!(
            expiry(&policy, None, 0).unwrap(),
            Some(30 * DAY_MS),
            "default capped"
        );
        policy.default_days = 0;
        assert_eq!(expiry(&policy, None, 0).unwrap(), Some(30 * DAY_MS));
        policy.default_days = 7;
        assert_eq!(expiry(&policy, None, 0).unwrap(), Some(7 * DAY_MS));
    }

    #[test]
    fn a_rotated_secret_works_until_the_grace_period_ends() {
        let store = Store::open_in_memory().unwrap();
        let (old, record) = create(&store, &policy(), "ci", Role::Operator, None, 0).unwrap();
        let (new, rotated) = rotate(&store, &policy(), record.id, 1000).unwrap();
        assert_ne!(old, new);
        assert_eq!(rotated.old_secret_until_ms, Some(1000 + 24 * HOUR_MS));
        assert!(check(&store, &old, 2000, Some("10.1.2.3")).is_some());
        assert!(check(&store, &new, 2000, None).is_some());
        assert!(
            check(&store, &old, 1000 + 24 * HOUR_MS, None).is_none(),
            "grace over"
        );
        assert!(check(&store, &new, 1000 + 24 * HOUR_MS, None).is_some());
        assert_eq!(
            store.tokens().unwrap()[0].last_used_from.as_deref(),
            Some("10.1.2.3")
        );
        assert!(rotate(&store, &policy(), 99, 0).is_err());
    }

    #[test]
    fn expiring_lists_tokens_due_within_a_week() {
        let store = Store::open_in_memory().unwrap();
        create(&store, &policy(), "soon", Role::Viewer, Some(3), 0).unwrap();
        create(&store, &policy(), "later", Role::Viewer, Some(30), 0).unwrap();
        create(&store, &policy(), "never", Role::Viewer, Some(0), 0).unwrap();
        let names: Vec<_> = expiring(&store, 0).into_iter().map(|t| t.name).collect();
        assert_eq!(names, ["soon"]);
        assert!(expiring(&store, 4 * DAY_MS).is_empty(), "already expired");
    }
}
