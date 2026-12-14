//! Jarvis: asisten suara lokal untuk Windows.
//!
//! Tahap 1: tray, autostart, tutup ke tray, satu instance, overlay, pintasan global.
//! Tahap 2: mikrofon, deteksi suara, Whisper lokal, dan prefix suara satu kata.
//! Tahap 3: menjalankan perintah (aplikasi, situs, sistem) dan membalas dengan suara Piper.
//! Tahap 4: pertanyaan bebas dijawab AI (Gemini, Groq) dengan tool calling.
//! Tahap 5: riwayat, unduh model otomatis saat pertama jalan, installer dari CI.
//! Pembaruan otomatis dari GitHub Releases (installer ditandatangani CI).

mod alarm;
mod app_icon;
mod assistant;
mod audio_out;
mod brain;
mod briefing;
mod commands;
mod context;
mod crashlog;
mod dictate;
mod ear;
mod guesses;
mod hands;
mod history;
mod hotkey;
mod hud;
mod hw_monitor;
mod i18n;
mod island;
mod island_anim;
#[cfg(windows)]
mod island_cursor;
mod island_notify_icon;
#[cfg(windows)]
mod island_view;
mod lyrics;
mod mascot;
mod meeting;
mod memory;
mod mic_mute;
mod misses;
mod net;
mod notifications;
mod overlay;
mod privacy;
mod settings;
mod setup;
mod shelf;
mod tray;
mod updater;
mod voice;
mod wiki;
mod windows;
mod winvoice;

use tauri::Manager;
use tauri_plugin_autostart::MacosLauncher;

/// Argumen yang dipakai saat Jarvis dijalankan oleh Windows saat startup.
pub const TRAY_ARG: &str = "--tray";

/// Folder data, sama dengan `app_local_data_dir()` Tauri (`%LOCALAPPDATA%\id.gogojarvis.app`).
fn data_dir() -> std::path::PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("id.gogojarvis.app")
}

fn log_dir() -> std::path::PathBuf {
    data_dir().join("logs")
}

pub fn run() {
    crashlog::init(log_dir());
    memory::init(data_dir());
    alarm::init(data_dir());
    lyrics::init(data_dir());
    tauri::Builder::default()
        // Harus didaftarkan pertama: jika Jarvis sudah berjalan, biarkan tetap aktif di tray.
        .plugin(tauri_plugin_single_instance::init(|_app, _args, _cwd| {
            log::info!("instance GogoJarvis sudah berjalan di system tray");
        }))
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            Some(vec![TRAY_ARG]),
        ))
        .plugin(hotkey::plugin())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(assistant::Assistant::default())
        .manage(ear::Ear::default())
        .manage(voice::Voice::default())
        .manage(brain::Brain::default())
        .manage(history::History::default())
        .manage(setup::Setup::default())
        .manage(updater::Updater::default())
        .setup(|app| {
            let handle = app.handle().clone();
            let store = settings::SettingsStore::load(&handle);
            let current = store.get();
            app.manage(store);
            meeting::recover_mic();

            let muted = mic_mute::load(&data_dir().join(mic_mute::FILE_NAME)).unwrap_or_else(|e| {
                log::warn!("Status bisu mikrofon tidak bisa dibaca: {e}");
                true
            });
            handle.state::<assistant::Assistant>().set_muted(muted);
            tray::setup(&handle)?;
            overlay::setup(
                &handle,
                current.island_visibility,
                current.island_clock,
                current.island_battery,
                current.island_style,
            );
            overlay::apply_settings(&current, muted);
            if current.island_enabled && current.island_greeting {
                overlay::greet(&mascot::greeting(
                    chrono::Timelike::hour(&chrono::Local::now()),
                    &current.nickname,
                ));
            }
            commands::apply_autostart(&handle, current.launch_at_startup);
            if let Err(e) = hotkey::register(&handle, &current.hotkey) {
                log::warn!("{e}");
            }
            dictate::start(
                &handle,
                current.jarvis_enabled && current.dictation_enabled,
                &current.dictation_hotkey,
            );

            let tray_arg = std::env::args().any(|a| a == "--tray");
            if !current.onboarding_done && !tray_arg {
                windows::show_welcome(&handle);
            } else {
                setup::first_run(&handle);
            }
            ear::start(handle.clone());
            voice::warm_up(&handle);
            hands::system::warm_start_apps();
            brain::forget_spotify_credentials();
            {
                let (h1, h2) = (handle.clone(), handle.clone());
                hands::spotify_ui::on_failure(
                    move || h1.state::<assistant::Assistant>().generation(),
                    move |session, msg| {
                        // Sudah ada perintah baru: jangan potong dengan kabar lama.
                        if h2.state::<assistant::Assistant>().is_current(session) {
                            assistant::say(&h2, msg);
                        }
                    },
                );
            }
            updater::start(&handle);
            briefing::start(&handle);
            alarm::start(&handle);
            island::start(&handle);
            notifications::start(&handle);
            privacy::start(&handle);
            hud::start(
                current.island_enabled && current.island_volume_hud,
                current.island_enabled && current.island_hardware_hud,
            );

            // Selalu mulai diam di system tray; pengaturan dibuka manual lewat ikon tray.
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_settings,
            commands::save_settings,
            commands::talk_now,
            commands::get_mic_muted,
            commands::set_mic_muted,
            meeting::set_system_mic_muted,
            commands::changelog,
            commands::list_microphones,
            commands::model_status,
            commands::download_model,
            commands::delete_model,
            commands::download_state,
            commands::cancel_download,
            commands::retry_download,
            commands::ear_status,
            commands::build_info,
            commands::test_voice,
            commands::voice_status,
            commands::open_speech_settings,
            commands::open_mic_privacy,
            commands::check_mic_permission,
            commands::open_welcome,
            commands::finish_welcome,
            commands::play_voice_sample,
            commands::open_notifications_settings,
            commands::ai_providers,
            commands::set_api_key,
            commands::test_ai,
            commands::ai_models,
            commands::open_link,
            commands::open_logs,
            commands::take_pending_command,
            commands::display_count,
            commands::report_issue,
            commands::get_history,
            commands::clear_history,
            commands::setup_status,
            commands::setup_start,
            commands::check_update,
            commands::install_update,
            commands::memory_list,
            commands::memory_delete,
            commands::memory_clear,
            commands::top_misses,
            commands::clear_misses,
            commands::briefing_now,
            commands::pick_alarm_audio,
            commands::remove_alarm_audio,
            commands::preview_alarm_ringtone,
            commands::stop_alarm_preview,
            commands::alarms_list,
            commands::alarm_add,
            commands::alarm_cancel,
            island::media_control,
        ])
        .build(tauri::generate_context!())
        .expect("gagal menyiapkan GogoJarvis")
        .run(|_, event| match event {
            tauri::RunEvent::ExitRequested {
                code: None, api, ..
            } => {
                // Menutup jendela terakhir tidak mengakhiri proses tray.
                api.prevent_exit();
            }
            tauri::RunEvent::Exit => {
                notifications::shutdown();
                meeting::shutdown();
            }
            _ => {}
        });
}
