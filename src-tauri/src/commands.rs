//! Perintah yang dipanggil UI lewat `invoke`.

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_autostart::ManagerExt;

use crate::ear::{capture, models, voicematch, Ear, EarStatus};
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
pub fn save_settings(
    app: AppHandle,
    patch: serde_json::Map<String, serde_json::Value>,
) -> Result<Settings, String> {
    let store = app.state::<SettingsStore>();
    let old = store.get();
    let settings = old.with_patch(patch)?;

    if settings.hotkey != old.hotkey {
        hotkey::replace(&app, &old.hotkey, &settings.hotkey)?;
    }
    let saved = store.set(settings)?;
    if saved.island_fullscreen_line != old.island_fullscreen_line {
        crate::overlay::set_fullscreen_line(saved.island_fullscreen_line);
    }
    crate::island::wake(crate::island::Wake::Settings);
    apply_autostart(&app, saved.launch_at_startup);

    // Mikrofon, model, akselerasi, dan sensitivitas butuh telinga dibangun ulang.
    if saved.mic_device != old.mic_device
        || saved.whisper_model != old.whisper_model
        || saved.stt != old.stt
        || saved.acceleration != old.acceleration
        || saved.sensitivity != old.sensitivity
        || saved.prefix != old.prefix
    {
        app.state::<Ear>().restart();
    }
    let _ = app.emit(SETTINGS_EVENT, &saved);
    Ok(saved)
}

#[tauri::command]
pub fn talk_now(app: AppHandle) {
    assistant::talk_now(&app);
}

#[tauri::command]
pub fn list_microphones() -> Vec<capture::MicInfo> {
    capture::list()
}

#[tauri::command]
pub fn model_status(app: AppHandle) -> Vec<models::ModelStatus> {
    models::status(&app)
}

#[tauri::command]
pub async fn download_model(app: AppHandle, key: String) -> Result<(), String> {
    models::download(app.clone(), key).await?;
    app.state::<Ear>().restart();
    Ok(())
}

#[tauri::command]
pub fn ear_status(ear: State<'_, Ear>) -> EarStatus {
    ear.status()
}

#[derive(Serialize)]
pub struct BuildInfo {
    version: &'static str,
    gpu_build: bool,
}

#[tauri::command]
pub fn build_info() -> BuildInfo {
    BuildInfo {
        version: env!("CARGO_PKG_VERSION"),
        gpu_build: cfg!(feature = "gpu-vulkan"),
    }
}

/// Tombol "Tes suara" di Pengaturan.
#[tauri::command]
pub async fn test_voice(app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let s = crate::voice::effective(&app, app.state::<SettingsStore>().get());
        let text = if s.language == "en" {
            "Good day. I am ready to help."
        } else {
            "Halo, saya siap membantu."
        };
        let mut s2 = s;
        s2.voice_enabled = true;
        if !crate::voice::ready(&app, &s2) {
            return Err("Unduh suara Piper atau pasang suara Windows dulu.".to_string());
        }
        crate::voice::speak_with(&app, &s2, text, || true)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Serialize)]
pub struct VoiceStatus {
    /// Nama suara Windows untuk bahasa yang dipilih, mis. "Microsoft Andika".
    windows_voice: Option<String>,
    /// Mesin yang dipakai sekarang: "windows", "piper", atau null (belum ada suara).
    engine: Option<&'static str>,
}

/// Status suara untuk tab Suara di Pengaturan.
#[tauri::command]
pub fn voice_status(app: AppHandle) -> VoiceStatus {
    let s = app.state::<SettingsStore>().get();
    VoiceStatus {
        windows_voice: crate::winvoice::voice_name(crate::voice::locale(&s.voice)),
        engine: crate::voice::engine(&app, &s).map(|e| match e {
            crate::voice::Engine::Windows => "windows",
            crate::voice::Engine::Piper => "piper",
        }),
    }
}

/// Buka Settings Windows > Ucapan untuk memasang suara Bahasa Indonesia.
#[tauri::command]
pub fn open_speech_settings() -> Result<(), String> {
    crate::hands::system::shell_open("ms-settings:speech")
}

/// Buka halaman API key penyedia AI di browser (hanya alamat yang dikenal).
#[tauri::command]
pub fn open_link(url: String) -> Result<(), String> {
    if !crate::brain::PROVIDERS.iter().any(|p| p.key_url == url) {
        return Err("Tautan tidak dikenal".into());
    }
    crate::hands::system::shell_open(&url)
}

/// Tombol "Buka folder log" di tab Umum.
#[tauri::command]
pub fn open_logs() -> Result<(), String> {
    let dir = crate::crashlog::dir().ok_or("Folder log belum siap")?;
    crate::hands::system::shell_open(&dir.to_string_lossy())
}

/// Tombol "Cek pembaruan" di tab Umum.
#[tauri::command]
pub async fn check_update(app: AppHandle) -> crate::updater::Status {
    crate::updater::check(&app).await
}

/// Tombol "Pasang versi X": Jarvis ditutup, diperbarui, lalu dibuka lagi.
#[tauri::command]
pub async fn install_update(app: AppHandle) -> Result<(), String> {
    crate::updater::install(&app).await
}

#[tauri::command]
pub fn ai_providers() -> Vec<crate::brain::ProviderInfo> {
    crate::brain::providers_info()
}

#[tauri::command]
pub fn set_api_key(
    app: AppHandle,
    provider: String,
    key: String,
) -> Result<Vec<crate::brain::ProviderInfo>, String> {
    if crate::brain::provider(&provider).is_none() {
        return Err("Penyedia tidak dikenal".into());
    }
    crate::brain::set_api_key(&provider, &key)?;
    // Pengenalan suara "Otomatis" bergantung pada key mana yang ada.
    if app.state::<SettingsStore>().get().stt == "auto" {
        app.state::<Ear>().restart();
    }
    Ok(crate::brain::providers_info())
}

/// Tombol "Tes koneksi" di tab Model AI.
/// Daftar model untuk kolom "Model" di tab Model AI.
#[tauri::command]
pub async fn ai_models(provider: String) -> Result<Vec<String>, String> {
    crate::brain::list_models(&provider).await
}

#[tauri::command]
pub async fn test_ai(store: State<'_, SettingsStore>) -> Result<String, String> {
    let s = store.get();
    crate::brain::test(&s).await
}

#[tauri::command]
pub fn get_history(app: AppHandle) -> Vec<crate::history::Entry> {
    crate::history::list(&app)
}

#[tauri::command]
pub fn clear_history(app: AppHandle) -> Result<(), String> {
    crate::history::clear(&app)
}

#[derive(Serialize)]
pub struct SetupStatus {
    items: Vec<crate::setup::Item>,
    running: bool,
}

#[tauri::command]
pub fn setup_status(app: AppHandle) -> SetupStatus {
    let s = app.state::<SettingsStore>().get();
    SetupStatus {
        items: crate::setup::missing(&app, &s),
        running: crate::setup::is_running(&app),
    }
}

#[tauri::command]
pub fn setup_start(app: AppHandle) {
    crate::setup::start(&app);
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

/// Catatan perubahan (CHANGELOG.md di root repo, disisipkan saat build).
#[tauri::command]
pub fn changelog() -> &'static str {
    include_str!("../../CHANGELOG.md")
}

// ---------- Memori, perintah gagal, briefing ----------

#[tauri::command]
pub fn memory_list() -> Vec<crate::memory::Fact> {
    crate::memory::list()
}

#[tauri::command]
pub fn memory_delete(index: usize) -> Vec<crate::memory::Fact> {
    crate::memory::delete(index);
    crate::memory::list()
}

#[tauri::command]
pub fn memory_clear() {
    crate::memory::clear();
}

/// Ucapan yang paling sering tidak dikenali aturan lokal (untuk dijadikan perintah).
#[tauri::command]
pub fn top_misses() -> Vec<crate::misses::TopMiss> {
    crate::misses::top(10)
}

#[tauri::command]
pub fn clear_misses() {
    crate::misses::clear();
}

/// Tombol "Coba briefing": susun lalu bacakan lewat overlay.
#[tauri::command]
pub async fn briefing_now(app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let s = app.state::<SettingsStore>().get();
        let text = crate::briefing::build(&s);
        assistant::say(&app, &text);
    })
    .await
    .map_err(|e| e.to_string())
}

#[derive(Serialize)]
pub struct VoiceMatchStatus {
    /// Model Voice Match sudah diunduh.
    model: bool,
    /// Suara sudah didaftarkan.
    enrolled: bool,
    enrolling: bool,
    phrases: usize,
}

#[tauri::command]
pub fn voice_match_status(app: AppHandle) -> VoiceMatchStatus {
    VoiceMatchStatus {
        model: models::is_installed(&app, models::SPEAKER.key),
        enrolled: voicematch::load_print(&app).is_some(),
        enrolling: app.state::<Ear>().is_enrolling(),
        phrases: voicematch::ENROLL_PHRASES,
    }
}

/// Mulai merekam kalimat pendaftaran (model harus sudah diunduh).
#[tauri::command]
pub fn voice_enroll_start(app: AppHandle) -> Result<(), String> {
    if !models::is_installed(&app, models::SPEAKER.key) {
        return Err("Model Voice Match belum diunduh".into());
    }
    if app.state::<crate::assistant::Assistant>().is_muted() {
        return Err("Mikrofon sedang dibisukan".into());
    }
    let ear = app.state::<Ear>();
    ear.is_ready()?;
    ear.start_enroll();
    Ok(())
}

#[tauri::command]
pub fn voice_enroll_cancel(app: AppHandle) {
    app.state::<Ear>().cancel_enroll();
}

/// Hapus sidik suara yang tersimpan.
#[tauri::command]
pub fn voice_match_reset(app: AppHandle) -> Result<(), String> {
    // Pendaftaran yang belum selesai disimpan ikut dibatalkan.
    app.state::<Ear>().cancel_enroll();
    voicematch::delete_print(&app)
}

/// Batas lama timer dari Pengaturan (sama dengan batas kolom isian).
const MAX_TIMER_MINUTES: u64 = 1440;

#[derive(Serialize)]
pub struct AlarmItem {
    id: u64,
    label: String,
    /// Jam bunyi, mis. "06.00".
    clock: String,
    /// Waktu bunyi (milidetik Unix) untuk hitung mundur di UI.
    fire_ms: i64,
}

#[tauri::command]
pub fn alarms_list() -> Vec<AlarmItem> {
    crate::alarm::list()
        .into_iter()
        .map(|a| AlarmItem {
            id: a.id,
            clock: crate::alarm::format_clock(a.fire_at, false),
            label: a.label,
            fire_ms: a.fire_at * 1000,
        })
        .collect()
}

/// Pasang dari Pengaturan: `minutes` (timer) atau `hour`+`minute` (jam tertentu).
#[tauri::command]
pub fn alarm_add(
    minutes: Option<u64>,
    hour: Option<u32>,
    minute: Option<u32>,
    label: Option<String>,
) -> Result<(), String> {
    let label = label.unwrap_or_default();
    let spec = match (minutes, hour, minute) {
        (Some(m), _, _) if !(1..=MAX_TIMER_MINUTES).contains(&m) => {
            return Err(format!("Lama timer 1 sampai {MAX_TIMER_MINUTES} menit"));
        }
        (Some(m), _, _) => crate::alarm::AlarmSpec::In {
            seconds: m * 60,
            label,
        },
        (None, Some(hour), Some(minute)) => crate::alarm::AlarmSpec::At {
            hour,
            minute,
            label,
        },
        _ => return Err("Isi lama timer atau jam alarm".into()),
    };
    let fire_at =
        crate::alarm::resolve_fire_at(&spec, chrono::Local::now()).ok_or("Waktu tidak valid")?;
    let label = match spec {
        crate::alarm::AlarmSpec::In { seconds, label } if label.trim().is_empty() => {
            format!("timer {} menit", seconds / 60)
        }
        crate::alarm::AlarmSpec::In { label, .. } | crate::alarm::AlarmSpec::At { label, .. } => {
            label
        }
    };
    crate::alarm::add(fire_at, label).map(|_| ())
}

#[tauri::command]
pub fn alarm_cancel(id: u64) -> Result<(), String> {
    crate::alarm::cancel_id(id).map(|_| ())
}
