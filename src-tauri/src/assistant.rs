//! Mesin status asisten: listening → thinking → speaking, lalu overlay disembunyikan.
//! Saat siaga overlay tidak tampil sama sekali; status siaga hanya terlihat di tray.

use serde::Serialize;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

static LAST_REPLY: OnceLock<Mutex<String>> = OnceLock::new();

pub(crate) fn remember_reply(text: &str) {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return;
    }
    let store = LAST_REPLY.get_or_init(|| Mutex::new(String::new()));
    *store.lock().unwrap_or_else(|e| e.into_inner()) = trimmed.to_string();
}

/// Jawaban terakhir Jarvis yang bisa disalin ulang lewat perintah "salin jawaban tadi".
pub fn last_reply() -> Option<String> {
    let store = LAST_REPLY.get()?;
    let guard = store.lock().unwrap_or_else(|e| e.into_inner());
    (!guard.is_empty()).then(|| guard.clone())
}

use crate::hands::{self, intent::Intent, Outcome};
use crate::{brain, guesses, history, misses, wiki};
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
    /// Jarvis menunggu jawaban atas pertanyaannya selama sekian detik (hitung mundur di pulau).
    pub wait_secs: Option<u8>,
    /// Pilihan cepat yang bisa diklik di kartu (mis. "Ringkas" untuk file yang dijatuhkan).
    pub choices: Vec<String>,
}

/// Lama menunggu jawaban atas pertanyaan balik atau konfirmasi "ya".
const FOLLOWUP_SECS: u64 = 10;

#[derive(Default)]
pub struct Assistant {
    /// Naik setiap ada sesi baru, sehingga tugas berjangka sesi lama berhenti sendiri.
    generation: AtomicU64,
    muted: AtomicBool,
    dictating: AtomicBool,
    current: Mutex<AssistantState>,
    /// Aksi berisiko yang menunggu jawaban "ya" (berlaku 15 detik).
    pending: Mutex<Option<(Intent, Instant)>>,
    /// AI baru saja bertanya balik: jawaban berikutnya langsung diteruskan ke AI.
    followup: Mutex<Option<Instant>>,
    /// File yang dijatuhkan ke Dynamic Island: diingat selama kartunya masih tampil.
    file: Mutex<Option<FileSession>>,
}

/// File yang sedang dibahas. `waiting` = Gogo baru bertanya "Mau diapain?".
struct FileSession {
    file: std::sync::Arc<crate::filedrop::Loaded>,
    waiting: bool,
    at: Instant,
}

/// File dilupakan kalau tidak disinggung lagi selama ini.
const FILE_KEEP: Duration = Duration::from_secs(180);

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

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    pub fn is_current(&self, gen: u64) -> bool {
        self.generation() == gen
    }

    fn set_pending(&self, intent: Intent) {
        *self.pending.lock().unwrap() = Some((intent, Instant::now()));
    }

    fn set_file(&self, file: std::sync::Arc<crate::filedrop::Loaded>, waiting: bool) {
        *self.file.lock().unwrap() = Some(FileSession {
            file,
            waiting,
            at: Instant::now(),
        });
    }

    fn clear_file(&self) {
        *self.file.lock().unwrap() = None;
    }

    /// File yang masih dibahas, plus apakah Gogo sedang menunggu instruksinya. Status
    /// menunggu diambil (hanya satu pemanggil yang menjalankan instruksi bawaan).
    fn take_file(&self) -> Option<(std::sync::Arc<crate::filedrop::Loaded>, bool)> {
        let mut guard = self.file.lock().unwrap();
        let session = guard.as_mut()?;
        if session.at.elapsed() > FILE_KEEP {
            *guard = None;
            return None;
        }
        let waiting = std::mem::take(&mut session.waiting);
        session.at = Instant::now();
        Some((session.file.clone(), waiting))
    }

    fn set_file_waiting(&self) {
        if let Some(session) = self.file.lock().unwrap().as_mut() {
            session.waiting = true;
            session.at = Instant::now();
        }
    }

    fn file_waiting(&self) -> bool {
        self.file
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|s| s.waiting)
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
    overlay::state(payload);
    tray::reflect_state(app, payload.state);
}

/// Pintasan global: ucapan berikutnya langsung jadi perintah.
/// Kalau Jarvis sedang berpikir atau bicara, sesi itu langsung dipotong (barge-in):
/// sesi baru membuat `alive()` sesi lama jadi false, jadi suaranya berhenti dalam ~30 ms.
pub fn talk_now(app: &AppHandle) {
    if app.state::<Assistant>().is_muted() {
        return;
    }
    let interrupted = app.state::<Assistant>().is_busy();
    app.state::<Ear>().arm();
    listening(app, "");
    if interrupted {
        log::info!("pintasan ditekan saat GogoJarvis sibuk: sesi dipotong");
    }
    voice::chime(app);
}

/// Tampilkan overlay dalam mode mendengar dengan transkrip terbaru.
pub fn listening(app: &AppHandle, heard: &str) {
    let assistant = app.state::<Assistant>();
    assistant.dictating.store(false, Ordering::SeqCst);
    assistant.next_generation();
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

/// Overlay saat pengguna menahan tombol dikte cepat.
pub fn dictating(app: &AppHandle, label: &str) {
    let assistant = app.state::<Assistant>();
    assistant.dictating.store(true, Ordering::SeqCst);
    assistant.next_generation();
    emit(
        app,
        &StatePayload {
            state: AssistantState::Listening,
            partial: label.to_string(),
            ..Default::default()
        },
    );
    overlay::show(app);
}

/// Overlay saat audio dikte cepat sedang dikirim ke STT / dirapikan.
pub fn dictating_busy(app: &AppHandle) {
    let assistant = app.state::<Assistant>();
    if !assistant.dictating.load(Ordering::SeqCst) {
        return;
    }
    emit(
        app,
        &StatePayload {
            state: AssistantState::Thinking,
            partial: "Memproses dikte…".into(),
            ..Default::default()
        },
    );
}

pub fn cancel_if_dictating(app: &AppHandle) {
    if app
        .state::<Assistant>()
        .dictating
        .swap(false, Ordering::SeqCst)
    {
        app.state::<Assistant>().next_generation();
        finish(app);
    }
}

/// Konfirmasi visual singkat bahwa hasil dikte telah ditempel ke kursor aktif (tanpa suara TTS).
pub fn finish_dictation_done(app: &AppHandle, pasted_text: &str) {
    let assistant = app.state::<Assistant>();
    if !assistant.dictating.swap(false, Ordering::SeqCst) {
        return;
    }
    let gen = assistant.next_generation();
    let preview: String = pasted_text.chars().take(72).collect();
    emit(
        app,
        &StatePayload {
            state: AssistantState::Speaking,
            partial: preview,
            reply: "Dikte ditempel.".into(),
            reply_shown: "Dikte ditempel.".chars().count(),
            action: Some("Dikte".into()),
            ..Default::default()
        },
    );
    overlay::show(app);
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(900));
        if app.state::<Assistant>().is_current(gen) {
            finish(&app);
        }
    });
}

/// Pilihan cepat di kartu "Mau diapain filenya?" (urutan = indeks tombol di pulau).
const FILE_CHOICES: [(&str, &str, &str, &str); 3] = [
    (
        "Ringkas",
        "Summarize",
        "Ringkas inti dan hal pentingnya.",
        "Summarize the key points.",
    ),
    (
        "Poin penting",
        "Key points",
        "Buat daftar poin penting, termasuk tanggal, angka, dan tenggat kalau ada.",
        "List the key points, including dates, numbers, and deadlines if any.",
    ),
    (
        "Terjemahkan",
        "Translate",
        "Terjemahkan ke bahasa Inggris (atau ke bahasa Indonesia kalau isinya sudah bahasa Inggris).",
        "Translate it to Indonesian (or to English if it's already in Indonesian).",
    ),
];

/// File dijatuhkan ke Dynamic Island: baca isinya di PC, lalu tanya mau diapakan.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn drop_files(app: &AppHandle, paths: Vec<std::path::PathBuf>) {
    let settings = app.state::<SettingsStore>().get();
    let en = settings.language == "en";
    let ready = crate::filedrop::Ready {
        ai: brain::configured(&settings),
        images: settings.ai_provider == "gemini",
    };
    let hover = crate::filedrop::hover(&paths, ready, en);
    let assistant = app.state::<Assistant>();
    assistant.dictating.store(false, Ordering::SeqCst);
    assistant.clear_file();
    app.state::<Ear>().disarm();
    if !hover.ok {
        // Langsung jelaskan kenapa file tidak bisa dibaca; tidak ada status "berpikir".
        let reply = match hover.title.as_str() {
            "Isi API key dulu" => {
                "Isi API key AI dulu di Pengaturan, Model AI, supaya aku bisa membaca file.".into()
            }
            "Add an API key first" => {
                "Add an AI API key in Settings, AI Model, so I can read files.".into()
            }
            _ if en => {
                format!("{} {}", hover.title, hover.detail)
                    .trim()
                    .to_string()
                    + "."
            }
            _ => format!(
                "{}. Seret PDF, Word, Excel, PowerPoint, teks, atau gambar.",
                hover.title
            ),
        };
        say(app, &reply);
        return;
    }
    let Some(path) = paths.into_iter().next() else {
        return;
    };
    let gen = assistant.next_generation();
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file")
        .to_string();
    emit(
        app,
        &StatePayload {
            state: AssistantState::Thinking,
            partial: if en {
                format!("Reading {name}")
            } else {
                format!("Membaca {name}")
            },
            ..Default::default()
        },
    );
    overlay::show(app);
    let app = app.clone();
    std::thread::spawn(move || {
        // Sesi file sengaja tidak ikut status mikrofon bisu: menjatuhkan file adalah aksi
        // langsung pengguna, dan menunggu mikrofon membuat pulau macet di "berpikir".
        let alive = || app.state::<Assistant>().is_current(gen);
        let loaded = match crate::filedrop::load(&path, en) {
            Ok(f) => std::sync::Arc::new(f),
            Err(e) => {
                if alive() {
                    finish_say_gen(&app, gen, &e);
                }
                return;
            }
        };
        if !alive() {
            return;
        }
        let label = loaded.label(en);
        let question = if en {
            "What should I do with it?"
        } else {
            "Mau diapain filenya?"
        };
        let choices: Vec<String> = FILE_CHOICES
            .iter()
            .map(|c| if en { c.1 } else { c.0 }.to_string())
            .collect();
        let mut p = StatePayload {
            state: AssistantState::Speaking,
            reply: question.into(),
            reply_shown: question.chars().count(),
            action: Some(label),
            choices,
            ..Default::default()
        };
        app.state::<Assistant>().set_file(loaded, false);
        emit(&app, &p);
        if let Err(e) = voice::speak(&app, question, alive) {
            log::warn!("suara: {e}");
        }
        if !alive() {
            return;
        }
        // Tunggu instruksi lewat suara (atau klik pilihan). Diam = ringkas.
        app.state::<Assistant>().set_file_waiting();
        if !app.state::<Assistant>().is_muted() {
            app.state::<Ear>().arm_for(FOLLOWUP_SECS);
        }
        p.state = AssistantState::Listening;
        p.wait_secs = Some(FOLLOWUP_SECS as u8);
        emit(&app, &p);
        // Cadangan kalau telinga tidak aktif (mikrofon bisu/terputus): habis waktu = ringkas.
        std::thread::sleep(Duration::from_secs(FOLLOWUP_SECS) + Duration::from_millis(600));
        if alive() {
            file_timeout(&app);
        }
    });
}

/// Pilihan cepat diklik di kartu file.
pub fn file_choice(app: &AppHandle, index: usize) {
    run_file_choice(app, index, false);
}

/// Waktu tunggu "Mau diapain filenya?" habis tanpa jawaban: ringkas.
fn file_timeout(app: &AppHandle) {
    run_file_choice(app, 0, true);
}

fn run_file_choice(app: &AppHandle, index: usize, only_if_waiting: bool) {
    let Some(choice) = FILE_CHOICES.get(index) else {
        return;
    };
    let en = app.state::<SettingsStore>().get().language == "en";
    let assistant = app.state::<Assistant>();
    let Some((file, waiting)) = assistant.take_file() else {
        return;
    };
    if only_if_waiting && !waiting {
        return;
    }
    assistant.dictating.store(false, Ordering::SeqCst);
    app.state::<Ear>().disarm();
    let gen = assistant.next_generation();
    let label = if en { choice.1 } else { choice.0 };
    let instruction = if en { choice.3 } else { choice.2 };
    spawn_file_response(app, label.to_string(), instruction.to_string(), file, gen);
}

fn spawn_file_response(
    app: &AppHandle,
    heard: String,
    instruction: String,
    file: std::sync::Arc<crate::filedrop::Loaded>,
    gen: u64,
) {
    spawn_response(
        app,
        heard,
        gen,
        false,
        move |app, settings, on_sentence, alive| {
            (
                brain::ask_about_file(app, &file, &instruction, settings, on_sentence, alive),
                true,
            )
        },
    );
}

/// Ganti isi pulau sesi `gen` dengan pesan singkat, ucapkan, lalu tutup.
fn finish_say_gen(app: &AppHandle, gen: u64, message: &str) {
    emit(
        app,
        &StatePayload {
            state: AssistantState::Speaking,
            reply: message.to_string(),
            reply_shown: message.chars().count(),
            ..Default::default()
        },
    );
    finish_say(app, gen, message);
}

/// Perintah lengkap sudah terdengar: jalankan, tampilkan balasan, lalu ucapkan dengan Piper.
pub fn command(app: &AppHandle, heard: &str, command: &str, session: u64) {
    let assistant = app.state::<Assistant>();
    assistant.dictating.store(false, Ordering::SeqCst);
    let gen = session.wrapping_add(1);
    if assistant.is_muted()
        || assistant
            .generation
            .compare_exchange(session, gen, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
    {
        return;
    }
    app.state::<Ear>().disarm();
    let command = command.to_string();
    spawn_response(
        app,
        heard.to_string(),
        gen,
        true,
        move |app, settings, on_sentence, alive| {
            decide(app, &command, settings, on_sentence, alive)
        },
    );
}

fn spawn_response<F>(app: &AppHandle, heard: String, gen: u64, respect_mute: bool, work: F)
where
    F: FnOnce(
            &AppHandle,
            &crate::settings::Settings,
            &dyn Fn(&str),
            &dyn Fn() -> bool,
        ) -> (Outcome, bool)
        + Send
        + 'static,
{
    let started = Instant::now();
    let mut p = StatePayload {
        state: AssistantState::Thinking,
        partial: heard,
        ..Default::default()
    };
    emit(app, &p);
    overlay::show(app);

    let app = app.clone();
    std::thread::spawn(move || {
        let alive = || {
            let assistant = app.state::<Assistant>();
            assistant.is_current(gen) && !(respect_mute && assistant.is_muted())
        };
        let settings = app.state::<SettingsStore>().get();
        let voice_settings = voice::effective(&app, settings.clone());
        // Kalimat yang dikirim ke suara selama balasan masih disusun (streaming AI).
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        let shown = std::cell::RefCell::new(String::new());

        let (outcome, asked_ai, spoke) = std::thread::scope(|scope| {
            // Suara berjalan di thread sendiri: kalimat pertama sudah terdengar selagi
            // AI masih menulis kalimat berikutnya.
            let speaker = scope.spawn(|| voice::speak_stream(&app, &voice_settings, rx, &alive));
            let on_sentence = |sentence: &str| {
                if !alive() {
                    return;
                }
                let mut so_far = shown.borrow_mut();
                if !so_far.is_empty() {
                    so_far.push(' ');
                }
                so_far.push_str(sentence);
                let _ = tx.send(sentence.to_string());
                let mut live = p.clone();
                live.state = AssistantState::Speaking;
                live.reply = so_far.clone();
                live.reply_shown = so_far.chars().count();
                live.latency_ms = Some(started.elapsed().as_millis() as u32);
                emit(&app, &live);
            };
            let (outcome, asked_ai) = work(&app, &settings, &on_sentence, &alive);
            if !alive() {
                drop(tx);
                let _ = speaker.join();
                return (outcome, asked_ai, false);
            }

            // Teks lengkap di overlay: yang sudah terucap lewat streaming + hasil aksi (kalau beda).
            let streamed = shown.borrow().clone();
            let reply = if streamed.is_empty() || outcome.reply.starts_with(&streamed) {
                outcome.reply.clone()
            } else {
                format!("{streamed} {}", outcome.reply)
            };
            p.state = AssistantState::Speaking;
            p.reply_shown = reply.chars().count();
            p.reply = reply;
            p.action = outcome.action.clone();
            p.latency_ms = Some(started.elapsed().as_millis() as u32);
            emit(&app, &p);
            if !outcome.skip_remember {
                remember_reply(&p.reply);
            }
            if app.state::<SettingsStore>().get().history_enabled {
                history::add(&app, &p.partial, &p.reply, p.action.clone(), p.latency_ms);
            }

            // Bagian balasan yang belum diucapkan (semua, kalau bukan dari streaming AI).
            let rest = if outcome.streamed.is_empty() {
                outcome.reply.as_str()
            } else {
                outcome
                    .reply
                    .strip_prefix(outcome.streamed.as_str())
                    .unwrap_or(outcome.reply.as_str())
            };
            for sentence in voice::sentences(rest) {
                let _ = tx.send(sentence);
            }
            drop(tx);
            let spoke = match speaker.join() {
                Ok(Ok(played)) => played,
                Ok(Err(e)) => {
                    log::warn!("suara: {e}");
                    false
                }
                Err(_) => false,
            };
            (outcome, asked_ai, spoke)
        });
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
            app.state::<Ear>().arm_for(FOLLOWUP_SECS);
            p.state = AssistantState::Listening;
            p.partial.clear();
            p.wait_secs = Some(FOLLOWUP_SECS as u8);
            emit(&app, &p);
            return;
        }
        if asked_ai && (outcome.asks || brain::asks_back(&p.reply)) {
            // AI bertanya balik (juga setelah menjalankan aksi, mis. membuka Spotify):
            // dengarkan jawabannya tanpa perlu menyebut prefix lagi. Pertanyaannya tetap
            // tampil di pulau dengan hitung mundur selama Jarvis menunggu.
            app.state::<Assistant>().set_followup();
            app.state::<Ear>().arm_for(FOLLOWUP_SECS);
            p.state = AssistantState::Listening;
            p.partial.clear();
            p.wait_secs = Some(FOLLOWUP_SECS as u8);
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

/// Tentukan balasan: perintah lokal, lalu AI (dengan suara streaming), lalu Wikipedia.
/// Hasil kedua = AI yang menjawab (untuk deteksi pertanyaan balik).
fn decide(
    app: &AppHandle,
    command: &str,
    settings: &crate::settings::Settings,
    on_sentence: &dyn Fn(&str),
    alive: &dyn Fn() -> bool,
) -> (Outcome, bool) {
    if !alive() {
        return (Outcome::default(), false);
    }
    // File yang dijatuhkan ke pulau masih dibahas: perintah ini instruksi untuk file itu.
    if let Some((file, _)) = app.state::<Assistant>().take_file() {
        app.state::<Assistant>().take_followup();
        let out = brain::ask_about_file(app, &file, command, settings, on_sentence, alive);
        return (out, true);
    }
    let pending = app.state::<Assistant>().take_pending();
    let followup = app.state::<Assistant>().take_followup();
    let ai = brain::configured(settings);
    let mut asked_ai = false;
    // Jawaban atas pertanyaan balik AI ("iya", "yang kedua") milik percakapan AI,
    // bukan perintah lokal.
    let mut outcome = if followup && pending.is_none() && ai {
        asked_ai = true;
        brain::ask_streaming(app, command, settings, on_sentence, alive)
    } else {
        hands::handle(command, settings, pending, alive)
    };
    let local_miss = outcome.unknown;
    let prediction = outcome.guess.take();
    let remainder = outcome.remainder.take();
    if alive() && outcome.unknown && ai && !asked_ai {
        log::info!("perintah tidak dikenal lokal, tanya AI");
        asked_ai = true;
        outcome = brain::ask_streaming(app, command, settings, on_sentence, alive);
    } else if let Some(rem) = remainder {
        if alive() && ai && !asked_ai {
            log::info!("perintah beruntun campuran: teruskan sisa ke AI");
            let local_reply = outcome.reply.trim().to_string();
            let local_action = outcome.action.take();
            if !local_reply.is_empty() {
                on_sentence(&local_reply);
            }
            asked_ai = true;
            let ai_out = brain::ask_streaming(app, &rem, settings, on_sentence, alive);
            let join = |a: &str, b: &str| match (a.trim(), b.trim()) {
                ("", y) => y.to_string(),
                (x, "") => x.to_string(),
                (x, y) => format!("{x} {y}"),
            };
            if ai_out.ai_failed && settings.offline_fallback {
                if let Some(answer) = wiki::answer(&rem, &settings.language, true) {
                    outcome.reply = join(&local_reply, &answer);
                    outcome.streamed = local_reply;
                    outcome.action = match local_action {
                        Some(a) => Some(format!("{a} · Wikipedia")),
                        None => Some("Wikipedia".into()),
                    };
                    asked_ai = false;
                } else {
                    outcome.reply = join(&local_reply, &ai_out.reply);
                    outcome.streamed = join(&local_reply, &ai_out.streamed);
                    outcome.action = local_action;
                }
            } else {
                outcome.reply = join(&local_reply, &ai_out.reply);
                outcome.streamed = join(&local_reply, &ai_out.streamed);
                outcome.action = match (local_action, ai_out.action) {
                    (Some(a), Some(b)) => Some(format!("{a} · {b}")),
                    (a, b) => a.or(b),
                };
                outcome.asks = ai_out.asks;
            }
            outcome.ai_failed = false;
            outcome.skip_remember = false;
        } else if alive() && settings.offline_fallback {
            if let Some(answer) = wiki::answer(&rem, &settings.language, false) {
                let local_reply = outcome.reply.trim();
                outcome.reply = if local_reply.is_empty() {
                    answer
                } else {
                    format!("{local_reply} {answer}")
                };
                outcome.action = match outcome.action.take() {
                    Some(a) => Some(format!("{a} · Wikipedia")),
                    None => Some("Wikipedia".into()),
                };
            }
        }
    }
    // Cadangan offline: AI tidak ada atau gagal → pertanyaan dijawab dari Wikipedia.
    let mut via = if asked_ai && !outcome.ai_failed {
        "ai"
    } else {
        "none"
    };
    if alive() && settings.offline_fallback && (outcome.ai_failed || (outcome.unknown && !asked_ai))
    {
        if let Some(answer) = wiki::answer(command, &settings.language, outcome.ai_failed) {
            outcome = Outcome {
                reply: answer,
                action: Some("Wikipedia".into()),
                ..Default::default()
            };
            asked_ai = false;
            via = "wikipedia";
        }
    }
    let logging = alive() && app.state::<SettingsStore>().get().history_enabled;
    if let Some(p) = prediction.as_ref().filter(|_| logging) {
        let via = if p.accepted { "lokal" } else { via };
        guesses::record(command, p, via);
        // Tebakan yang dijalankan tetap muncul di daftar "tidak dikenali aturan",
        // supaya bisa dijadikan aturan atau perintah buatan sendiri.
        if p.accepted {
            misses::record(command, "lokal", outcome.action.clone());
        }
    }
    if local_miss && logging {
        misses::record(command, via, outcome.action.clone());
    }
    log::info!(
        "perintah diproses: aksi={}, sumber={via}",
        outcome.action.is_some()
    );
    (outcome, asked_ai)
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
    let (gen, reply) = begin_say(app, message);
    let app = app.clone();
    std::thread::spawn(move || finish_say(&app, gen, &reply));
}

/// Tampilkan dan ucapkan pesan singkat secara berurutan hingga selesai (atau terpotong sesi baru).
/// Dipakai pemantau alarm agar pengingat yang jatuh berdekatan tidak saling memotong.
pub fn say_blocking(app: &AppHandle, message: &str) {
    let (gen, reply) = begin_say(app, message);
    finish_say(app, gen, &reply);
}

fn begin_say(app: &AppHandle, message: &str) -> (u64, String) {
    let gen = app.state::<Assistant>().next_generation();
    let p = StatePayload {
        state: AssistantState::Speaking,
        reply: message.to_string(),
        reply_shown: message.chars().count(),
        ..Default::default()
    };
    emit(app, &p);
    overlay::show(app);
    (gen, p.reply)
}

fn finish_say(app: &AppHandle, gen: u64, reply: &str) {
    let alive = || app.state::<Assistant>().is_current(gen);
    let settings = app.state::<SettingsStore>().get();
    let spoke = match voice::speak(app, reply, alive) {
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
        finish(app);
    }
}

/// Batalkan sesi berjalan dan kembali siaga.
pub fn cancel(app: &AppHandle) {
    let assistant = app.state::<Assistant>();
    assistant.dictating.store(false, Ordering::SeqCst);
    assistant.next_generation();
    assistant.take_pending();
    assistant.take_followup();
    assistant.clear_file();
    app.state::<Ear>().cancel_dictation();
    app.state::<Ear>().disarm();
    finish(app);
}

/// Tutup overlay hanya kalau Jarvis masih menunggu perintah (bukan sedang menjawab).
pub fn cancel_if_listening(app: &AppHandle) {
    if app.state::<Assistant>().state() == AssistantState::Listening {
        if app.state::<Assistant>().file_waiting() {
            // Tidak ada jawaban untuk "Mau diapain filenya?": ringkas saja.
            file_timeout(app);
            return;
        }
        cancel(app);
    }
}

fn finish(app: &AppHandle) {
    app.state::<Assistant>().clear_file();
    // Sembunyikan dulu (atau kembali ke pemutar mini), baru kosongkan isinya,
    // agar tidak ada kedipan.
    overlay::rest(app);
    emit(app, &StatePayload::default());
}
