//! Opens the capture store when the app starts. A plain store from before encryption gets
//! encrypted first, which can take a while for a big store, so this runs off the main thread and
//! the window shows its progress. Commands that need the store wait until it is open.

use std::sync::{Arc, Mutex};

use querytap_core::{Core, Secrets, store_key, store_path};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};

use crate::keychain::Keychain;
use crate::state::{AppState, Window, listeners_changed, now_ms};

pub const STORE_STATUS_EVENT: &str = "store-status";

#[derive(Debug, Clone, Serialize)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum StoreStatus {
    Opening,
    /// Copying a plain store into an encrypted one.
    Encrypting {
        percent: u8,
    },
    Ready,
    Failed {
        message: String,
        /// The key is lost or wrong, so a new store is the way forward.
        can_start_fresh: bool,
    },
}

#[derive(Default)]
pub struct Startup(Mutex<Option<StoreStatus>>);

impl Startup {
    fn get(&self) -> StoreStatus {
        lock(&self.0).clone().unwrap_or(StoreStatus::Opening)
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn set(app: &AppHandle, status: StoreStatus) {
    *lock(&app.state::<Startup>().0) = Some(status.clone());
    let _ = app.emit(STORE_STATUS_EVENT, status);
}

/// Opens the store on its own thread, then starts listeners and the local MCP server.
pub fn begin(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        let status = match open(&app) {
            Ok(core) => {
                app.manage(core);
                crate::lock::started(&app);
                let handle = app.clone();
                tauri::async_runtime::spawn(async move {
                    handle.state::<AppState>().start_all(true).await;
                    listeners_changed(&handle);
                    crate::mcp::start(&handle).await;
                });
                StoreStatus::Ready
            }
            Err(failed) => failed,
        };
        set(&app, status);
    });
}

fn open(app: &AppHandle) -> Result<Core, StoreStatus> {
    let failed = |message: String, can_start_fresh| StoreStatus::Failed {
        message,
        can_start_fresh,
    };
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| failed(e.to_string(), false))?;
    std::fs::create_dir_all(&dir).map_err(|e| failed(e.to_string(), false))?;
    let path = store_path(&dir);
    let wiped = dir.join(WIPE_MARKER).exists();
    if wiped {
        wipe(&dir).map_err(|e| failed(format!("QueryTap could not wipe its data: {e}"), false))?;
    }
    let key = store_key::get(&Keychain, &path).map_err(|e| match e {
        store_key::Error::Lost(_) => failed(e.to_string(), true),
        e => failed(e.to_string(), false),
    })?;
    querytap_store::prepare(&path, &key, |percent| {
        set(app, StoreStatus::Encrypting { percent });
    })
    .map_err(|e| {
        failed(
            format!("QueryTap could not encrypt the capture store: {e}"),
            false,
        )
    })?;
    // Opening runs the retention prune, which takes a while after a long break.
    set(app, StoreStatus::Opening);
    let notify = Arc::new(Window(app.clone()));
    let rt = tauri::async_runtime::handle().inner().clone();
    let core = Core::new(&dir, &key, Arc::new(Keychain), notify, rt).map_err(|e| {
        match e.downcast_ref::<querytap_store::Error>() {
            Some(querytap_store::Error::WrongKey) => failed(
                "The key in the OS keychain does not open the capture store.".into(),
                true,
            ),
            _ => failed(
                format!("QueryTap could not open the capture store: {e}"),
                false,
            ),
        }
    })?;
    if wiped {
        // The old log went with the store, so the fresh one starts by saying why.
        let entry = core.store().audit(
            crate::state::now_ms(),
            crate::audit::ACTOR,
            "store.wipe",
            "Wiped all data and replaced the store key",
            None,
        );
        if let Err(e) = entry {
            tracing::warn!("Could not write the audit entry for store.wipe: {e}");
        }
    }
    Ok(core)
}

/// Left in the data folder by Wipe all data, so the next start wipes before it opens.
const WIPE_MARKER: &str = "wipe-pending";

/// Asks the next start to wipe the store and its key.
pub fn request_wipe(app: &AppHandle) -> Result<(), String> {
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    std::fs::write(dir.join(WIPE_MARKER), b"").map_err(|e| e.to_string())
}

/// Overwrites the store, its journals and stores set aside by Start fresh, then replaces the
/// key in the keychain. Settings and listeners go with the store.
fn wipe(dir: &std::path::Path) -> Result<(), String> {
    let path = store_path(dir);
    let mut files: Vec<std::path::PathBuf> = ["", "-wal", "-shm", ".plain", ".encrypting"]
        .iter()
        .map(|suffix| {
            let mut name = path.as_os_str().to_owned();
            name.push(suffix);
            name.into()
        })
        .collect();
    if let Ok(entries) = std::fs::read_dir(dir) {
        files.extend(entries.flatten().map(|e| e.path()).filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("captures-unreadable-"))
        }));
    }
    for file in files {
        querytap_store::wipe(&file).map_err(|e| format!("{}: {e}", file.display()))?;
    }
    store_key::replace(&Keychain).map_err(|e| e.to_string())?;
    std::fs::remove_file(dir.join(WIPE_MARKER)).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn store_status(startup: State<'_, Startup>) -> StoreStatus {
    startup.get()
}

/// Sets the store that can't be opened aside, makes a new key and opens a new, empty store.
/// Returns where the old store went.
#[tauri::command]
pub fn start_fresh(app: AppHandle, startup: State<'_, Startup>) -> Result<String, String> {
    if !matches!(
        startup.get(),
        StoreStatus::Failed {
            can_start_fresh: true,
            ..
        }
    ) {
        return Err("The capture store is not waiting to start fresh.".into());
    }
    let dir = app.path().app_data_dir().map_err(|e| e.to_string())?;
    let path = store_path(&dir);
    let aside = dir.join(format!("captures-unreadable-{}.db", now_ms()));
    for suffix in ["", "-wal", "-shm"] {
        let (mut from, mut to) = (path.as_os_str().to_owned(), aside.as_os_str().to_owned());
        from.push(suffix);
        to.push(suffix);
        match std::fs::rename(&from, &to) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.to_string()),
            _ => {}
        }
    }
    store_key::replace(&Keychain).map_err(|e| e.to_string())?;
    set(&app, StoreStatus::Opening);
    begin(&app);
    Ok(aside.display().to_string())
}

/// Re-encrypts the store with a new key and saves the key in the keychain. If the keychain
/// refuses the new key, the store goes back to the old one.
pub fn change_key(state: &AppState) -> Result<(), String> {
    let store = state.store();
    let old = Keychain
        .get(store_key::ACCOUNT)?
        .and_then(|hex| querytap_store::Key::from_hex(&hex))
        .ok_or("The current store key is not in the OS keychain.")?;
    let new = querytap_store::Key::random().map_err(|e| e.to_string())?;
    store.rekey(&new).map_err(|e| e.to_string())?;
    if let Err(e) = Keychain.set(store_key::ACCOUNT, &new.to_hex()) {
        store.rekey(&old).map_err(|e| e.to_string())?;
        return Err(e);
    }
    Ok(())
}
