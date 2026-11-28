//! Mesin status asisten. Tahap 1 belum punya audio, jadi `talk_now` memutar
//! percakapan contoh agar alur overlay (mendengar → berpikir → berbicara) bisa dicoba.
//! Tahap 2 mengganti `run_demo` dengan pipeline mikrofon + prefix + Whisper.

use serde::Serialize;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

use crate::{overlay, settings::SettingsStore, tray};

pub const STATE_EVENT: &str = "assistant://state";

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum AssistantState {
    Idle,
    Listening,
    Thinking,
    Speaking,
}

#[derive(Debug, Clone, Serialize)]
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
    /// Naik setiap ada sesi baru, sehingga sesi lama berhenti sendiri.
    generation: AtomicU64,
    muted: AtomicBool,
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
}

pub fn emit(app: &AppHandle, payload: &StatePayload) {
    let _ = app.emit(STATE_EVENT, payload);
    tray::reflect_state(app, payload.state);
}

/// Dipanggil dari pintasan global dan menu tray "Bicara sekarang".
pub fn talk_now(app: &AppHandle) {
    let assistant = app.state::<Assistant>();
    if assistant.is_muted() {
        return;
    }
    let gen = assistant.next_generation();
    let app = app.clone();
    tauri::async_runtime::spawn(async move { run_demo(app, gen).await });
}

/// Hentikan sesi berjalan dan sembunyikan overlay.
pub fn cancel(app: &AppHandle) {
    app.state::<Assistant>().next_generation();
    emit(app, &idle());
    overlay::hide(app);
}

fn idle() -> StatePayload {
    StatePayload {
        state: AssistantState::Idle,
        partial: String::new(),
        reply: String::new(),
        reply_shown: 0,
        action: None,
        latency_ms: None,
    }
}

async fn run_demo(app: AppHandle, gen: u64) {
    const USER: &str = "Jarvis, buka Spotify dan putar playlist fokus";
    const REPLY: &str = "Siap. Ini masih contoh tahap 1, suara asli hadir di tahap 2.";

    let alive = |app: &AppHandle| app.state::<Assistant>().is_current(gen);
    let sleep = |ms: u64| tokio::time::sleep(Duration::from_millis(ms));

    overlay::show(&app);
    let mut p = idle();
    p.state = AssistantState::Listening;
    emit(&app, &p);

    // Teks ucapan muncul kata demi kata, seperti transkrip bertahap Whisper.
    let words: Vec<&str> = USER.split(' ').collect();
    for i in 1..=words.len() {
        sleep(240).await;
        if !alive(&app) {
            return;
        }
        p.partial = words[..i].join(" ");
        emit(&app, &p);
    }

    sleep(600).await;
    if !alive(&app) {
        return;
    }
    p.state = AssistantState::Thinking;
    p.latency_ms = Some(300);
    emit(&app, &p);

    sleep(500).await;
    p.state = AssistantState::Speaking;
    p.reply = REPLY.into();
    p.action = Some("Contoh aksi · belum dijalankan".into());
    let total = REPLY.chars().count();
    let mut shown = 0;
    while shown < total {
        if !alive(&app) {
            return;
        }
        shown = (shown + 2).min(total);
        p.reply_shown = shown;
        emit(&app, &p);
        sleep(45).await;
    }

    let hide_after = app.state::<SettingsStore>().get().hide_after_secs as u64;
    sleep(hide_after * 1000).await;
    if alive(&app) {
        emit(&app, &idle());
        overlay::hide(&app);
    }
}
