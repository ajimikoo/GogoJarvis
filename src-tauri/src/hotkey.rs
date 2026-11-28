//! Pintasan global untuk memanggil Jarvis tanpa suara.

use tauri::AppHandle;
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use crate::assistant;

pub fn plugin() -> tauri::plugin::TauriPlugin<tauri::Wry> {
    tauri_plugin_global_shortcut::Builder::new()
        .with_handler(|app, _shortcut, event| {
            if event.state() == ShortcutState::Pressed {
                assistant::talk_now(app);
            }
        })
        .build()
}

fn parse(text: &str) -> Result<Shortcut, String> {
    text.parse::<Shortcut>()
        .map_err(|e| format!("Pintasan \"{text}\" tidak valid: {e}"))
}

pub fn register(app: &AppHandle, text: &str) -> Result<(), String> {
    app.global_shortcut()
        .register(parse(text)?)
        .map_err(|e| format!("Pintasan \"{text}\" sudah dipakai aplikasi lain: {e}"))
}

pub fn replace(app: &AppHandle, old: &str, new: &str) -> Result<(), String> {
    register(app, new)?;
    if let Ok(old) = parse(old) {
        let _ = app.global_shortcut().unregister(old);
    }
    Ok(())
}
