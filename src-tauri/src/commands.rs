//! Perintah yang dipanggil UI lewat `invoke`.

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_autostart::ManagerExt;

use crate::ear::{capture, models, Ear, EarStatus};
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
    let (old, mut saved) = store.edit(|old, commit| {
        let settings = old.with_patch(patch)?;
        let changed = !hotkey::same(&old.hotkey, &settings.hotkey);
        if changed {
            hotkey::register(&app, &settings.hotkey)?;
        }
        let result = commit(settings.clone());
        if changed {
            let remove = if result.is_ok() {
                &old.hotkey
            } else {
                &settings.hotkey
            };
            if let Err(e) = hotkey::unregister(&app, remove) {
                log::warn!("gagal melepas pintasan {remove}: {e}");
            }
        }
        Ok((old.clone(), result?))
    })?;
    if saved.jarvis_enabled != old.jarvis_enabled {
        if !saved.jarvis_enabled {
            assistant::cancel(&app);
        } else {
            if !crate::data_dir().join(crate::mic_mute::FILE_NAME).exists() {
                let _ = crate::tray::set_muted(&app, false);
            }
            crate::setup::first_run(&app);
            saved = store.get();
        }
        crate::tray::reflect_jarvis(&app);
        crate::dictate::configure(
            &app,
            saved.jarvis_enabled && saved.dictation_enabled,
            &saved.dictation_hotkey,
        );
        app.state::<Ear>().restart();
    } else if saved.dictation_enabled != old.dictation_enabled
        || saved.dictation_hotkey != old.dictation_hotkey
    {
        crate::dictate::configure(
            &app,
            saved.jarvis_enabled && saved.dictation_enabled,
            &saved.dictation_hotkey,
        );
    }

    if (saved.language != old.language || saved.ui_language != old.ui_language)
        && saved.jarvis_enabled == old.jarvis_enabled
    {
        crate::tray::reflect_jarvis(&app);
    }
    let mic_muted = app.state::<assistant::Assistant>().is_muted();
    crate::overlay::apply_settings(&saved, mic_muted);
    crate::hud::set_enabled(saved.island_enabled && saved.island_volume_hud);
    crate::hud::set_hardware_enabled(saved.island_enabled && saved.island_hardware_hud);
    if saved.island_enabled != old.island_enabled
        || saved.island_notifications != old.island_notifications
        || saved.island_hide_windows_banner != old.island_hide_windows_banner
        || saved.read_incoming_messages != old.read_incoming_messages
    {
        crate::notifications::wake_settings();
    }
    if (!saved.island_enabled || !saved.island_update_notif)
        && (old.island_enabled && old.island_update_notif)
    {
        crate::overlay::set_update(None);
    }
    if saved.island_enabled != old.island_enabled
        || saved.island_privacy != old.island_privacy
        || saved.meeting_mode_enabled != old.meeting_mode_enabled
    {
        crate::privacy::wake_settings();
    }
    if saved.island_calendar != old.island_calendar
        || saved.briefing_calendar != old.briefing_calendar
        || saved.island_enabled != old.island_enabled
    {
        crate::briefing::wake_calendar_watch();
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
        || saved.language != old.language
        || saved.wake_v2 != old.wake_v2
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
pub fn get_mic_muted(app: AppHandle) -> bool {
    app.state::<assistant::Assistant>().is_muted()
}

#[tauri::command]
pub fn set_mic_muted(app: AppHandle, muted: bool) -> Result<bool, String> {
    crate::tray::set_muted(&app, muted)?;
    Ok(app.state::<assistant::Assistant>().is_muted())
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
    models::clear_cancel();
    models::set_download_source(crate::overlay::DownloadSource::Settings);
    models::download(app.clone(), key).await?;
    app.state::<Ear>().restart();
    let _ = app.emit("models://updated", models::status(&app));
    Ok(())
}

#[tauri::command]
pub fn delete_model(app: AppHandle, key: String) -> Result<Vec<models::ModelStatus>, String> {
    models::remove_whisper(&app, &key)?;
    app.state::<Ear>().restart();
    let list = models::status(&app);
    let _ = app.emit("models://updated", &list);
    Ok(list)
}

#[tauri::command]
pub fn download_state() -> Option<crate::overlay::DownloadNotice> {
    crate::overlay::current_download()
}

#[tauri::command]
pub fn cancel_download() {
    models::request_cancel();
}

#[tauri::command]
pub async fn retry_download(app: AppHandle) -> Result<(), String> {
    models::clear_cancel();
    let current = crate::overlay::current_download();
    if current
        .as_ref()
        .is_some_and(|d| d.source == crate::overlay::DownloadSource::Setup)
    {
        crate::setup::start(&app);
        return Ok(());
    }
    if let Some(key) = current.map(|d| d.key).or_else(models::last_download_key) {
        models::set_download_source(crate::overlay::DownloadSource::Settings);
        models::download(app.clone(), key).await?;
        app.state::<Ear>().restart();
    } else {
        crate::setup::start(&app);
    }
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
            return Err(crate::i18n::tr("voice_test_unavailable"));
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

#[tauri::command]
pub fn open_mic_privacy() -> Result<(), String> {
    crate::hands::system::shell_open("ms-settings:privacy-microphone")
}

#[tauri::command]
pub fn check_mic_permission(ear: State<'_, Ear>) -> bool {
    !crate::ear::is_mic_permission_denied(&ear)
}

#[tauri::command]
pub fn open_welcome(app: AppHandle) {
    crate::windows::show_welcome(&app);
}

#[tauri::command]
pub fn finish_welcome(app: AppHandle, open_settings: bool) {
    crate::windows::finish_welcome(&app, open_settings);
}

#[tauri::command]
pub async fn play_voice_sample(app: AppHandle, mode: String) -> Result<(), String> {
    let lang = app.state::<SettingsStore>().get().ui_language;
    let sample = crate::i18n::text(&lang, "welcome_voice_sample").to_string();
    let mut s = app.state::<SettingsStore>().get();
    s.voice_enabled = true;
    s.tts = if mode == "piper" {
        "piper".into()
    } else {
        "windows".into()
    };
    s.voice = if lang == "id" {
        "voice-id".into()
    } else {
        "voice-en-us".into()
    };
    if mode == "piper" && !crate::voice::ready(&app, &s) {
        crate::voice::chime(&app);
        return Ok(());
    }
    tokio::task::spawn_blocking(move || {
        if crate::voice::ready(&app, &s) {
            let _ = crate::voice::speak_with(&app, &s, &sample, || true);
        }
    })
    .await
    .map_err(|e| e.to_string())
}

/// Buka Settings Windows > Sistem > Notifikasi (untuk mengatur Jangan Ganggu bila diperlukan).
#[tauri::command]
pub fn open_notifications_settings() -> Result<(), String> {
    crate::hands::system::shell_open("ms-settings:notifications")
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

#[tauri::command]
pub fn take_pending_command() -> Option<String> {
    crate::windows::take_pending_make_command()
}

#[tauri::command]
pub fn display_count() -> usize {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CMONITORS};
        // SAFETY: `GetSystemMetrics(SM_CMONITORS)` baca-saja dan mengecualikan pseudo-monitor.
        let count = unsafe { GetSystemMetrics(SM_CMONITORS) };
        count.max(1) as usize
    }
    #[cfg(not(windows))]
    {
        1
    }
}

/// Buka formulir laporan masalah GitHub dengan versi app, Windows, dan mode STT terisi.
#[tauri::command]
pub fn report_issue(app: AppHandle) -> Result<(), String> {
    let s = app.state::<SettingsStore>().get();
    let stt = match s.stt.as_str() {
        "groq" => "Groq",
        "gemini" => "Gemini",
        "local" => "Lokal (Whisper)",
        _ => "Otomatis",
    };
    let win = windows_version_label();
    let url = format!(
        "https://github.com/ajimikoo/GogoJarvis/issues/new?template=bug_report.yml&versi={}&windows={}&stt={}",
        crate::hands::url_encode(env!("CARGO_PKG_VERSION")),
        crate::hands::url_encode(&win),
        crate::hands::url_encode(stt),
    );
    crate::hands::system::shell_open(&url)
}

#[cfg(windows)]
fn windows_version_label() -> String {
    fn reg_sz(name: &str) -> Option<String> {
        use windows_sys::Win32::System::Registry::{
            RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ,
        };
        let sub: Vec<u16> = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\0"
            .encode_utf16()
            .collect();
        let val: Vec<u16> = format!("{name}\0").encode_utf16().collect();
        let mut size: u32 = 0;
        // SAFETY: string berakhiran nol; `pvData` null hanya menanyakan ukuran buffer.
        let rc = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                sub.as_ptr(),
                val.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                &mut size,
            )
        };
        if rc != 0 || size <= 2 {
            return None;
        }
        let mut buf = vec![0u16; (size as usize).div_ceil(2)];
        let mut out_size = (buf.len() * 2) as u32;
        // SAFETY: `buf` cukup besar untuk `out_size` byte dan berakhiran nol.
        let rc = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                sub.as_ptr(),
                val.as_ptr(),
                RRF_RT_REG_SZ,
                std::ptr::null_mut(),
                buf.as_mut_ptr().cast(),
                &mut out_size,
            )
        };
        if rc != 0 {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let text = String::from_utf16_lossy(&buf[..len]).trim().to_string();
        (!text.is_empty()).then_some(text)
    }

    let build_str = reg_sz("CurrentBuildNumber");
    let build_num = build_str
        .as_deref()
        .and_then(|b| b.parse::<u32>().ok())
        .unwrap_or(0);
    let major = if build_num >= 22000 {
        "Windows 11"
    } else if build_num > 0 {
        "Windows 10"
    } else {
        "Windows"
    };
    let display = reg_sz("DisplayVersion");
    match (display, build_str) {
        (Some(d), Some(b)) => format!("{major} {d} (build {b})"),
        (Some(d), None) => format!("{major} {d}"),
        (None, Some(b)) => format!("{major} (build {b})"),
        (None, None) => major.into(),
    }
}

#[cfg(not(windows))]
fn windows_version_label() -> String {
    "Windows".into()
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
    // Pengenalan suara perlu dibangun ulang jika pakai Otomatis atau penyedia ini.
    let cur_stt = app.state::<SettingsStore>().get().stt;
    if cur_stt == "auto" || cur_stt == provider {
        app.state::<Ear>().restart();
    }
    let list = crate::brain::providers_info();
    let _ = app.emit("providers://updated", &list);
    Ok(list)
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

/// Catatan perubahan, disisipkan saat build: `CHANGELOG.md` (Indonesia) atau `CHANGELOG.en.md`
/// (English). Tanpa `lang`, dipakai bahasa tampilan saat ini.
#[tauri::command]
pub fn changelog(lang: Option<String>, store: State<'_, SettingsStore>) -> &'static str {
    changelog_text(lang.as_deref().unwrap_or(&store.get().ui_language))
}

fn changelog_text(lang: &str) -> &'static str {
    if lang == "id" {
        include_str!("../../CHANGELOG.md")
    } else {
        include_str!("../../CHANGELOG.en.md")
    }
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

// ---------- Nada dering alarm kustom ----------

pub(crate) fn ringtones_dir() -> std::path::PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("id.gogojarvis.app")
        .join("ringtones")
}

/// Buka dialog pilih file audio Windows lalu salin ke folder nada dering Jarvis.
#[tauri::command]
pub async fn pick_alarm_audio(app: AppHandle) -> Result<Option<Settings>, String> {
    tauri::async_runtime::spawn_blocking(move || -> Result<Option<Settings>, String> {
        #[cfg(not(windows))]
        {
            let _ = app;
            return Err("Pemilih file audio hanya tersedia di Windows.".into());
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            use std::path::PathBuf;
            use std::process::Command;

            const SCRIPT: &str = r#"
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
Add-Type -AssemblyName System.Windows.Forms
$d = New-Object System.Windows.Forms.OpenFileDialog
$d.Title = 'Pilih audio alarm untuk GogoJarvis'
$d.Filter = 'Audio (*.wav;*.mp3;*.m4a;*.wma)|*.wav;*.mp3;*.m4a;*.wma'
$d.CheckFileExists = $true
if ($d.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {
    [Console]::Out.Write($d.FileName)
}
"#;
            let mut cmd = Command::new("powershell");
            cmd.args(["-NoProfile", "-STA", "-Command", SCRIPT])
                .creation_flags(0x0800_0000);
            let out = cmd.output().map_err(|e| {
                crate::i18n::trf("file_dialog_failed", &[("detail", &e.to_string())])
            })?;
            let chosen = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if chosen.is_empty() {
                return Ok(None);
            }
            let src = PathBuf::from(&chosen);
            let meta = std::fs::metadata(&src)
                .map_err(|e| format!("File audio tidak bisa dibaca: {e}"))?;
            if meta.len() > 20 * 1024 * 1024 {
                return Err("Ukuran file audio maksimal 20 MB.".into());
            }
            let ext = src
                .extension()
                .and_then(|e| e.to_str())
                .map(str::to_ascii_lowercase)
                .filter(|e| matches!(e.as_str(), "wav" | "mp3" | "m4a" | "wma"))
                .ok_or("Format audio harus WAV, MP3, M4A, atau WMA.")?;
            let stem = src
                .file_stem()
                .and_then(|s| s.to_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Nada kustom")
                .chars()
                .take(64)
                .collect::<String>();
            let id = format!(
                "t{}",
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis())
                    .unwrap_or(0)
            );
            let dir = ringtones_dir();
            std::fs::create_dir_all(&dir).map_err(|e| {
                crate::i18n::trf("ringtone_dir_failed", &[("detail", &e.to_string())])
            })?;
            let dest = dir.join(format!("{id}.{ext}"));
            std::fs::copy(&src, &dest).map_err(|e| {
                crate::i18n::trf("ringtone_copy_failed", &[("detail", &e.to_string())])
            })?;

            let store = app.state::<SettingsStore>();
            let saved = store.update(|next| {
                next.alarm_custom_tones
                    .push(crate::settings::CustomRingtone {
                        id: id.clone(),
                        name: stem,
                        path: dest.to_string_lossy().into_owned(),
                    });
                next.alarm_ringtone = format!("custom:{id}");
            })?;
            let _ = app.emit(SETTINGS_EVENT, &saved);
            Ok(Some(saved))
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Hapus nada dering alarm kustom berdasarkan ID.
#[tauri::command]
pub fn remove_alarm_audio(app: AppHandle, id: String) -> Result<Settings, String> {
    let store = app.state::<SettingsStore>();
    let mut removed_path = None;
    let saved = store.update(|next| {
        if let Some(pos) = next.alarm_custom_tones.iter().position(|t| t.id == id) {
            removed_path = Some(std::path::PathBuf::from(
                next.alarm_custom_tones.remove(pos).path,
            ));
        }
        if next.alarm_ringtone == format!("custom:{id}") {
            next.alarm_ringtone = "classic".into();
        }
    })?;
    let dir = ringtones_dir();
    if let Some(p) = removed_path {
        if let (Ok(file), Ok(root)) = (std::fs::canonicalize(&p), std::fs::canonicalize(&dir)) {
            if file.starts_with(&root) {
                let _ = std::fs::remove_file(file);
            }
        }
    }
    let _ = app.emit(SETTINGS_EVENT, &saved);
    Ok(saved)
}

/// Putar pratinjau nada dering alarm (~4 detik) dari Pengaturan.
#[tauri::command]
pub async fn preview_alarm_ringtone(app: AppHandle, ringtone: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let s = app.state::<SettingsStore>().get();
        crate::voice::play_alarm_ringtone(&app, &ringtone, &s.alarm_custom_tones, 4, true);
    })
    .await
    .map_err(|e| e.to_string())
}

/// Hentikan pratinjau nada dering alarm.
#[tauri::command]
pub fn stop_alarm_preview() {
    crate::voice::stop_alarm_preview();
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
    paused_left: Option<u64>,
}

#[tauri::command]
pub fn alarms_list() -> Vec<AlarmItem> {
    crate::alarm::list_with_paused()
        .into_iter()
        .map(|(a, paused_left)| AlarmItem {
            id: a.id,
            clock: crate::alarm::format_clock(a.fire_at, false),
            label: a.label,
            fire_ms: a.fire_at * 1000,
            paused_left,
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
        _ => return Err(crate::i18n::tr("alarm_spec_needed")),
    };
    let fire_at = crate::alarm::resolve_fire_at(&spec, chrono::Local::now())
        .ok_or_else(|| crate::i18n::tr("alarm_time_invalid"))?;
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

#[cfg(test)]
mod tests {
    use super::changelog_text;

    #[test]
    fn changelog_follows_the_requested_language() {
        assert!(changelog_text("en").contains("Changelog"));
        assert!(changelog_text("en").contains("GogoJarvis release notes"));
        assert!(changelog_text("id").contains("Catatan perubahan GogoJarvis"));
        assert_eq!(changelog_text("auto"), changelog_text("en"));
    }
}
