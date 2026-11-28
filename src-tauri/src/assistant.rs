//! Mesin status asisten: listening → thinking → speaking, lalu overlay disembunyikan.
//! Saat siaga overlay tidak tampil sama sekali; status siaga hanya terlihat di tray.

use serde::Serialize;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

use crate::{ear::Ear, overlay, settings::SettingsStore, tray};

pub const STATE_EVENT: &str = "assistant://state";

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum AssistantState {
    #[default]
    Idle,
    Listening,
    Thinking,
    Speaking,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct StatePayload {
    pub state: AssistantState,
    /// Teks ucapan pengguna (parsial saat mendengar).
    pub partial: String,
    /// Balasan Jarvis; `reply_shown` = jumlah karakter yang sudah diucapkan.
    pub reply: String,
    pub reply_shown: usize,
    /// Label aksi yang dijalankan, mis. "Spotify · Fokus Pagi".
    pub action: Option<String>,
    pub latency_ms: Option<u32>,
}

#[derive(Default)]
pub struct Assistant {
    /// Naik setiap ada sesi baru, sehingga tugas berjangka sesi lama berhenti sendiri.
    generation: AtomicU64,
    muted: AtomicBool,
    current: Mutex<AssistantState>,
}

impl Assistant {
    pub fn is_muted(&self) -> bool {
        self.muted.load(Ordering::Relaxed)
    }

    pub fn set_muted(&self, muted: bool) {
        self.muted.store(muted, Ordering::Relaxed);
    }

    fn next_generation(&self) -> u64 {
        self.generation.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn is_current(&self, gen: u64) -> bool {
        self.generation.load(Ordering::SeqCst) == gen
    }

    fn state(&self) -> AssistantState {
        *self.current.lock().unwrap()
    }
}

fn emit(app: &AppHandle, payload: &StatePayload) {
    *app.state::<Assistant>().current.lock().unwrap() = payload.state;
    let _ = app.emit(STATE_EVENT, payload);
    tray::reflect_state(app, payload.state);
}

/// Ctrl+Space atau "Bicara sekarang" di tray: ucapan berikutnya langsung jadi perintah.
pub fn talk_now(app: &AppHandle) {
    if app.state::<Assistant>().is_muted() {
        return;
    }
    app.state::<Ear>().arm();
    listening(app, "");
}

/// Tampilkan overlay dalam mode mendengar dengan transkrip terbaru.
pub fn listening(app: &AppHandle, heard: &str) {
    app.state::<Assistant>().next_generation();
    emit(
        app,
        &StatePayload {
            state: AssistantState::Listening,
            partial: heard.to_string(),
            ..Default::default()
        },
    );
    overlay::show(app);
}

/// Perintah lengkap sudah terdengar.
///
/// Tahap 2 baru sampai mendengar: balasan berupa teks konfirmasi.
/// Tahap 3 akan menjalankan aksi dan membalas dengan suara Piper.
pub fn command(app: &AppHandle, heard: &str, command: &str) {
    let gen = app.state::<Assistant>().next_generation();
    let mut p = StatePayload {
        state: AssistantState::Thinking,
        partial: heard.to_string(),
        ..Default::default()
    };
    emit(app, &p);
    overlay::show(app);

    let app = app.clone();
    let reply = format!("Saya dengar: “{command}”. Menjalankan perintah hadir di tahap 3.");
    tauri::async_runtime::spawn(async move {
        let alive = |app: &AppHandle| app.state::<Assistant>().is_current(gen);
        tokio::time::sleep(Duration::from_millis(250)).await;
        if !alive(&app) {
            return;
        }
        p.state = AssistantState::Speaking;
        p.reply_shown = reply.chars().count();
        p.reply = reply;
        emit(&app, &p);

        let hide_after = app.state::<SettingsStore>().get().hide_after_secs as u64;
        tokio::time::sleep(Duration::from_secs(hide_after)).await;
        if alive(&app) {
            finish(&app);
        }
    });
}

/// Batalkan sesi berjalan dan kembali siaga.
pub fn cancel(app: &AppHandle) {
    app.state::<Assistant>().next_generation();
    app.state::<Ear>().disarm();
    finish(app);
}

/// Tutup overlay hanya kalau Jarvis masih menunggu perintah (bukan sedang menjawab).
pub fn cancel_if_listening(app: &AppHandle) {
    if app.state::<Assistant>().state() == AssistantState::Listening {
        cancel(app);
    }
}

fn finish(app: &AppHandle) {
    // Sembunyikan dulu, baru kosongkan isinya, agar tidak ada kedipan.
    overlay::hide(app);
    emit(app, &StatePayload::default());
}
