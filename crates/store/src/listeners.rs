use rusqlite::params;
use serde::{Deserialize, Serialize};

use querytap_proxy::{CaptureLevel, MaskConfig};

use crate::{Result, Store};

/// A listener as the user configured it. `id` is 0 until it is first saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListenerDef {
    pub id: u64,
    pub name: String,
    pub bind_host: String,
    pub bind_port: u16,
    pub upstream_host: String,
    pub upstream_port: u16,
    pub auto_start: bool,
    #[serde(default)]
    pub capture: CaptureLevel,
}

impl Store {
    pub fn listeners(&self) -> Result<Vec<ListenerDef>> {
        let mut stmt = self.conn.prepare_cached(
            "select id, name, bind_host, bind_port, upstream_host, upstream_port, auto_start, capture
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
                capture: CaptureLevel::parse(&r.get::<_, String>(7)?).unwrap_or_default(),
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Inserts a new listener or updates an existing one, and returns it with its id.
    pub fn save_listener(&self, def: &ListenerDef) -> Result<ListenerDef> {
        let id = self.conn.query_row(
            "insert into listeners
             (id, name, bind_host, bind_port, upstream_host, upstream_port, auto_start, capture)
             values (nullif(?1, 0), ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             on conflict (id) do update set name = ?2, bind_host = ?3, bind_port = ?4,
               upstream_host = ?5, upstream_port = ?6, auto_start = ?7, capture = ?8
             returning id",
            params![
                def.id,
                def.name,
                def.bind_host,
                def.bind_port,
                def.upstream_host,
                def.upstream_port,
                def.auto_start,
                def.capture.as_str()
            ],
            |r| r.get(0),
        )?;
        Ok(ListenerDef { id, ..def.clone() })
    }

    /// Deletes a listener. Its captured queries stay.
    pub fn delete_listener(&self, id: u64) -> Result<()> {
        self.conn
            .execute("delete from listeners where id = ?", [id])?;
        Ok(())
    }
}

impl Store {
    pub fn masking(&self) -> Result<MaskConfig> {
        self.setting("masking")
    }

    pub fn set_masking(&self, masking: &MaskConfig) -> Result<()> {
        self.set_setting("masking", masking)
    }
}
