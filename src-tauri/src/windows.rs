//! Jendela pengaturan. Dibuat saat dibuka dan dihancurkan saat ditutup (Jarvis tetap di
//! tray), supaya WebView-nya tidak memakan RAM selama Jarvis hanya siaga.

use std::sync::Mutex;

use tauri::{AppHandle, Emitter, Manager, WebviewWindowBuilder};

pub const SETTINGS: &str = "settings";
pub const WELCOME: &str = "welcome";

static PENDING_MAKE_COMMAND: Mutex<Option<String>> = Mutex::new(None);

pub fn show_settings(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || open_settings(&app));
}

pub fn show_settings_make_command(app: &AppHandle, phrase: String) {
    let phrase = phrase.trim().to_string();
    if phrase.is_empty() {
        show_settings(app);
        return;
    }
    if let Some(win) = app.get_webview_window(SETTINGS) {
        *PENDING_MAKE_COMMAND.lock().unwrap() = None;
        let _ = win.emit("settings://make-command", phrase);
    } else {
        *PENDING_MAKE_COMMAND.lock().unwrap() = Some(phrase);
    }
    show_settings(app);
}

pub fn take_pending_make_command() -> Option<String> {
    PENDING_MAKE_COMMAND.lock().unwrap().take()
}

pub fn show_welcome(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || open_welcome(&app));
}

pub fn finish_welcome(app: &AppHandle, open_settings_after: bool) {
    let store = app.state::<crate::settings::SettingsStore>();
    let mut s = store.get();
    if !s.onboarding_done {
        s.onboarding_done = true;
        if let Err(e) = store.set(s.clone()) {
            log::warn!("onboarding_done: {e}");
        }
    }
    if let Some(w) = app.get_webview_window(WELCOME) {
        let _ = w.destroy();
    }
    if s.jarvis_enabled {
        crate::setup::first_run(app);
    }
    if open_settings_after {
        show_settings(app);
    }
}

fn open_welcome(app: &AppHandle) {
    static OPENING: Mutex<()> = Mutex::new(());
    let Ok(_guard) = OPENING.try_lock() else {
        return;
    };
    let win = match app.get_webview_window(WELCOME) {
        Some(w) => w,
        None => {
            let Some(cfg) = app.config().app.windows.iter().find(|w| w.label == WELCOME) else {
                return;
            };
            match WebviewWindowBuilder::from_config(app, cfg).and_then(|b| b.build()) {
                Ok(w) => {
                    let app_close = app.clone();
                    w.on_window_event(move |event| {
                        if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                            api.prevent_close();
                            finish_welcome(&app_close, false);
                        }
                    });
                    w
                }
                Err(e) => {
                    log::warn!("jendela sambutan: {e}");
                    return;
                }
            }
        }
    };
    let _ = win.unminimize();
    let _ = win.show();
    let _ = win.set_focus();
}

fn open_settings(app: &AppHandle) {
    static OPENING: Mutex<()> = Mutex::new(());
    let Ok(_guard) = OPENING.try_lock() else {
        return;
    };
    let win = match app.get_webview_window(SETTINGS) {
        Some(w) => w,
        None => {
            let Some(cfg) = app
                .config()
                .app
                .windows
                .iter()
                .find(|w| w.label == SETTINGS)
            else {
                return;
            };
            match WebviewWindowBuilder::from_config(app, cfg).and_then(|b| b.build()) {
                Ok(w) => w,
                Err(e) => {
                    log::warn!("jendela pengaturan: {e}");
                    return;
                }
            }
        }
    };
    let _ = win.unminimize();
    let _ = win.show();
    let _ = win.set_focus();
}
