//! Jarvis: asisten suara lokal untuk Windows.
//!
//! Tahap 1 berisi kerangka aplikasi: tray, autostart, tutup ke tray,
//! satu instance, overlay pulau kaca, pintasan global, dan pengaturan dasar.

mod assistant;
mod commands;
mod hotkey;
mod overlay;
mod settings;
mod tray;
mod windows;

use tauri::Manager;
use tauri_plugin_autostart::MacosLauncher;

/// Argumen yang dipakai saat Jarvis dijalankan oleh Windows saat startup.
pub const TRAY_ARG: &str = "--tray";

pub fn run() {
    tauri::Builder::default()
        // Harus didaftarkan pertama: membuka Jarvis lagi hanya menampilkan jendela yang ada.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            windows::show_settings(app);
        }))
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec![TRAY_ARG]),
        ))
        .plugin(hotkey::plugin())
        .manage(assistant::Assistant::default())
        .setup(|app| {
            let handle = app.handle().clone();
            let store = settings::SettingsStore::load(&handle);
            let current = store.get();
            app.manage(store);

            tray::setup(&handle)?;
            overlay::setup(&handle);
            commands::apply_autostart(&handle, current.launch_at_startup);
            if let Err(e) = hotkey::register(&handle, &current.hotkey) {
                log::warn!("{e}");
            }

            // Dari autostart: diam di tray. Dibuka manual: tampilkan pengaturan.
            let from_autostart = std::env::args().any(|a| a == TRAY_ARG);
            if !from_autostart {
                windows::show_settings(&handle);
            }
            Ok(())
        })
        .on_window_event(windows::on_window_event)
        .invoke_handler(tauri::generate_handler![
            commands::get_settings,
            commands::save_settings,
            commands::talk_now,
            overlay::overlay_fit,
        ])
        .run(tauri::generate_context!())
        .expect("gagal menjalankan Jarvis");
}
