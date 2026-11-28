//! Mesin status asisten: listening → thinking → speaking, lalu overlay disembunyikan.
//! Saat siaga overlay tidak tampil sama sekali; status siaga hanya terlihat di tray.

use serde::Serialize;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

use crate::hands::{self, intent::Intent, Outcome};
use crate::{brain, history, misses, wiki};
use crate::{ear::Ear, overlay, settings::SettingsStore, tray, voice};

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
    /// Aksi berisiko yang menunggu jawaban "ya" (berlaku 15 detik).
    pending: Mutex<Option<(Intent, Instant)>>,
    /// AI baru saja bertanya balik: jawaban berikutnya langsung diteruskan ke AI.
    followup: Mutex<Option<Instant>>,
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

    fn set_pending(&self, intent: Intent) {
        *self.pending.lock().unwrap() = Some((intent, Instant::now()));
    }

    fn set_followup(&self) {
        *self.followup.lock().unwrap() = Some(Instant::now());
    }

    fn take_followup(&self) -> bool {
        self.followup
            .lock()
            .unwrap()
            .take()
            .is_some_and(|at| at.elapsed() < Duration::from_secs(20))
    }

    /// Ada aksi berisiko yang masih menunggu jawaban.
    pub fn has_pending(&self) -> bool {
        matches!(&*self.pending.lock().unwrap(), Some((_, at)) if at.elapsed() < Duration::from_secs(15))
    }

    fn take_pending(&self) -> Option<Intent> {
        self.pending
            .lock()
            .unwrap()
            .take()
            .filter(|(_, at)| at.elapsed() < Duration::from_secs(15))
            .map(|(i, _)| i)
    }

    /// Sedang mendengar, berpikir, atau bicara.
    pub fn is_busy(&self) -> bool {
        self.state() != AssistantState::Idle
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

/// Perintah lengkap sudah terdengar: jalankan, tampilkan balasan, lalu ucapkan dengan Piper.
pub fn command(app: &AppHandle, heard: &str, command: &str) {
    let gen = app.state::<Assistant>().next_generation();
    let started = Instant::now();
    let mut p = StatePayload {
        state: AssistantState::Thinking,
        partial: heard.to_string(),
        ..Default::default()
    };
    emit(app, &p);
    overlay::show(app);

    let app = app.clone();
    let command = command.to_string();
    std::thread::spawn(move || {
        let alive = || app.state::<Assistant>().is_current(gen);
        let settings = app.state::<SettingsStore>().get();
        let pending = app.state::<Assistant>().take_pending();
        let followup = app.state::<Assistant>().take_followup();
        let ai = brain::configured(&settings);
        let mut asked_ai = false;
        // Jawaban atas pertanyaan balik AI ("iya", "yang kedua") milik percakapan AI,
        // bukan perintah lokal.
        let mut outcome = if followup && pending.is_none() && ai {
            asked_ai = true;
            brain::ask(&app, &command, &settings)
        } else {
            hands::handle(&command, &settings, pending)
        };
        let local_miss = outcome.unknown;
        if outcome.unknown && ai && !asked_ai {
            log::info!("tidak dikenal lokal, tanya AI: “{command}”");
            asked_ai = true;
            outcome = brain::ask(&app, &command, &settings);
        }
        // Cadangan offline: AI tidak ada atau gagal → pertanyaan dijawab dari Wikipedia.
        let mut via = if asked_ai && !outcome.ai_failed {
            "ai"
        } else {
            "none"
        };
        if settings.offline_fallback && (outcome.ai_failed || (outcome.unknown && !asked_ai)) {
            if let Some(answer) = wiki::answer(&command, &settings.language, outcome.ai_failed) {
                outcome = Outcome {
                    reply: answer,
                    action: Some("Wikipedia".into()),
                    ..Default::default()
                };
                asked_ai = false;
                via = "wikipedia";
            }
        }
        if local_miss {
            misses::record(&command, via, outcome.action.clone());
        }
        log::info!(
            "hasil: aksi {:?}, balasan “{}”",
            outcome.action,
            outcome.reply
        );
        if !alive() {
            return;
        }

        p.state = AssistantState::Speaking;
        p.reply_shown = outcome.reply.chars().count();
        p.reply = outcome.reply.clone();
        p.action = outcome.action.clone();
        p.latency_ms = Some(started.elapsed().as_millis() as u32);
        emit(&app, &p);
        if settings.history_enabled {
            history::add(&app, &p.partial, &p.reply, p.action.clone(), p.latency_ms);
        }

        let spoke = match voice::speak(&app, &outcome.reply, alive) {
            Ok(()) => settings.voice_enabled,
            Err(e) => {
                log::warn!("suara: {e}");
                false
            }
        };
        if !alive() {
            return;
        }
        if let Some(after) = outcome.after {
            finish(&app);
            after.run();
            return;
        }
        if let Some(waiting) = outcome.confirm {
            // Tunggu jawaban "ya"/"batal" tanpa perlu menyebut prefix lagi.
            app.state::<Assistant>().set_pending(waiting);
            app.state::<Ear>().arm();
            p.state = AssistantState::Listening;
            p.partial.clear();
            emit(&app, &p);
            return;
        }
        if asked_ai && outcome.after.is_none() && outcome.reply.trim_end().ends_with('?') {
            // AI bertanya balik: dengarkan jawabannya tanpa perlu menyebut prefix lagi.
            app.state::<Assistant>().set_followup();
            app.state::<Ear>().arm();
            p.state = AssistantState::Listening;
            p.partial.clear();
            emit(&app, &p);
            return;
        }

        let until = Instant::now() + linger(spoke, settings.hide_after_secs);
        while Instant::now() < until {
            if !alive() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if alive() {
            finish(&app);
        }
    });
}

/// Berapa lama overlay tetap tampil setelah selesai. Kalau balasannya sudah diucapkan,
/// overlay langsung hilang; kalau tidak (suara mati), beri waktu untuk membaca.
fn linger(spoke: bool, hide_after_secs: u8) -> Duration {
    if spoke {
        Duration::from_millis(600)
    } else {
        Duration::from_secs(hide_after_secs as u64)
    }
}

/// Tampilkan dan ucapkan pesan singkat (mis. pengenalan suara gagal), lalu kembali siaga.
pub fn say(app: &AppHandle, message: &str) {
    let gen = app.state::<Assistant>().next_generation();
    let p = StatePayload {
        state: AssistantState::Speaking,
        reply: message.to_string(),
        reply_shown: message.chars().count(),
        ..Default::default()
    };
    emit(app, &p);
    overlay::show(app);
    let app = app.clone();
    std::thread::spawn(move || {
        let alive = || app.state::<Assistant>().is_current(gen);
        let settings = app.state::<SettingsStore>().get();
        let spoke = match voice::speak(&app, &p.reply, alive) {
            Ok(()) => settings.voice_enabled,
            Err(e) => {
                log::warn!("suara: {e}");
                false
            }
        };
        let until = Instant::now() + linger(spoke, settings.hide_after_secs);
        while Instant::now() < until {
            if !alive() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if alive() {
            finish(&app);
        }
    });
}

/// Batalkan sesi berjalan dan kembali siaga.
pub fn cancel(app: &AppHandle) {
    app.state::<Assistant>().next_generation();
    app.state::<Assistant>().take_pending();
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
