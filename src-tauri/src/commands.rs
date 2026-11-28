//! Perintah yang dipanggil UI lewat `invoke`.

use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_autostart::ManagerExt;

use crate::{
    assistant, hotkey,
    settings::{Settings, SettingsStore},
};

pub const SETTINGS_EVENT: &str = "settings://changed";

#[tauri::command]
pub fn get_settings(store: State<'_, SettingsStore>) -> Settings {
    store.get()
}

#[tauri::command]
pub fn save_settings(app: AppHandle, settings: Settings) -> Result<Settings, String> {
    let store = app.state::<SettingsStore>();
    let old = store.get();

    if settings.hotkey != old.hotkey {
        hotkey::replace(&app, &old.hotkey, &settings.hotkey)?;
    }
    let saved = store.set(settings)?;
    apply_autostart(&app, saved.launch_at_startup);
    let _ = app.emit(SETTINGS_EVENT, &saved);
    Ok(saved)
}

#[tauri::command]
pub fn talk_now(app: AppHandle) {
    assistant::talk_now(&app);
}

pub fn apply_autostart(app: &AppHandle, enabled: bool) {
    let launcher = app.autolaunch();
    let current = launcher.is_enabled().unwrap_or(false);
    let result = match (enabled, current) {
        (true, false) => launcher.enable(),
        (false, true) => launcher.disable(),
        _ => Ok(()),
    };
    if let Err(e) = result {
        log::warn!("autostart: {e}");
    }
}
