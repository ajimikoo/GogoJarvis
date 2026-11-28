//! Jendela pengaturan. Dibuat saat dibuka dan dihancurkan saat ditutup (Jarvis tetap di
//! tray), supaya WebView-nya tidak memakan RAM selama Jarvis hanya siaga.

use tauri::{AppHandle, Manager, WebviewWindowBuilder, Window, WindowEvent};

use crate::settings::SettingsStore;

pub const SETTINGS: &str = "settings";

pub fn show_settings(app: &AppHandle) {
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

pub fn on_window_event(window: &Window, event: &WindowEvent) {
    if window.label() != SETTINGS {
        return;
    }
    if let WindowEvent::CloseRequested { api, .. } = event {
        let close_to_tray = window
            .app_handle()
            .state::<SettingsStore>()
            .get()
            .close_to_tray;
        // Ke tray: biarkan jendela tertutup (WebView-nya dibebaskan); overlay dan tray
        // tetap hidup, jadi Jarvis tidak ikut keluar.
        if !close_to_tray {
            api.prevent_close();
            window.app_handle().exit(0);
        }
    }
}
