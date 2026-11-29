//! Jendela pengaturan. Dibuat saat dibuka dan dihancurkan saat ditutup (Jarvis tetap di
//! tray), supaya WebView-nya tidak memakan RAM selama Jarvis hanya siaga.

use std::sync::Mutex;

use tauri::{AppHandle, Manager, WebviewWindowBuilder};

pub const SETTINGS: &str = "settings";

pub fn show_settings(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || open_settings(&app));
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
