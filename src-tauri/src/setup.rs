//! Persiapan saat pertama jalan: unduh semua model yang dibutuhkan secara berurutan
//! (Whisper, wake word prefix, Silero VAD, mesin Piper + suara), tanpa pengguna harus mencari tombolnya.

use std::sync::atomic::{AtomicBool, Ordering};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::ear::{models, Ear};
use crate::settings::{Settings, SettingsStore};

pub const EVENT: &str = "setup://progress";

#[derive(Default)]
pub struct Setup {
    running: AtomicBool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Item {
    pub key: String,
    pub label: String,
    pub approx_mb: u32,
    /// Gagal tidak menghentikan persiapan (mis. model wake word belum dilatih).
    pub optional: bool,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Progress {
    pub running: bool,
    /// Langkah yang sedang berjalan, mulai dari 1.
    pub step: usize,
    pub total: usize,
    pub label: String,
    /// Kunci model yang sedang diunduh (untuk mencocokkan `models://progress`).
    pub key: String,
    pub done: bool,
    pub errors: Vec<String>,
}

/// Model yang belum ada di PC ini, sesuai pengaturan sekarang.
pub fn missing(app: &AppHandle, s: &Settings) -> Vec<Item> {
    plan_models(
        s,
        |key| models::is_installed(app, key),
        || {
            let locale = crate::voice::locale(&s.voice);
            crate::voice::prefers_windows(&s.tts, locale)
                && crate::winvoice::voice_name(locale).is_some()
        },
    )
}

fn plan_models(
    s: &Settings,
    have: impl Fn(&str) -> bool,
    windows_voice: impl FnOnce() -> bool,
) -> Vec<Item> {
    if !s.jarvis_enabled {
        return Vec::new();
    }
    let mut items = Vec::new();
    // Model Whisper STT lokal ("id" / "turbo") bersifat opsional dan tidak pernah diunduh
    // otomatis saat instalasi awal maupun saat menyalakan Jarvis; pengguna mengisi API key
    // Groq/Gemini atau mengunduhnya manual jika ingin mode offline.
    let wake = models::wake_key(&s.prefix);
    if !have(&wake) {
        items.push(Item {
            key: wake,
            label: crate::i18n::fill(&s.ui_language, "setup_wake", "{prefix}", &s.prefix),
            approx_mb: 3,
            optional: true,
        });
    }
    if !have(models::SILERO.key) {
        items.push(Item {
            key: models::SILERO.key.into(),
            label: crate::i18n::text(&s.ui_language, "setup_vad").into(),
            approx_mb: models::SILERO.approx_mb,
            optional: true,
        });
    }
    if s.voice_enabled && !windows_voice() && (!have(models::PIPER.key) || !have(&s.voice)) {
        let voice = models::spec(&s.voice);
        let engine = if have(models::PIPER.key) {
            0
        } else {
            models::PIPER.approx_mb
        };
        items.push(Item {
            key: voice.key.into(),
            label: crate::i18n::text(&s.ui_language, "setup_piper").into(),
            approx_mb: voice.approx_mb + engine,
            optional: false,
        });
    }
    items
}

pub fn is_running(app: &AppHandle) -> bool {
    app.state::<Setup>().running.load(Ordering::SeqCst)
}

/// Mulai persiapan di latar belakang. Tidak melakukan apa-apa kalau sudah berjalan
/// atau semua model sudah ada.
pub fn start(app: &AppHandle) {
    let s = app.state::<SettingsStore>().get();
    let items = missing(app, &s);
    if items.is_empty() || app.state::<Setup>().running.swap(true, Ordering::SeqCst) {
        return;
    }
    let app = app.clone();
    models::clear_cancel();
    models::set_download_source(crate::overlay::DownloadSource::Setup);
    tauri::async_runtime::spawn(async move {
        let mut queue = items;
        let mut p = Progress {
            running: true,
            total: queue.len(),
            ..Default::default()
        };
        let mut next = 0;
        loop {
            while next < queue.len() {
                if !app.state::<SettingsStore>().get().jarvis_enabled
                    || models::is_cancel_requested()
                {
                    break;
                }
                let item = queue[next].clone();
                next += 1;
                p.step = next;
                p.label = item.label.clone();
                p.key = item.key.clone();
                let _ = app.emit(EVENT, &p);
                if let Err(e) = models::download(app.clone(), item.key.clone()).await {
                    log::warn!("persiapan {}: {e}", item.key);
                    if !item.optional || models::is_cancel_requested() {
                        p.errors.push(format!("{}: {e}", item.label));
                    }
                    if models::is_cancel_requested() {
                        break;
                    }
                }
            }
            // Setelan bisa berubah selama unduhan (mis. ganti bahasa memindah suara balasan).
            // Model wajib yang baru dibutuhkan ikut diunduh sebelum persiapan dinyatakan selesai.
            let current = app.state::<SettingsStore>().get();
            if !current.jarvis_enabled || models::is_cancel_requested() {
                break;
            }
            let extra: Vec<Item> = missing(&app, &current)
                .into_iter()
                .filter(|i| !i.optional && !queue.iter().any(|q| q.key == i.key))
                .collect();
            if extra.is_empty() {
                break;
            }
            queue.extend(extra);
            p.total = queue.len();
        }
        app.state::<Setup>().running.store(false, Ordering::SeqCst);
        p.running = false;
        p.done = true;
        let _ = app.emit(EVENT, &p);
        if p.errors.is_empty() && !models::is_cancel_requested() {
            let _ = app.emit(
                models::DOWNLOAD_STATE_EVENT,
                &Option::<crate::overlay::DownloadNotice>::None,
            );
            crate::overlay::set_download(None);
            maybe_show_voice_invite(&app);
        }
        crate::tray::reflect_download(&app);
        app.state::<Ear>().restart();
        crate::voice::warm_up(&app);
    });
}

fn maybe_show_voice_invite(app: &AppHandle) {
    let s = app.state::<SettingsStore>().get();
    if !s.jarvis_enabled || !s.island_enabled {
        return;
    }
    let Some(dir) = app.path().app_local_data_dir().ok() else {
        return;
    };
    let marker = dir.join("models").join(".voice_invited");
    if marker.exists() {
        return;
    }
    if let Some(parent) = marker.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(&marker, b"1");
    let muted = app.state::<crate::assistant::Assistant>().is_muted();
    crate::overlay::show_voice_invite(muted);
}

/// Saat Jarvis mulai, unduh model yang belum ada (pertama kali jalan, atau setelah pembaruan).
pub fn first_run(app: &AppHandle) {
    let mut s = app.state::<SettingsStore>().get();
    if !s.jarvis_enabled {
        return;
    }
    // Prefix lama yang bukan dari daftar model siap pakai (mis. "Friday") tidak punya model
    // wake word, jadi pindah ke "Hey Jarvis".
    let wake = models::wake_key(&s.prefix);
    if !models::is_prebuilt_wake(&wake) {
        log::info!(
            "prefix “{}” tidak ada di daftar model, diganti ke “Hey Jarvis”",
            s.prefix
        );
        s.prefix = "Hey Jarvis".into();
        match app.state::<SettingsStore>().set(s.clone()) {
            Ok(saved) => s = saved,
            Err(e) => log::warn!("{e}"),
        }
    }
    // Model wajib yang belum ada, atau model wake word yang dipilih belum diunduh.
    if missing(app, &s)
        .iter()
        .any(|i| !i.optional || models::is_prebuilt_wake(&i.key) || i.key == models::SILERO.key)
    {
        start(app);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disabled_jarvis_does_not_inspect_or_schedule_models() {
        let settings = Settings {
            jarvis_enabled: false,
            ..Settings::default()
        };
        assert!(plan_models(
            &settings,
            |_| panic!("disabled setup inspected a model"),
            || panic!("disabled setup queried Windows speech")
        )
        .is_empty());
    }

    #[test]
    fn enabled_jarvis_queues_only_wake_word_and_vad_never_whisper() {
        let settings = Settings {
            jarvis_enabled: true,
            voice_enabled: false,
            ..Settings::default()
        };
        let keys: Vec<String> = plan_models(&settings, |_| false, || true)
            .into_iter()
            .map(|i| i.key)
            .collect();
        assert_eq!(
            keys,
            vec!["wake-hey-jarvis".to_string(), "silero-vad".to_string()]
        );
    }
}
