use std::collections::HashMap;
use std::sync::Arc;

use querytap_proxy::{Capture, Engine, MaskConfig, Response};
use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use crate::{Result, Store, is_marker};

/// The settings key of the keyed-hash key, kept apart from the masking settings so that
/// readers of those never see it.
const HASH_KEY: &str = "masking_hash_key";

/// What [`Store::rewrite_masked`] changed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Rewritten {
    pub checked: u64,
    pub changed: u64,
    /// Removed because a Drop rule matches them now.
    pub dropped: u64,
}

impl Store {
    /// The masking rules, with lists from before rules turned into rules and the keyed-hash key
    /// filled in.
    pub fn masking(&self) -> Result<MaskConfig> {
        let mut masking: MaskConfig = self.setting("masking")?;
        masking = masking.normalized();
        masking.hash_key = Some(self.hash_key()?);
        Ok(masking)
    }

    pub fn set_masking(&self, masking: &MaskConfig) -> Result<()> {
        let mut masking = masking.clone().normalized();
        masking.hash_key = None;
        self.set_setting("masking", &masking)
    }

    /// The key for keyed hashes, made on first use.
    fn hash_key(&self) -> Result<[u8; 32]> {
        let saved: Option<String> = self
            .conn
            .query_row(
                "select value from settings where key = ?",
                [HASH_KEY],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(key) = saved.as_deref().and_then(from_hex) {
            return Ok(key);
        }
        let mut key = [0; 32];
        getrandom::fill(&mut key)
            .map_err(|e| std::io::Error::other(format!("no random source: {e}")))?;
        let hex: String = key.iter().map(|b| format!("{b:02x}")).collect();
        self.conn.execute(
            "insert into settings (key, value) values (?1, ?2)
             on conflict (key) do update set value = ?2",
            params![HASH_KEY, hex],
        )?;
        Ok(key)
    }

    /// Masks stored queries again with `capture`, the rules of each listener, as if they were
    /// captured now. Values masked before stay masked. A query a Drop rule matches is deleted.
    pub fn rewrite_masked(
        &self,
        capture: impl Fn(u64) -> Arc<Capture>,
        engines: &HashMap<u64, Engine>,
    ) -> Result<Rewritten> {
        const CHUNK: i64 = 2_000;
        let mut done = Rewritten::default();
        let mut after = 0i64;
        loop {
            let tx = self.conn.unchecked_transaction()?;
            let rows: Vec<(i64, u64, String, String, String, Option<String>)> = tx
                .prepare_cached(
                    "select id, listener, sql, params, param_names, response from queries
                     where id > ? order by id limit ?",
                )?
                .query_map(params![after, CHUNK], |r| {
                    Ok((
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                    ))
                })?
                .collect::<rusqlite::Result<_>>()?;
            let Some(last) = rows.last() else { break };
            after = last.0;
            for (id, listener, sql, params_text, names, response_text) in rows {
                done.checked += 1;
                if is_marker(&sql) {
                    continue;
                }
                let params: Vec<Option<String>> = serde_json::from_str(&params_text)?;
                let names: Vec<String> = serde_json::from_str(&names)?;
                let response: Option<Response> = response_text
                    .as_deref()
                    .map(serde_json::from_str)
                    .transpose()?;
                let engine = engines.get(&listener).copied().unwrap_or_default();
                match capture(listener).rewrite(engine, &sql, params, &names, response) {
                    None => {
                        tx.execute("delete from queries where id = ?", [id])?;
                        done.dropped += 1;
                    }
                    Some((new_sql, new_params, new_response)) => {
                        let new_params = serde_json::to_string(&new_params)?;
                        let new_response = new_response
                            .as_ref()
                            .map(serde_json::to_string)
                            .transpose()?;
                        if new_sql != sql
                            || new_params != params_text
                            || new_response != response_text
                        {
                            let tags =
                                serde_json::to_string(&querytap_proxy::parse_tags(&new_sql))?;
                            tx.execute(
                                "update queries set sql = ?, params = ?, response = ?, tags = ?
                                 where id = ?",
                                params![new_sql, new_params, new_response, tags, id],
                            )?;
                            done.changed += 1;
                        }
                    }
                }
            }
            tx.commit()?;
        }
        Ok(done)
    }
}

fn from_hex(text: &str) -> Option<[u8; 32]> {
    let text = text.trim().as_bytes();
    if text.len() != 64 {
        return None;
    }
    let mut key = [0; 32];
    for (byte, pair) in key.iter_mut().zip(text.chunks(2)) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(key)
}
