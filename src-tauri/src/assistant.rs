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

/// Aksi cepat di kartu Dynamic Island untuk pemulihan error atau perintah tidak dikenal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CardAction {
    OpenMicPrivacy,
    RetryVoice,
    Miss { phrase: String },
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
    /// Tombol pemulihan pada kartu (izin mic, coba lagi, jadikan perintah).
    #[serde(skip)]
    pub card_action: Option<CardAction>,
}

/// Lama menunggu jawaban atas pertanyaan balik atau konfirmasi "ya".
const FOLLOWUP_SECS: u64 = 10;

pub struct Assistant {
    /// Naik setiap ada sesi baru, sehingga tugas berjangka sesi lama berhenti sendiri.
    generation: AtomicU64,
    muted: AtomicBool,
    dictating: AtomicU64,
    current: Mutex<AssistantState>,
    /// Aksi berisiko yang menunggu jawaban "ya" (berlaku 15 detik).
    pending: Mutex<Option<(Intent, Instant)>>,
    /// AI baru saja bertanya balik: jawaban berikutnya langsung diteruskan ke AI.
    followup: Mutex<Option<Instant>>,
}

impl Default for Assistant {
    fn default() -> Self {
        Self {
            generation: AtomicU64::new(0),
            muted: AtomicBool::new(true),
            dictating: AtomicU64::new(0),
            current: Mutex::new(AssistantState::Idle),
            pending: Mutex::new(None),
            followup: Mutex::new(None),
        }
    }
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

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }

    pub fn is_current(&self, gen: u64) -> bool {
        self.generation() == gen
    }

    fn set_pending(&self, intent: Intent) {
        *self.pending.lock().unwrap_or_else(|e| e.into_inner()) = Some((intent, Instant::now()));
    }

    fn set_followup(&self) {
        *self.followup.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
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
        matches!(&*self.pending.lock().unwrap_or_else(|e| e.into_inner()), Some((_, at)) if at.elapsed() < Duration::from_secs(15))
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
        *self.current.lock().unwrap_or_else(|e| e.into_inner())
    }
}

fn emit(app: &AppHandle, payload: &StatePayload) {
    *app.state::<Assistant>()
        .current
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = payload.state;
    let _ = app.emit(STATE_EVENT, payload);
    overlay::state(payload);
    tray::reflect_state(app, payload.state);
}

/// Pintasan global: ucapan berikutnya langsung jadi perintah.
/// Kalau Jarvis sedang berpikir atau bicara, sesi itu langsung dipotong (barge-in):
/// sesi baru membuat `alive()` sesi lama jadi false, jadi suaranya berhenti dalam ~30 ms.
pub fn talk_now(app: &AppHandle) {
    let assistant = app.state::<Assistant>();
    if !app.state::<SettingsStore>().get().jarvis_enabled || assistant.is_muted() {
        return;
    }
    if let Some(dl) = overlay::current_download() {
        if dl.source == overlay::DownloadSource::Setup {
            let lang = app.state::<SettingsStore>().get().ui_language;
            let msg = if dl.phase == overlay::DownloadPhase::Failed {
                crate::i18n::text(&lang, "isl_prep_err").to_string()
            } else {
                let pct = dl.percent.unwrap_or(0).to_string();
                crate::i18n::fill(&lang, "isl_preparing", "{p}", &pct)
            };
            say(app, &msg);
            return;
        }
    }
    crate::alarm::stop_ringing();
    let interrupted = assistant.is_busy();
    app.state::<Ear>().arm();
    listening(app, "");
    if interrupted {
        log::info!("pintasan ditekan saat GogoJarvis sibuk: sesi dipotong");
    }
    voice::chime(app);
}

/// Mulai sesi perintah suara langsung dari interaksi Dynamic Island (mengaktifkan mic bila sedang bisu).
pub fn talk_from_island(app: &AppHandle) {
    if !app.state::<SettingsStore>().get().jarvis_enabled {
        crate::windows::show_settings(app);
        return;
    }
    if app.state::<Assistant>().is_muted() && crate::tray::set_muted(app, false).is_err() {
        return;
    }
    talk_now(app);
}

/// Tampilkan overlay dalam mode mendengar dengan transkrip terbaru.
pub fn listening(app: &AppHandle, heard: &str) {
    overlay::dismiss_voice_invite();
    if heard.is_empty() {
        crate::alarm::stop_ringing();
    }
    let assistant = app.state::<Assistant>();
    assistant.dictating.store(0, Ordering::SeqCst);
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

pub fn begin_dictation(app: &AppHandle) -> u64 {
    let assistant = app.state::<Assistant>();
    let session = assistant.next_generation();
    assistant.dictating.store(session, Ordering::SeqCst);
    session
}

/// Overlay saat pengguna menahan tombol dikte cepat.
pub fn dictating(app: &AppHandle, session: u64) {
    if !app.state::<Assistant>().is_current(session) {
        return;
    }
    emit(
        app,
        &StatePayload {
            state: AssistantState::Listening,
            partial: crate::i18n::text(
                &app.state::<SettingsStore>().get().ui_language,
                "dictate_recording",
            )
            .into(),
            ..Default::default()
        },
    );
    overlay::show(app);
}

/// Overlay saat audio dikte cepat sedang dikirim ke STT / dirapikan.
pub fn dictating_busy(app: &AppHandle, session: u64) {
    let assistant = app.state::<Assistant>();
    if !assistant.is_current(session) || assistant.dictating.load(Ordering::SeqCst) != session {
        return;
    }
    emit(
        app,
        &StatePayload {
            state: AssistantState::Thinking,
            partial: crate::i18n::text(
                &app.state::<SettingsStore>().get().ui_language,
                "dictate_processing",
            )
            .into(),
            ..Default::default()
        },
    );
}

pub fn cancel_dictation_session(app: &AppHandle, session: u64) {
    let assistant = app.state::<Assistant>();
    if assistant
        .generation
        .compare_exchange(
            session,
            session.wrapping_add(1),
            Ordering::SeqCst,
            Ordering::SeqCst,
        )
        .is_ok()
        && assistant
            .dictating
            .compare_exchange(session, 0, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    {
        finish(app);
    }
}

pub fn cancel_if_dictating(app: &AppHandle) {
    let assistant = app.state::<Assistant>();
    let session = assistant.dictating.load(Ordering::SeqCst);
    if session != 0 {
        cancel_dictation_session(app, session);
    }
}

/// Konfirmasi visual singkat bahwa hasil dikte telah ditempel ke kursor aktif (tanpa suara TTS).
pub fn finish_dictation_done(
    app: &AppHandle,
    pasted_text: &str,
    session: u64,
    error: Option<&str>,
) {
    let assistant = app.state::<Assistant>();
    let gen = session.wrapping_add(1);
    if assistant
        .generation
        .compare_exchange(session, gen, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    if assistant
        .dictating
        .compare_exchange(session, 0, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return;
    }
    let preview: String = pasted_text.chars().take(72).collect();
    let reply = error.unwrap_or_else(|| {
        crate::i18n::text(
            &app.state::<SettingsStore>().get().ui_language,
            "dictate_pasted",
        )
    });
    emit(
        app,
        &StatePayload {
            state: AssistantState::Speaking,
            partial: preview,
            reply: reply.into(),
            reply_shown: reply.chars().count(),
            action: Some("Dikte".into()),
            ..Default::default()
        },
    );
    overlay::show(app);
    let display_for = if error.is_some() { 8000 } else { 900 };
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(display_for));
        if app.state::<Assistant>().is_current(gen) {
            finish(&app);
        }
    });
}

/// Perintah lengkap sudah terdengar: jalankan, tampilkan balasan, lalu ucapkan dengan Piper.
pub fn command(app: &AppHandle, heard: &str, command: &str, session: u64) {
    let assistant = app.state::<Assistant>();
    assistant.dictating.store(0, Ordering::SeqCst);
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
        move |app, settings, on_sentence, alive| {
            decide(app, &command, settings, on_sentence, alive)
        },
    );
}

/// Kirim isi berkas dari Drop Shelf ke Jarvis AI untuk dirangkum, atau buka aman bila biner.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn ask_about_shelf_file(app: &AppHandle, path: std::path::PathBuf, name: String) {
    let settings = app.state::<SettingsStore>().get();
    let extracted = crate::shelf::extract_text_preview(&path);
    match extracted {
        Ok(Some(preview)) if settings.jarvis_enabled && brain::configured(&settings) => {
            let assistant = app.state::<Assistant>();
            assistant.dictating.store(0, Ordering::SeqCst);
            let gen = assistant.next_generation();
            let prompt = if settings.language == "en" {
                format!(
                    "Summarize the key points of the file \"{name}\" concisely in English:\n\n{preview}"
                )
            } else {
                format!(
                    "Ringkas poin utama isi berkas \"{name}\" secara singkat dan jelas dalam Bahasa Indonesia:\n\n{preview}"
                )
            };
            spawn_response(
                app,
                format!("Drop Shelf: {name}"),
                gen,
                move |app, settings, on_sentence, alive| {
                    let mut out = brain::ask_streaming(app, &prompt, settings, on_sentence, alive);
                    out.action = Some(format!("Drop Shelf · {name}"));
                    out.skip_remember = true;
                    (out, false)
                },
            );
        }
        Ok(_) if crate::shelf::can_safe_open(&path) => {
            if let Some(s) = path.to_str() {
                if let Err(e) = crate::hands::system::shell_open(s) {
                    say(app, &e);
                }
            }
        }
        Ok(_) => {
            say(
                app,
                &format!("Berkas \"{name}\" butuh API key AI di Pengaturan untuk dirangkum."),
            );
        }
        Err(msg) => say(app, &msg),
    }
}

fn spawn_response<F>(app: &AppHandle, heard: String, gen: u64, work: F)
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
            assistant.is_current(gen) && !assistant.is_muted()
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
            p.card_action = outcome
                .miss_phrase
                .clone()
                .map(|phrase| CardAction::Miss { phrase });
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
        if asked_ai
            && !outcome.ai_failed
            && !outcome.unknown
            && p.card_action.is_none()
            && (outcome.asks || brain::asks_back(&p.reply))
        {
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

        let wait = if p.card_action.is_some() {
            Duration::from_secs(8.max(u64::from(settings.hide_after_secs)))
        } else {
            linger(spoke, settings.hide_after_secs)
        };
        let until = Instant::now() + wait;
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
    if outcome.unknown || (local_miss && outcome.ai_failed && via != "wikipedia") {
        asked_ai = false;
        if let Some(hint) = miss_guess_hint(settings, prediction.as_ref()) {
            if !outcome.reply.trim().is_empty() {
                outcome.reply.push(' ');
            }
            outcome.reply.push_str(&hint);
        }
        let phrase = command.trim().to_string();
        if !phrase.is_empty() {
            outcome.miss_phrase = Some(phrase);
        }
        outcome.guess = prediction;
    }
    log::info!(
        "perintah diproses: aksi={}, sumber={via}",
        outcome.action.is_some()
    );
    (outcome, asked_ai)
}

fn miss_guess_hint(
    settings: &crate::settings::Settings,
    prediction: Option<&hands::Prediction>,
) -> Option<String> {
    let p = prediction?;
    if p.label == "none" || p.confidence < 0.35 {
        return None;
    }
    let key = format!("guess_skill_{}", p.label);
    let label = crate::i18n::text(&settings.ui_language, &key);
    if label == key {
        return None;
    }
    Some(
        crate::i18n::text(&settings.ui_language, "card_miss_did_you_mean")
            .replace("{guess}", label),
    )
}

/// Tampilkan kartu error mikrofon satu kali per gangguan dengan pintasan Privasi Mikrofon Windows.
pub fn show_mic_error(app: &AppHandle, perm_denied: bool) {
    let assistant = app.state::<Assistant>();
    if assistant.is_muted() {
        return;
    }
    let gen = assistant.next_generation();
    let s = app.state::<SettingsStore>().get();
    let key = if perm_denied {
        "card_mic_permission_denied"
    } else {
        "card_mic_lost"
    };
    let reply = crate::i18n::text(&s.ui_language, key).to_string();
    emit(
        app,
        &StatePayload {
            state: AssistantState::Speaking,
            reply_shown: reply.chars().count(),
            reply,
            card_action: Some(CardAction::OpenMicPrivacy),
            ..Default::default()
        },
    );
    overlay::show(app);
    let secs = 9u64.max(u64::from(s.hide_after_secs));
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(secs));
        if app.state::<Assistant>().is_current(gen) {
            finish(&app);
        }
    });
}

/// Tampilkan umpan balik singkat pada kartu saat ucapan terlalu pelan atau kosong.
pub fn not_heard(app: &AppHandle) {
    let assistant = app.state::<Assistant>();
    if assistant.is_muted() {
        return;
    }
    let gen = assistant.next_generation();
    let s = app.state::<SettingsStore>().get();
    let reply = crate::i18n::text(&s.ui_language, "card_not_heard").to_string();
    emit(
        app,
        &StatePayload {
            state: AssistantState::Speaking,
            reply_shown: reply.chars().count(),
            reply,
            card_action: Some(CardAction::RetryVoice),
            ..Default::default()
        },
    );
    overlay::show(app);
    let secs = 6u64.max(u64::from(s.hide_after_secs));
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(secs));
        if app.state::<Assistant>().is_current(gen) {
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
    let (gen, reply) = begin_say(app, message);
    let app = app.clone();
    std::thread::spawn(move || finish_say(&app, gen, &reply));
}

fn begin_say(app: &AppHandle, message: &str) -> (u64, String) {
    let gen = app.state::<Assistant>().next_generation();
    (gen, show_speech(app, message))
}

pub fn say_if_idle(app: &AppHandle, message: &str, generation: u64) -> bool {
    let assistant = app.state::<Assistant>();
    let next = generation.wrapping_add(1);
    if assistant.is_busy()
        || assistant.is_muted()
        || assistant
            .generation
            .compare_exchange(generation, next, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
    {
        return false;
    }
    let reply = show_speech(app, message);
    let app = app.clone();
    std::thread::spawn(move || finish_say(&app, next, &reply));
    true
}

/// Tampilkan pesan hanya bila asisten benar-benar siaga (tidak memotong respons atau konfirmasi aktif).
pub fn say_if_completely_idle(app: &AppHandle, message: &str) -> bool {
    let assistant = app.state::<Assistant>();
    if assistant.has_pending() {
        return false;
    }
    let gen = assistant.generation();
    say_if_idle(app, message, gen)
}

fn show_speech(app: &AppHandle, message: &str) -> String {
    let p = StatePayload {
        state: AssistantState::Speaking,
        reply: message.to_string(),
        reply_shown: message.chars().count(),
        ..Default::default()
    };
    emit(app, &p);
    overlay::show(app);
    p.reply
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
    assistant.dictating.store(0, Ordering::SeqCst);
    assistant.next_generation();
    assistant.take_pending();
    assistant.take_followup();
    app.state::<Ear>().cancel_dictation();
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
    // Sembunyikan dulu (atau kembali ke pemutar mini), baru kosongkan isinya,
    // agar tidak ada kedipan.
    overlay::rest(app);
    emit(app, &StatePayload::default());
}
