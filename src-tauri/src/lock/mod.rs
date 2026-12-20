//! App lock: hides the window behind a lock screen until a passphrase, Touch ID or Windows
//! Hello unlocks it. While locked, every command but the few the lock screen needs is refused
//! and no captures reach the window. Listeners and the local MCP server keep running.

use querytap_os_auth as os;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use argon2::{Argon2, PasswordHasher, PasswordVerifier};
use serde::{Deserialize, Serialize};
use tauri::ipc::Invoke;
use tauri::{AppHandle, Emitter, Manager, Runtime, State};

use crate::commands::{CmdResult, err};
use crate::state::{AppState, now_ms};

pub const LOCK_EVENT: &str = "lock-changed";
/// What a refused command answers while the app is locked.
pub const LOCKED: &str = "QueryTap is locked.";

const SETTINGS_KEY: &str = "app_lock";
const FAILURES_KEY: &str = "app_lock_failures";
const MIN_PASSPHRASE: usize = 8;
/// Wrong passphrases allowed before each try has to wait.
const FREE_TRIES: u32 = 5;
const FIRST_DELAY_MS: u64 = 30_000;
const MAX_DELAY_MS: u64 = 60 * 60_000;
const TICK: Duration = Duration::from_secs(5);
/// A gap this long between ticks means the computer slept.
const SLEEP_GAP_MS: u64 = 60_000;

/// The commands the store and lock screens use. Everything else waits for an unlock.
const ALLOWED_WHILE_LOCKED: &[&str] = &[
    "store_status",
    "start_fresh",
    "lock_status",
    "unlock",
    "unlock_with_os",
    "reset_lock_with_os",
    "wipe_locked_app",
];

/// Live lock state. Starts locked: nothing answers until the store is open and its settings
/// say whether the lock is on.
pub struct Lock {
    locked: AtomicBool,
    enabled: AtomicBool,
    idle_ms: AtomicU64,
    on_sleep: AtomicBool,
    activity: AtomicU64,
}

impl Default for Lock {
    fn default() -> Self {
        Self {
            locked: AtomicBool::new(true),
            enabled: AtomicBool::new(false),
            idle_ms: AtomicU64::new(0),
            on_sleep: AtomicBool::new(false),
            activity: AtomicU64::new(now_ms()),
        }
    }
}

impl Lock {
    pub fn enabled(&self) -> bool {
        self.enabled.load(Ordering::SeqCst)
    }

    pub fn locked(&self) -> bool {
        self.locked.load(Ordering::SeqCst)
    }

    /// Locked with the lock turned on, as the tray and lock screen show it. Before the store
    /// opens the app is locked without the lock being on.
    pub fn shows_locked(&self) -> bool {
        self.locked() && self.enabled.load(Ordering::SeqCst)
    }

    fn apply(&self, settings: &Settings) {
        self.enabled.store(settings.enabled, Ordering::SeqCst);
        self.idle_ms
            .store(u64::from(settings.idle_minutes) * 60_000, Ordering::SeqCst);
        self.on_sleep
            .store(settings.lock_on_sleep, Ordering::SeqCst);
    }
}

/// Whether the app is locked. Data events to the window check this.
pub fn is_locked<R: Runtime>(app: &AppHandle<R>) -> bool {
    app.try_state::<Lock>().is_none_or(|lock| lock.locked())
}

/// Wraps the app's command handler so that a locked app refuses all but the lock screen's
/// commands.
pub fn guard<R: Runtime>(
    handler: impl Fn(Invoke<R>) -> bool + Send + Sync + 'static,
) -> impl Fn(Invoke<R>) -> bool + Send + Sync + 'static {
    move |invoke| {
        if refuses(
            invoke.message.command(),
            is_locked(invoke.message.webview_ref().app_handle()),
        ) {
            invoke.resolver.reject(LOCKED);
            return true;
        }
        handler(invoke)
    }
}

fn refuses(command: &str, locked: bool) -> bool {
    locked && !ALLOWED_WHILE_LOCKED.contains(&command)
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
struct Settings {
    enabled: bool,
    /// Argon2id hash in PHC form.
    passphrase: Option<String>,
    os_auth: bool,
    /// 0 never locks for idleness.
    idle_minutes: u32,
    lock_on_sleep: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            passphrase: None,
            os_auth: false,
            idle_minutes: 15,
            lock_on_sleep: true,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
struct Failures {
    count: u32,
    last_ms: u64,
}

impl Failures {
    /// How long after the last wrong try the next one may run. Doubles from 30 seconds once
    /// the free tries are used, up to an hour.
    fn delay_ms(self) -> u64 {
        if self.count < FREE_TRIES {
            return 0;
        }
        let doublings = (self.count - FREE_TRIES).min(10);
        (FIRST_DELAY_MS << doublings).min(MAX_DELAY_MS)
    }

    fn wait_ms(self, now: u64) -> u64 {
        (self.last_ms + self.delay_ms()).saturating_sub(now)
    }
}

fn hash(passphrase: &str) -> CmdResult<String> {
    if passphrase.chars().count() < MIN_PASSPHRASE {
        return Err(format!(
            "Use a passphrase of at least {MIN_PASSPHRASE} characters."
        ));
    }
    Argon2::default()
        .hash_password(passphrase.as_bytes())
        .map(|h| h.to_string())
        .map_err(err)
}

fn matches(settings: &Settings, passphrase: &str) -> bool {
    settings.passphrase.as_deref().is_some_and(|hash| {
        Argon2::default()
            .verify_password(passphrase.as_bytes(), hash)
            .is_ok()
    })
}

fn settings(state: &AppState) -> CmdResult<Settings> {
    state.store().setting(SETTINGS_KEY).map_err(err)
}

fn save(app: &AppHandle, state: &AppState, settings: &Settings) -> CmdResult<()> {
    state
        .store()
        .set_setting(SETTINGS_KEY, settings)
        .map_err(err)?;
    app.state::<Lock>().apply(settings);
    Ok(())
}

/// Reads the lock settings once the store is open. A lock that is on keeps the app locked.
pub fn started(app: &AppHandle) {
    let (Some(lock), Some(state)) = (app.try_state::<Lock>(), app.try_state::<AppState>()) else {
        return;
    };
    let settings = settings(&state).unwrap_or_default();
    lock.apply(&settings);
    if !settings.enabled {
        lock.locked.store(false, Ordering::SeqCst);
    }
    changed(app);
}

/// Locks the app. Does nothing when the lock is off or the app is already locked.
pub fn lock(app: &AppHandle, reason: &str) {
    let Some(lock) = app.try_state::<Lock>() else {
        return;
    };
    if !lock.enabled.load(Ordering::SeqCst) || lock.locked.swap(true, Ordering::SeqCst) {
        return;
    }
    if let Some(state) = app.try_state::<AppState>() {
        crate::audit::record(&state, "lock.lock", reason);
    }
    changed(app);
    // A fresh page holds nothing that was on screen before the lock.
    if let Some(window) = app.get_webview_window(crate::MAIN_WINDOW) {
        let _ = window.reload();
    }
}

fn unlocked(app: &AppHandle) {
    let lock = app.state::<Lock>();
    lock.activity.store(now_ms(), Ordering::SeqCst);
    lock.locked.store(false, Ordering::SeqCst);
    changed(app);
}

fn changed(app: &AppHandle) {
    crate::tray::refresh(app);
    let _ = app.emit(LOCK_EVENT, ());
}

/// Locks the app after the idle time, when the computer wakes from sleep and when the OS
/// screen locks.
pub fn watch(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut last = now_ms();
        loop {
            tokio::time::sleep(TICK).await;
            let now = now_ms();
            let slept = now.saturating_sub(last) > SLEEP_GAP_MS;
            last = now;
            let state = app.state::<Lock>();
            if !state.enabled.load(Ordering::SeqCst) || state.locked() {
                continue;
            }
            let idle_ms = state.idle_ms.load(Ordering::SeqCst);
            let on_sleep = state.on_sleep.load(Ordering::SeqCst);
            let idle_since = state.activity.load(Ordering::SeqCst);
            if on_sleep && slept {
                lock(&app, "The computer woke from sleep");
            } else if idle_ms > 0 && now.saturating_sub(idle_since) > idle_ms {
                lock(&app, "Idle");
            } else if on_sleep && os::screen_locked().await {
                lock(&app, "The screen locked");
            }
        }
    });
}

fn native_window(app: &AppHandle) -> Option<isize> {
    #[cfg(windows)]
    {
        let window = app.get_webview_window(crate::MAIN_WINDOW)?;
        window.hwnd().ok().map(|hwnd| hwnd.0 as isize)
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        None
    }
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct LockStatus {
    locked: bool,
    enabled: bool,
    /// Set when the lock screen can offer Touch ID or Windows Hello.
    os_auth: Option<&'static str>,
    /// How long until the next passphrase try may run.
    retry_in_ms: u64,
    /// Set when a forgotten passphrase can be reset with the computer's own sign-in.
    reset_with: Option<&'static str>,
}

#[tauri::command]
pub async fn lock_status(app: AppHandle) -> CmdResult<LockStatus> {
    let lock = app.state::<Lock>();
    let Some(state) = app.try_state::<AppState>() else {
        return Err("The capture store is not open yet.".into());
    };
    let (settings, failures) = {
        let store = state.store();
        (
            store.setting::<Settings>(SETTINGS_KEY).map_err(err)?,
            store.setting::<Failures>(FAILURES_KEY).map_err(err)?,
        )
    };
    let locked = lock.shows_locked();
    let os_auth = if locked && settings.os_auth && os::available(os::Check::Unlock).await {
        os::auth_name()
    } else {
        None
    };
    let reset_with = if locked && os::available(os::Check::Reset).await {
        os::auth_name()
    } else {
        None
    };
    Ok(LockStatus {
        locked,
        enabled: settings.enabled,
        os_auth,
        retry_in_ms: failures.wait_ms(now_ms()),
        reset_with,
    })
}

#[tauri::command]
pub async fn unlock(
    app: AppHandle,
    state: State<'_, AppState>,
    passphrase: String,
) -> CmdResult<()> {
    let now = now_ms();
    let mut failures: Failures = state.store().setting(FAILURES_KEY).map_err(err)?;
    let wait = failures.wait_ms(now);
    if wait > 0 {
        let seconds = wait.div_ceil(1000);
        return Err(format!(
            "Too many wrong passphrases. Try again in {seconds} seconds."
        ));
    }
    let settings = settings(&state)?;
    if matches(&settings, &passphrase) {
        state
            .store()
            .set_setting(FAILURES_KEY, &Failures::default())
            .map_err(err)?;
        crate::audit::record(&state, "lock.unlock", "Passphrase");
        unlocked(&app);
        return Ok(());
    }
    failures = Failures {
        count: failures.count + 1,
        last_ms: now,
    };
    state
        .store()
        .set_setting(FAILURES_KEY, &failures)
        .map_err(err)?;
    crate::audit::record(
        &state,
        "lock.unlock_failed",
        format!("Wrong passphrase, {} in a row", failures.count),
    );
    Err(match failures.delay_ms() {
        0 => "That passphrase is wrong.".into(),
        delay => format!(
            "That passphrase is wrong. Try again in {} seconds.",
            delay / 1000
        ),
    })
}

#[tauri::command]
pub async fn unlock_with_os(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    let name = os::auth_name().unwrap_or("OS sign-in");
    let settings = settings(&state)?;
    if !settings.os_auth {
        return Err(format!("{name} is off for the app lock."));
    }
    let ok = os::verify(
        os::Check::Unlock,
        "unlock QueryTap".into(),
        native_window(&app),
    )
    .await?;
    if !ok {
        crate::audit::record(&state, "lock.unlock_failed", format!("{name} declined"));
        return Err(format!("{name} did not unlock QueryTap."));
    }
    crate::audit::record(&state, "lock.unlock", name);
    unlocked(&app);
    Ok(())
}

/// Forgotten passphrase: the computer's own sign-in turns the lock off.
#[tauri::command]
pub async fn reset_lock_with_os(app: AppHandle, state: State<'_, AppState>) -> CmdResult<()> {
    let name = os::auth_name().unwrap_or("OS sign-in");
    let ok = os::verify(
        os::Check::Reset,
        "turn off the QueryTap app lock".into(),
        native_window(&app),
    )
    .await?;
    if !ok {
        crate::audit::record(&state, "lock.reset_failed", format!("{name} declined"));
        return Err(format!("{name} did not confirm it's you."));
    }
    save(&app, &state, &Settings::default())?;
    state
        .store()
        .set_setting(FAILURES_KEY, &Failures::default())
        .map_err(err)?;
    crate::audit::record(
        &state,
        "lock.reset",
        format!("Forgotten passphrase, confirmed with {name}. The lock is off."),
    );
    unlocked(&app);
    Ok(())
}

/// Forgotten passphrase with no OS sign-in: wipes all data, then restarts unlocked.
#[tauri::command]
pub async fn wipe_locked_app(app: AppHandle) -> CmdResult<()> {
    crate::startup::request_wipe(&app)?;
    app.restart();
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct LockSettings {
    enabled: bool,
    os_auth: bool,
    idle_minutes: u32,
    lock_on_sleep: bool,
    /// Touch ID or Windows Hello when this computer has it set up.
    os_auth_name: Option<&'static str>,
}

#[tauri::command]
pub async fn lock_settings(state: State<'_, AppState>) -> CmdResult<LockSettings> {
    let settings = settings(&state)?;
    let os_auth_name = if os::available(os::Check::Unlock).await {
        os::auth_name()
    } else {
        None
    };
    Ok(LockSettings {
        enabled: settings.enabled,
        os_auth: settings.os_auth,
        idle_minutes: settings.idle_minutes,
        lock_on_sleep: settings.lock_on_sleep,
        os_auth_name,
    })
}

#[derive(Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct LockOptions {
    os_auth: bool,
    idle_minutes: u32,
    lock_on_sleep: bool,
}

fn options_detail(options: &LockOptions) -> String {
    let idle = match options.idle_minutes {
        0 => "never when idle".to_string(),
        n => format!("after {n} idle minutes"),
    };
    let sleep = if options.lock_on_sleep {
        ", on sleep and screen lock"
    } else {
        ""
    };
    let os = if options.os_auth {
        format!(", {}", os::auth_name().unwrap_or("OS sign-in"))
    } else {
        String::new()
    };
    format!("Locks {idle}{sleep}{os}")
}

/// Turns the lock on. The passphrase always works, so Touch ID or Windows Hello never
/// becomes the only way in.
#[tauri::command]
pub async fn enable_lock(
    app: AppHandle,
    state: State<'_, AppState>,
    passphrase: String,
    options: LockOptions,
) -> CmdResult<()> {
    let settings = Settings {
        enabled: true,
        passphrase: Some(hash(&passphrase)?),
        os_auth: options.os_auth,
        idle_minutes: options.idle_minutes,
        lock_on_sleep: options.lock_on_sleep,
    };
    save(&app, &state, &settings)?;
    crate::audit::record(&state, "lock.enable", options_detail(&options));
    app.state::<Lock>()
        .activity
        .store(now_ms(), Ordering::SeqCst);
    Ok(())
}

#[tauri::command]
pub async fn set_lock_options(
    app: AppHandle,
    state: State<'_, AppState>,
    options: LockOptions,
) -> CmdResult<()> {
    let mut settings = settings(&state)?;
    settings.os_auth = options.os_auth;
    settings.idle_minutes = options.idle_minutes;
    settings.lock_on_sleep = options.lock_on_sleep;
    save(&app, &state, &settings)?;
    crate::audit::record(&state, "lock.options", options_detail(&options));
    Ok(())
}

fn check_current(state: &AppState, settings: &Settings, current: &str) -> CmdResult<()> {
    if matches(settings, current) {
        return Ok(());
    }
    crate::audit::record(state, "lock.change_failed", "Wrong current passphrase");
    Err("The current passphrase is wrong.".into())
}

#[tauri::command]
pub async fn change_lock_passphrase(
    app: AppHandle,
    state: State<'_, AppState>,
    current: String,
    passphrase: String,
) -> CmdResult<()> {
    let mut settings = settings(&state)?;
    check_current(&state, &settings, &current)?;
    settings.passphrase = Some(hash(&passphrase)?);
    save(&app, &state, &settings)?;
    crate::audit::record(&state, "lock.change", "Changed the passphrase");
    Ok(())
}

#[tauri::command]
pub async fn disable_lock(
    app: AppHandle,
    state: State<'_, AppState>,
    current: String,
) -> CmdResult<()> {
    let settings = settings(&state)?;
    check_current(&state, &settings, &current)?;
    save(
        &app,
        &state,
        &Settings {
            idle_minutes: settings.idle_minutes,
            lock_on_sleep: settings.lock_on_sleep,
            ..Settings::default()
        },
    )?;
    crate::audit::record(&state, "lock.disable", "Turned the app lock off");
    changed(&app);
    Ok(())
}

#[tauri::command]
pub async fn lock_now(app: AppHandle) -> CmdResult<()> {
    lock(&app, "Locked by hand");
    Ok(())
}

/// The window calls this as you use it, so the idle timer starts over.
#[tauri::command]
pub async fn lock_activity(lock: State<'_, Lock>) -> CmdResult<()> {
    lock.activity.store(now_ms(), Ordering::SeqCst);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_locked_app_refuses_all_but_the_lock_screen() {
        assert!(refuses("queries", true));
        assert!(refuses("export_log", true));
        assert!(refuses("lock_settings", true));
        assert!(refuses("disable_lock", true));
        assert!(!refuses("unlock", true));
        assert!(!refuses("store_status", true));
        assert!(!refuses("queries", false));
    }

    #[test]
    fn every_command_the_lock_screen_needs_is_registered() {
        let lib = include_str!("../lib.rs");
        for command in ALLOWED_WHILE_LOCKED {
            assert!(
                lib.contains(&format!("::{command},")),
                "{command} is allowed while locked but not registered"
            );
        }
    }

    fn call(
        webview: &tauri::WebviewWindow<tauri::test::MockRuntime>,
        cmd: &str,
    ) -> Result<String, String> {
        tauri::test::get_ipc_response(
            webview,
            tauri::webview::InvokeRequest {
                cmd: cmd.into(),
                callback: tauri::ipc::CallbackFn(0),
                error: tauri::ipc::CallbackFn(1),
                // The app's own origin, which the capabilities allow. Windows serves the app
                // from http://tauri.localhost.
                url: if cfg!(windows) {
                    "http://tauri.localhost"
                } else {
                    "tauri://localhost"
                }
                .parse()
                .unwrap(),
                body: tauri::ipc::InvokeBody::default(),
                headers: Default::default(),
                invoke_key: tauri::test::INVOKE_KEY.to_string(),
            },
        )
        .map(|body| body.deserialize::<String>().unwrap())
        .map_err(|e| e.as_str().unwrap_or_default().to_string())
    }

    #[test]
    fn the_guard_refuses_commands_through_the_app_while_locked() {
        let app = tauri::test::mock_builder()
            .manage(Lock::default())
            // Stands in for the app's handler: any command it gets runs.
            .invoke_handler(guard(|invoke: Invoke<tauri::test::MockRuntime>| {
                invoke.resolver.resolve("ran");
                true
            }))
            // The app's own config and capabilities, so the main window may call app commands.
            // test = true leaves out the macOS Info.plist the app's own context already embeds.
            .build(tauri::generate_context!(test = true))
            .unwrap();
        let webview =
            tauri::WebviewWindowBuilder::new(&app, crate::MAIN_WINDOW, Default::default())
                .build()
                .unwrap();
        assert_eq!(call(&webview, "export_log"), Err(LOCKED.into()));
        assert_eq!(call(&webview, "unlock"), Ok("ran".into()));
        app.state::<Lock>().locked.store(false, Ordering::SeqCst);
        assert_eq!(call(&webview, "export_log"), Ok("ran".into()));
    }

    #[test]
    fn wrong_tries_wait_longer_each_time() {
        let at = |count| Failures { count, last_ms: 0 };
        assert_eq!(at(4).delay_ms(), 0);
        assert_eq!(at(5).delay_ms(), 30_000);
        assert_eq!(at(6).delay_ms(), 60_000);
        assert_eq!(at(7).delay_ms(), 120_000);
        assert_eq!(at(40).delay_ms(), MAX_DELAY_MS);
        assert_eq!(at(5).wait_ms(10_000), 20_000);
        assert_eq!(at(5).wait_ms(40_000), 0);
    }

    #[test]
    fn passphrases_are_hashed_with_argon2id() {
        assert!(hash("short").is_err());
        let hashed = hash("correct horse").unwrap();
        assert!(hashed.starts_with("$argon2id$"), "{hashed}");
        let settings = Settings {
            passphrase: Some(hashed),
            ..Settings::default()
        };
        assert!(matches(&settings, "correct horse"));
        assert!(!matches(&settings, "correct horsE"));
        assert!(!matches(&Settings::default(), "correct horse"));
    }
}
