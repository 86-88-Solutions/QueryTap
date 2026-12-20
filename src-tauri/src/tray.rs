use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, Wry};

use crate::state::{AppState, listeners_changed};
use querytap_core::listeners::{ListenerStatus, State};

pub const TRAY_ID: &str = "main";

const OPEN: &str = "open";
const START_ALL: &str = "start-all";
const STOP_ALL: &str = "stop-all";
const QUIT: &str = "quit";
const LOCK: &str = "lock";

pub fn create(app: &AppHandle) -> tauri::Result<()> {
    TrayIconBuilder::with_id(TRAY_ID)
        .icon_templated(icon()?)
        .tooltip("QueryTap")
        .menu(&menu(app, &[])?)
        .show_menu_on_left_click(cfg!(target_os = "macos"))
        .on_menu_event(|app, event| match event.id().as_ref() {
            OPEN => crate::show_main_window(app),
            LOCK => crate::lock::lock(app, "Locked from the tray"),
            id @ (START_ALL | STOP_ALL) if !shows_locked(app) => {
                let (app, start) = (app.clone(), id == START_ALL);
                tauri::async_runtime::spawn(async move {
                    let Some(state) = app.try_state::<AppState>() else {
                        return;
                    };
                    if start {
                        state.start_all(false).await;
                    } else {
                        state.stop_all().await;
                    }
                    listeners_changed(&app);
                });
            }
            QUIT => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if cfg!(target_os = "macos") {
                return;
            }
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                crate::show_main_window(tray.app_handle());
            }
        })
        .build(app)?;
    Ok(())
}

/// Rebuilds the tray menu and tooltip from the current listener status.
pub fn refresh(app: &AppHandle) {
    let Some(tray) = app.tray_by_id(TRAY_ID) else {
        return;
    };
    if shows_locked(app) {
        let _ = tray.set_tooltip(Some("QueryTap: locked"));
        if let Ok(menu) = locked_menu(app) {
            let _ = tray.set_menu(Some(menu));
        }
        return;
    }
    let Some(state) = app.try_state::<AppState>() else {
        return;
    };
    let statuses = state.statuses();
    let running = statuses
        .iter()
        .filter(|s| s.state == State::Running)
        .count();
    let _ = tray.set_tooltip(Some(format!(
        "QueryTap: {running} of {} listeners running",
        statuses.len()
    )));
    if let Ok(menu) = menu(app, &statuses) {
        let _ = tray.set_menu(Some(menu));
    }
}

fn shows_locked(app: &AppHandle) -> bool {
    app.try_state::<crate::lock::Lock>()
        .is_some_and(|lock| lock.shows_locked())
}

/// While locked the tray names no listeners and offers only the way back in.
fn locked_menu(app: &AppHandle) -> tauri::Result<Menu<Wry>> {
    let menu = Menu::new(app)?;
    menu.append(&MenuItem::new(
        app,
        "QueryTap is locked",
        false,
        None::<&str>,
    )?)?;
    menu.append(&MenuItem::with_id(
        app,
        OPEN,
        "Unlock…",
        true,
        None::<&str>,
    )?)?;
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&MenuItem::with_id(
        app,
        QUIT,
        "Quit QueryTap",
        true,
        None::<&str>,
    )?)?;
    Ok(menu)
}

fn menu(app: &AppHandle, statuses: &[ListenerStatus]) -> tauri::Result<Menu<Wry>> {
    let menu = Menu::new(app)?;
    menu.append(&MenuItem::with_id(
        app,
        OPEN,
        "Open QueryTap",
        true,
        None::<&str>,
    )?)?;
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    if statuses.is_empty() {
        menu.append(&MenuItem::new(app, "No listeners", false, None::<&str>)?)?;
    }
    for status in statuses {
        menu.append(&MenuItem::new(
            app,
            status_line(status),
            false,
            None::<&str>,
        )?)?;
    }
    let any_running = statuses.iter().any(|s| s.state == State::Running);
    let any_stopped = statuses.iter().any(|s| s.state != State::Running);
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    menu.append(&MenuItem::with_id(
        app,
        START_ALL,
        "Start all listeners",
        any_stopped,
        None::<&str>,
    )?)?;
    menu.append(&MenuItem::with_id(
        app,
        STOP_ALL,
        "Stop all listeners",
        any_running,
        None::<&str>,
    )?)?;
    menu.append(&PredefinedMenuItem::separator(app)?)?;
    if app
        .try_state::<crate::lock::Lock>()
        .is_some_and(|lock| lock.enabled())
    {
        menu.append(&MenuItem::with_id(
            app,
            LOCK,
            "Lock QueryTap",
            true,
            None::<&str>,
        )?)?;
    }
    menu.append(&MenuItem::with_id(
        app,
        QUIT,
        "Quit QueryTap",
        true,
        None::<&str>,
    )?)?;
    Ok(menu)
}

fn status_line(status: &ListenerStatus) -> String {
    let state = match status.state {
        State::Running => "running",
        State::Stopped => "stopped",
        State::Error => "error",
    };
    format!("{}  :{}  {state}", status.def.name, status.def.bind_port)
}

fn icon() -> tauri::Result<Image<'static>> {
    let bytes: &[u8] = if cfg!(target_os = "macos") {
        include_bytes!("../icons/tray/template.png")
    } else {
        include_bytes!("../icons/tray/light.png")
    };
    Image::from_bytes(bytes)
}
