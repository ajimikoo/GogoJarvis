//! Jendela pengaturan: tombol tutup menyembunyikan ke tray.

use tauri::{AppHandle, Manager, Window, WindowEvent};

use crate::settings::SettingsStore;

pub const SETTINGS: &str = "settings";

pub fn show_settings(app: &AppHandle) {
    if let Some(win) = app.get_webview_window(SETTINGS) {
        let _ = win.unminimize();
        let _ = win.show();
        let _ = win.set_focus();
    }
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
        if close_to_tray {
            api.prevent_close();
            let _ = window.hide();
        } else {
            window.app_handle().exit(0);
        }
    }
}
