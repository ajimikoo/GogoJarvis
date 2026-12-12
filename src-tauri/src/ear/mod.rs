//! "Telinga" Jarvis: mikrofon → resample 16 kHz → wake word → VAD → pengenalan suara.
//!
//! Berjalan di thread sendiri. Yang berjalan terus hanya openWakeWord (ringan).
//! Setelah prefix terdengar atau Ctrl+Space ditekan, potongan perintah dikirim ke
//! Groq (mode cloud, bawaan) atau ditranskrip Whisper lokal (mode offline).
//!
//! Selagi Jarvis bicara, mikrofon dibersihkan dari suaranya sendiri oleh peredam gema
//! (`aec`) sehingga wake word tetap bisa memotongnya (barge-in suara).

pub mod aec;
pub mod capture;
pub mod cloud;
pub mod models;
pub mod prefix;
pub mod resample;
pub mod silero;
pub mod transcriber;
pub mod vad;
pub mod wake;

use serde::Serialize;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

use crate::assistant::{self, Assistant};
use crate::settings::{Acceleration, SettingsStore};
use aec::Aec;
use resample::Resampler;
use silero::Silero;
use transcriber::Transcriber;
use vad::{Vad, VadEvent};
use wake::WakeWord;

pub const STATUS_EVENT: &str = "ear://status";
pub const LEVEL_EVENT: &str = "ear://level";
/// Transkrip terakhir, ditampilkan di tab Prefix suara.
pub const HEARD_EVENT: &str = "ear://heard";

#[derive(Debug, Clone, Serialize)]
struct Heard {
    text: String,
    for_jarvis: bool,
}

/// Diam selama ini menandakan perintah selesai diucapkan.
const END_SILENCE_MS: u32 = 950;
/// Jeda antar transkrip parsial selama pengguna bicara.
const PARTIAL_EVERY: Duration = Duration::from_millis(700);
/// Setelah Ctrl+Space atau prefix tanpa perintah, tunggu perintah selama ini.
pub const ARM_SECS: u64 = 7;
/// Tidak ada audio sama sekali selama ini = stream mikrofon mati diam-diam.
const MIC_SILENT_LIMIT: Duration = Duration::from_secs(5);
/// Grace window pasca-sleep atau swap perangkat audio untuk reopen tenang sebelum melapor gagal.
const REOPEN_GRACE_WINDOW: Duration = Duration::from_secs(5);
const REOPEN_RETRY_INTERVAL: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReopenDecision {
    RetryQuietly(Duration),
    ReportFailure(Duration),
}

#[derive(Debug, Default)]
struct ReopenGrace {
    deadline: Option<Instant>,
    error_notified: bool,
}

impl ReopenGrace {
    fn start(&mut self, now: Instant) {
        if self.deadline.is_none() {
            self.deadline = Some(now + REOPEN_GRACE_WINDOW);
        }
    }

    fn clear(&mut self) {
        self.deadline = None;
    }

    fn on_audio_received(&mut self) {
        self.clear();
        self.error_notified = false;
    }

    fn on_open_error(&mut self, now: Instant, err: &str) -> ReopenDecision {
        if is_mic_permission_error(err) {
            self.clear();
            return ReopenDecision::ReportFailure(Duration::from_secs(5));
        }
        if let Some(until) = self.deadline {
            if now < until {
                let remaining = until.saturating_duration_since(now);
                return ReopenDecision::RetryQuietly(
                    REOPEN_RETRY_INTERVAL
                        .min(remaining)
                        .max(Duration::from_millis(100)),
                );
            }
        }
        self.clear();
        ReopenDecision::ReportFailure(Duration::from_secs(5))
    }

    fn on_stream_lost(&mut self, now: Instant, received_audio: bool) -> ReopenDecision {
        if self.deadline.is_some() && !received_audio {
            // Stream yang baru dibuka ulang tetap bisu tanpa pernah mengirim audio -> gagal.
            self.clear();
            return ReopenDecision::ReportFailure(Duration::from_secs(1));
        }
        self.start(now);
        ReopenDecision::RetryQuietly(Duration::ZERO)
    }
}

pub fn is_mic_permission_denied(ear: &Ear) -> bool {
    let st = ear.status();
    !st.ok && is_mic_permission_error(&st.message)
}

fn is_mic_permission_error(err: &str) -> bool {
    let lower = err.to_ascii_lowercase();
    lower.contains("0x80070005")
        || lower.contains("e_accessdenied")
        || lower.contains("access is denied")
        || lower.contains("permission")
        || lower.contains("izin")
}

#[derive(Debug, Clone, Serialize, Default, PartialEq, Eq)]
pub struct EarStatus {
    pub ok: bool,
    pub message: String,
    pub mic: Option<String>,
    pub gpu: bool,
    /// True kalau prefix dideteksi model wake word (hemat CPU).
    pub wake_word: bool,
}

#[derive(Default)]
struct ArmState {
    /// Naik setiap kali Jarvis dibangunkan (wake word, pintasan, atau pertanyaan balik)
    /// agar buffer VAD sebelum bangun langsung dikosongkan.
    seq: u64,
    /// Waktu aktivasi terakhir: sampel mikrofon yang direkam sebelum waktu ini dibuang.
    armed_at: Option<Instant>,
    /// Ucapan berikutnya langsung dianggap perintah sampai waktu ini.
    armed_until: Option<Instant>,
}

#[derive(Default)]
struct DictateState {
    session: u64,
    active: bool,
    started_at: Option<Instant>,
    finish: bool,
    cancel: bool,
}

#[derive(Default)]
pub struct Ear {
    generation: AtomicU64,
    arm: Mutex<ArmState>,
    dictate: Mutex<DictateState>,
    status: Mutex<EarStatus>,
    /// Model Whisper lokal dilepas setelah lama menganggur untuk menghemat RAM.
    whisper_idle: AtomicBool,
}

impl Ear {
    /// Bangun ulang mikrofon dan model (mis. setelah pengaturan berubah).
    pub fn restart(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    pub fn arm(&self) {
        self.arm_for(ARM_SECS);
    }

    /// Seperti `arm`, dengan masa tunggu sendiri (mis. menunggu jawaban pertanyaan balik).
    pub fn arm_for(&self, secs: u64) {
        self.wake_whisper();
        let now = Instant::now();
        let mut st = self.arm.lock().unwrap_or_else(|e| e.into_inner());
        st.seq = st.seq.wrapping_add(1);
        st.armed_at = Some(now);
        st.armed_until = Some(now + Duration::from_secs(secs));
    }

    pub fn disarm(&self) {
        self.arm
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .armed_until = None;
    }

    pub fn is_armed(&self) -> bool {
        matches!(self.arm.lock().unwrap_or_else(|e| e.into_inner()).armed_until, Some(t) if t > Instant::now())
    }

    /// Ambil snapshot konsisten `(seq, cutoff)` saat aktivasi masih berlangsung.
    fn arm_snapshot(&self) -> (u64, Option<Instant>) {
        let st = self.arm.lock().unwrap_or_else(|e| e.into_inner());
        let active = matches!(st.armed_until, Some(t) if t > Instant::now());
        (st.seq, if active { st.armed_at } else { None })
    }

    /// True sekali saat masa tunggu habis tanpa perintah.
    fn arm_expired(&self) -> bool {
        let mut st = self.arm.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(st.armed_until, Some(t) if t <= Instant::now()) {
            st.armed_until = None;
            return true;
        }
        false
    }

    pub fn status(&self) -> EarStatus {
        self.status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn whisper_idle(&self) -> bool {
        self.whisper_idle.load(Ordering::Relaxed)
    }

    fn mark_whisper_idle(&self) {
        self.whisper_idle.store(true, Ordering::Relaxed);
    }

    fn wake_whisper(&self) {
        self.whisper_idle.store(false, Ordering::Relaxed);
    }

    pub fn start_dictation(&self, app: &AppHandle) -> bool {
        let mut st = self.dictate.lock().unwrap_or_else(|e| e.into_inner());
        if st.active {
            return false;
        }
        let session = assistant::begin_dictation(app);
        st.session = session;
        st.active = true;
        st.started_at = Some(Instant::now());
        st.finish = false;
        st.cancel = false;
        drop(st);
        self.wake_whisper();
        self.disarm();
        assistant::dictating(app, session);
        true
    }

    pub fn finish_dictation(&self) {
        let mut st = self.dictate.lock().unwrap_or_else(|e| e.into_inner());
        if st.active {
            st.finish = true;
        }
    }

    pub fn cancel_dictation(&self) {
        let mut st = self.dictate.lock().unwrap_or_else(|e| e.into_inner());
        if st.active || st.finish {
            st.active = false;
            st.finish = false;
            st.cancel = true;
            st.started_at = None;
        }
    }

    fn take_dictate_action(&self) -> (bool, Option<Instant>, bool, bool, u64) {
        let mut st = self.dictate.lock().unwrap_or_else(|e| e.into_inner());
        let cancel = std::mem::take(&mut st.cancel);
        let finish = std::mem::take(&mut st.finish);
        if finish {
            st.active = false;
            st.started_at = None;
        }
        (st.active, st.started_at, finish, cancel, st.session)
    }
}

fn chunk_level(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let rms = (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt();
    let db = 20.0 * rms.max(1e-6).log10();
    ((db + 60.0) / 60.0).clamp(0.0, 1.0)
}

fn dictation_current(app: &AppHandle, session: u64) -> bool {
    let assistant = app.state::<Assistant>();
    let settings = app.state::<SettingsStore>().get();
    assistant.is_current(session)
        && !assistant.is_muted()
        && settings.jarvis_enabled
        && settings.dictation_enabled
}

fn deliver_dictation(app: AppHandle, text: String, s: crate::settings::Settings, session: u64) {
    if !dictation_current(&app, session) {
        return;
    }
    let text = text.trim().to_string();
    if text.is_empty() {
        assistant::cancel_dictation_session(&app, session);
        return;
    }
    // Hormati opt-out seketika tanpa menambah izin atau provider baru ke proses berjalan.
    let live = app.state::<SettingsStore>().get();
    let final_text =
        if s.dictation_cleanup && live.dictation_cleanup && live.ai_provider == s.ai_provider {
            let mut cleanup_s = s;
            cleanup_s.stt_glossary_contacts &= live.stt_glossary_contacts;
            if live.stt_glossary != cleanup_s.stt_glossary {
                let live_terms: Vec<String> = live
                    .stt_glossary
                    .split([',', ';', '\r', '\n'])
                    .map(|t| t.trim().to_lowercase())
                    .filter(|t| !t.is_empty())
                    .collect();
                cleanup_s.stt_glossary = cleanup_s
                    .stt_glossary
                    .split([',', ';', '\r', '\n'])
                    .map(str::trim)
                    .filter(|t| !t.is_empty() && live_terms.contains(&t.to_lowercase()))
                    .collect::<Vec<_>>()
                    .join(", ");
            }
            crate::brain::clean_dictation(&text, &cleanup_s).unwrap_or(text)
        } else {
            text
        };
    if !dictation_current(&app, session) {
        return;
    }
    let result =
        crate::context::paste_and_restore(&final_text, || dictation_current(&app, session));
    if !dictation_current(&app, session) {
        return;
    }
    match result {
        Ok(true) => assistant::finish_dictation_done(&app, &final_text, session, None),
        Ok(false) => assistant::cancel_dictation_session(&app, session),
        Err(e) => {
            log::warn!("tempel dikte: {e}");
            assistant::finish_dictation_done(&app, &final_text, session, Some(&e));
        }
    }
}

/// Buang sampel yang direkam sebelum aktivasi (`cut`).
/// Mengembalikan `None` bila seluruh buffer direkam sebelum aktivasi.
fn trim_pre_activation(
    captured_at: Instant,
    mut chunk: Vec<f32>,
    rate: u32,
    cut: Instant,
) -> Option<Vec<f32>> {
    if captured_at >= cut {
        return Some(chunk);
    }
    let elapsed = cut.duration_since(captured_at);
    let skip = (elapsed.as_secs_f64() * rate as f64).ceil() as usize;
    if skip >= chunk.len() {
        return None;
    }
    chunk.drain(..skip);
    Some(chunk)
}

pub fn start(app: AppHandle) {
    std::thread::Builder::new()
        .name("jarvis-ear".into())
        .spawn(move || run(app))
        .expect("thread telinga gagal dibuat");
}

fn set_status(
    app: &AppHandle,
    ok: bool,
    message: impl Into<String>,
    mic: Option<String>,
    gpu: bool,
) {
    set_status_full(app, ok, message, mic, gpu, false);
}

fn set_status_full(
    app: &AppHandle,
    ok: bool,
    message: impl Into<String>,
    mic: Option<String>,
    gpu: bool,
    wake_word: bool,
) {
    let status = EarStatus {
        ok,
        message: message.into(),
        mic,
        gpu,
        wake_word,
    };
    let changed = {
        let ear = app.state::<Ear>();
        let mut guard = ear.status.lock().unwrap_or_else(|e| e.into_inner());
        let changed = *guard != status;
        *guard = status.clone();
        changed
    };
    if changed {
        if ok {
            log::info!("telinga: {}", status.message);
        } else {
            log::warn!("telinga: {}", status.message);
        }
        let _ = app.emit(STATUS_EVENT, status);
    }
}

/// Tunggu sampai `restart()` dipanggil, sambil tetap mengecek berkala.
fn wait_restart(app: &AppHandle, gen: u64, max: Duration) {
    let until = Instant::now() + max;
    while app.state::<Ear>().generation.load(Ordering::SeqCst) == gen && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn run(app: AppHandle) {
    loop {
        let ear = app.state::<Ear>();
        let gen = ear.generation.load(Ordering::SeqCst);
        let s = app.state::<SettingsStore>().get();

        // 1. Pengenalan suara: cloud (Groq/Gemini) tanpa model di RAM, atau Whisper lokal.
        let stt = cloud::engine(&s.stt);
        log::info!("pengenalan suara: {stt:?} (pilihan “{}”)", s.stt);
        let (mut whisper, gpu) = if stt != cloud::Engine::Local || ear.whisper_idle() {
            (None, false)
        } else {
            match load_whisper(&app, &s) {
                Ok((t, gpu)) => (Some(t), gpu),
                Err(_) if s.stt == "auto" => {
                    ear.mark_whisper_idle();
                    (None, false)
                }
                Err(e) => {
                    set_status(&app, false, e, None, false);
                    wait_restart(&app, gen, Duration::from_secs(3600));
                    continue;
                }
            }
        };

        // 2. Wake word: satu-satunya pendeteksi prefix. Whisper hanya menyala setelah
        //    prefix terdengar (atau Ctrl+Space), jadi CPU tetap ringan saat diam atau ada obrolan.
        let threshold = wake::threshold_for(s.sensitivity);
        let v2_path = models::path(&app, models::HEY_JARVIS_V2);
        let want_v2 = s.wake_v2 && models::wake_key(&s.prefix) == models::HEY_JARVIS;
        let mut wake = None;
        if want_v2 {
            if v2_path.exists() {
                match WakeWord::load_v2(&v2_path, threshold) {
                    Ok(w) => {
                        log::info!("wake word: Hey Jarvis v2 (BETA)");
                        wake = Some(w);
                    }
                    Err(e) => log::warn!("wake word v2: {e}; memakai model standar"),
                }
            } else {
                log::info!("wake word v2 belum diunduh; memakai model standar");
            }
        }
        if wake.is_none() {
            let wake_path = models::path(&app, &models::wake_key(&s.prefix));
            wake = if wake_path.exists() {
                match WakeWord::load(
                    &models::path(&app, models::OWW_MEL.key),
                    &models::path(&app, models::OWW_EMBED.key),
                    &wake_path,
                    threshold,
                ) {
                    Ok(w) => Some(w),
                    Err(e) => {
                        log::warn!("wake word: {e}");
                        None
                    }
                }
            } else {
                None
            };
        }

        // 3. Silero VAD: memisahkan ucapan dari derau (kipas, keyboard, musik).
        //    Kalau modelnya belum diunduh, VAD energi yang dipakai.
        let silero_path = models::path(&app, models::SILERO.key);
        let silero = if silero_path.exists() {
            match Silero::load(&silero_path) {
                Ok(m) => {
                    log::info!("deteksi suara: Silero VAD");
                    Some(m)
                }
                Err(e) => {
                    log::warn!("{e}; memakai VAD energi");
                    None
                }
            }
        } else {
            log::info!("deteksi suara: VAD energi (model Silero belum diunduh)");
            None
        };

        // 4. Mikrofon. Kalau mikrofon dicabut atau mikrofon default Windows berganti,
        //    hanya mikrofonnya yang dibuka ulang; model tetap di memori.
        let mut grace = ReopenGrace::default();
        while ear.generation.load(Ordering::SeqCst) == gen {
            // Saat Jarvis nonaktif atau dibisukan, stream mikrofon ditutup supaya Windows tidak
            // menampilkan "Microphone used by Jarvis" dan CPU 0%.
            let jarvis_on = app.state::<SettingsStore>().snapshot().jarvis_enabled;
            let muted = app.state::<Assistant>().is_muted();
            if !jarvis_on || muted {
                grace.clear();
                let msg = if !jarvis_on {
                    crate::i18n::text(&s.ui_language, "ear_disabled")
                } else {
                    crate::i18n::text(&s.ui_language, "ear_muted")
                };
                set_status_full(&app, true, msg, None, gpu, wake.is_some());
                while (!app.state::<SettingsStore>().snapshot().jarvis_enabled
                    || app.state::<Assistant>().is_muted())
                    && ear.generation.load(Ordering::SeqCst) == gen
                {
                    std::thread::sleep(Duration::from_millis(200));
                }
                continue;
            }
            listen(
                &app,
                gen,
                &s,
                &mut whisper,
                &mut wake,
                silero.as_ref(),
                gpu,
                &mut grace,
            );
        }
    }
}

/// Buka mikrofon lalu dengarkan sampai pengaturan berubah atau mikrofonnya hilang.
#[allow(clippy::too_many_arguments)]
fn listen(
    app: &AppHandle,
    gen: u64,
    s: &crate::settings::Settings,
    whisper: &mut Option<Transcriber>,
    wake: &mut Option<WakeWord>,
    silero: Option<&Silero>,
    gpu: bool,
    grace: &mut ReopenGrace,
) {
    let ear = app.state::<Ear>();
    let stt = cloud::engine(&s.stt);
    let (tx, rx) = mpsc::channel::<(Instant, Vec<f32>)>();
    let mut wanted_present = s.mic_device.as_deref().is_some_and(capture::has_device);
    let mic = match capture::open(s.mic_device.as_deref(), tx) {
        Ok(m) => m,
        Err(e) => {
            ear.disarm();
            assistant::cancel_if_listening(app);
            match grace.on_open_error(Instant::now(), &e) {
                ReopenDecision::RetryQuietly(delay) => {
                    log::debug!("telinga: menunggu mikrofon siap setelah wake/swap ({e})");
                    wait_restart(app, gen, delay);
                }
                ReopenDecision::ReportFailure(delay) => {
                    let perm_denied = is_mic_permission_error(&e);
                    set_status(app, false, e, None, gpu);
                    if !grace.error_notified {
                        grace.error_notified = true;
                        assistant::show_mic_error(app, perm_denied);
                    }
                    // Coba lagi berkala, siapa tahu mikrofon baru dicolok.
                    wait_restart(app, gen, delay);
                }
            }
            return;
        }
    };
    let mut last_preferred = mic.preferred_id.clone();
    let message = if wake.is_some() {
        let mode = match stt {
            _ if whisper.is_some() => crate::i18n::tr("ear_mode_local"),
            cloud::Engine::Groq if crate::brain::has_api_key("groq") => {
                crate::i18n::tr("ear_mode_groq")
            }
            cloud::Engine::Gemini if crate::brain::has_api_key("gemini") => {
                crate::i18n::tr("ear_mode_gemini")
            }
            cloud::Engine::Gemini => crate::i18n::tr("ear_mode_need_gemini"),
            cloud::Engine::Groq => crate::i18n::tr("ear_mode_need_groq"),
            cloud::Engine::Local => crate::i18n::tr("ear_mode_need_setup"),
        };
        crate::i18n::trf("ear_listening", &[("prefix", &s.prefix), ("mode", &mode)])
    } else {
        crate::i18n::trf("ear_wake_missing", &[("prefix", &s.prefix)])
    };
    set_status_full(
        app,
        true,
        message,
        Some(mic.name.clone()),
        gpu,
        wake.is_some(),
    );

    // 5. Loop pendengaran
    let mut resampler = Resampler::new(mic.rate);
    let mut vad = Vad::new(s.sensitivity, END_SILENCE_MS, silero.map(Silero::fresh));
    // Overlay sedang menampilkan ucapan ini.
    let mut showing = false;
    // Ucapan yang sedang berlangsung dimulai (atau sempat berjalan) saat Jarvis sudah
    // dipanggil. Dipakai saat ucapan selesai, jadi kalimat panjang yang melewati batas
    // tunggu 7 detik tidak dibuang.
    let mut segment_armed = false;
    let (mut last_arm_seq, mut min_chunk_at) = ear.arm_snapshot();
    let mut last_partial = Instant::now();
    let mut last_level = Instant::now();
    let mut last_chunk = Instant::now();
    let mut received_audio = false;
    let mut last_device_check = Instant::now();
    let retry_at = Instant::now() + Duration::from_secs(30);
    // Ringkasan berkala di log: membantu membedakan mikrofon terlalu pelan,
    // tidak ada ucapan, atau Whisper yang salah dengar.
    let mut window_start = Instant::now();
    let mut peak = 0f32;
    let mut segments = 0u32;
    // Peredam gema: hanya ada selama Jarvis bicara.
    let mut echo: Option<EchoState> = None;
    let mut dictate_buf: Vec<f32> = Vec::new();
    let mut dictate_cut: Option<Instant> = None;
    let mut vad_events = Vec::new();
    let mut previous_dictation = None;
    let mut last_whisper_use = Instant::now();
    const MAX_DICTATE_SAMPLES: usize = 16_000 * 60;
    const WHISPER_IDLE: Duration = Duration::from_secs(600);
    // Ambang ketat hanya untuk selama Jarvis bicara. `listen` bisa berhenti di tengah
    // bicara (mis. dibisukan), jadi selalu mulai dari ambang normal.
    if let Some(w) = wake.as_mut() {
        w.set_strict(false);
    }

    while ear.generation.load(Ordering::SeqCst) == gen {
        // Model lokal yang tadi dilepas karena menganggur dipanggil lagi: muat di sini
        // supaya stream mikrofon tetap terbuka dan audio yang datang tidak hilang.
        if whisper.is_none() && stt == cloud::Engine::Local && !ear.whisper_idle() {
            match load_whisper(app, s) {
                Ok((t, _)) => *whisper = Some(t),
                Err(_) => ear.mark_whisper_idle(),
            }
        }
        // Dibisukan atau Jarvis dimatikan: kembali ke `run`, yang menutup mikrofon.
        if !app.state::<SettingsStore>().snapshot().jarvis_enabled
            || app.state::<Assistant>().is_muted()
        {
            grace.clear();
            ear.cancel_dictation();
            assistant::cancel_if_dictating(app);
            assistant::cancel_if_listening(app);
            return;
        }
        let (dict_active, dict_started, dict_finish, dict_cancel, session) =
            ear.take_dictate_action();
        if dict_active || ear.is_armed() || vad.in_speech() {
            last_whisper_use = Instant::now();
        } else if whisper.is_some() && last_whisper_use.elapsed() >= WHISPER_IDLE {
            // Lepas model Whisper lokal setelah 10 menit tanpa aktivitas agar RAM kembali.
            // Dimuat lagi otomatis saat wake word atau Ctrl+Space berikutnya.
            *whisper = None;
            ear.mark_whisper_idle();
            log::info!("Whisper lokal dilepas setelah menganggur untuk menghemat RAM");
            return;
        }
        if previous_dictation != Some(session) {
            dictate_buf.clear();
            dictate_cut = None;
            previous_dictation = Some(session);
        }
        if dict_cancel {
            dictate_buf.clear();
            dictate_cut = None;
            assistant::cancel_dictation_session(app, session);
        } else if dict_finish || (dict_active && dictate_buf.len() >= MAX_DICTATE_SAMPLES) {
            if dict_active {
                // Hentikan rekaman batas 60 detik dan proses hasilnya tanpa membatalkan UI.
                let mut st = ear.dictate.lock().unwrap_or_else(|e| e.into_inner());
                if st.session != session {
                    continue;
                }
                st.active = false;
                st.finish = false;
                st.started_at = None;
            }
            let seg = std::mem::take(&mut dictate_buf);
            dictate_cut = None;
            if seg.is_empty() || too_faint(&seg) {
                assistant::cancel_dictation_session(app, session);
            } else if dictation_current(app, session) {
                assistant::dictating_busy(app, session);
                let settings = app.state::<SettingsStore>().get();
                let normalized = resample::normalize_speech(&seg);
                let app_clone = app.clone();
                if let Some(w) = whisper.as_mut() {
                    let text = run_whisper(w, &normalized, &settings);
                    std::thread::spawn(move || {
                        deliver_dictation(app_clone, text, settings, session)
                    });
                } else {
                    std::thread::spawn(move || {
                        match cloud::transcribe(stt, &normalized, &settings) {
                            Ok(text) => deliver_dictation(app_clone, text, settings, session),
                            Err(err) => {
                                if !dictation_current(&app_clone, session) {
                                    return;
                                }
                                log::warn!("dikte cepat cloud: {err}");
                                assistant::finish_dictation_done(
                                    &app_clone,
                                    "",
                                    session,
                                    Some(&err),
                                );
                            }
                        }
                    });
                }
            }
        } else if dict_active && dictate_cut.is_none() {
            dictate_cut = dict_started;
            vad.reset();
            showing = false;
            segment_armed = false;
        }
        // Mikrofon dicabut / headset Bluetooth putus / wake dari sleep: stream mati atau hening.
        if mic.failed() || last_chunk.elapsed() >= MIC_SILENT_LIMIT {
            ear.disarm();
            ear.cancel_dictation();
            assistant::cancel_if_dictating(app);
            assistant::cancel_if_listening(app);
            match grace.on_stream_lost(Instant::now(), received_audio) {
                ReopenDecision::RetryQuietly(delay) => {
                    log::info!(
                        "telinga: stream mikrofon terhenti (failed={}, silent={}ms), mencoba buka ulang dengan tenang",
                        mic.failed(),
                        last_chunk.elapsed().as_millis()
                    );
                    if !delay.is_zero() {
                        wait_restart(app, gen, delay);
                    }
                }
                ReopenDecision::ReportFailure(delay) => {
                    set_status(
                        app,
                        false,
                        crate::i18n::text(&s.ui_language, "ear_disconnected"),
                        None,
                        gpu,
                    );
                    wait_restart(app, gen, delay);
                }
            }
            return;
        }
        // Deteksi headset baru disambungkan/dicabut atau mikrofon pilihan tersambung kembali
        // (hanya saat tidak sedang di tengah ucapan agar perintah tidak terpotong).
        if !dict_active && !vad.in_speech() && last_device_check.elapsed() >= Duration::from_secs(3)
        {
            last_device_check = Instant::now();
            let retry_due = Instant::now() >= retry_at;
            if let Some(wanted) = s.mic_device.as_deref() {
                let now_present = capture::has_device(wanted);
                let reappeared = now_present && !wanted_present;
                wanted_present = now_present;
                if mic.id.as_deref() != Some(wanted) && now_present && (reappeared || retry_due) {
                    log::info!("mikrofon pilihan tersambung kembali, membuka ulang");
                    grace.start(Instant::now());
                    return;
                }
            } else {
                let now = capture::preferred_id();
                let changed = now != last_preferred;
                last_preferred = now.clone();
                if now != mic.id && (changed || retry_due) {
                    log::info!("perangkat mikrofon berubah, membuka ulang");
                    grace.start(Instant::now());
                    return;
                }
            }
        }
        // Cek masa tunggu di setiap iterasi (bukan hanya saat recv_timeout),
        // karena mikrofon mengirim potongan audio terus-menerus tiap ~10–20 ms.
        if !vad.in_speech() && ear.arm_expired() {
            showing = false;
            segment_armed = false;
            assistant::cancel_if_listening(app);
        }
        let (chunk_at, raw_chunk) = match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(c) => {
                if !received_audio {
                    received_audio = true;
                    grace.on_audio_received();
                }
                last_chunk = Instant::now();
                c
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                ear.disarm();
                ear.cancel_dictation();
                assistant::cancel_if_dictating(app);
                assistant::cancel_if_listening(app);
                match grace.on_stream_lost(Instant::now(), received_audio) {
                    ReopenDecision::RetryQuietly(delay) => {
                        log::info!(
                            "telinga: saluran mikrofon terputus, mencoba buka ulang dengan tenang"
                        );
                        if !delay.is_zero() {
                            wait_restart(app, gen, delay);
                        }
                    }
                    ReopenDecision::ReportFailure(delay) => {
                        set_status(
                            app,
                            false,
                            crate::i18n::text(&s.ui_language, "ear_disconnected"),
                            None,
                            gpu,
                        );
                        if !grace.error_notified {
                            grace.error_notified = true;
                            assistant::show_mic_error(app, false);
                        }
                        wait_restart(app, gen, delay);
                    }
                }
                return;
            }
        };
        // Jika Jarvis baru saja dibangunkan (Ctrl+Space, wake word, pertanyaan balik, atau dikte),
        // cek ulang tepat setelah chunk diterima agar sampel sebelum aktivasi selalu dibuang.
        let (cur_arm_seq, cur_armed_at) = ear.arm_snapshot();
        if cur_arm_seq != last_arm_seq {
            last_arm_seq = cur_arm_seq;
            min_chunk_at = cur_armed_at;
            vad.reset();
            segment_armed = false;
        }
        let active_cut = if dict_active {
            dictate_cut.take()
        } else {
            min_chunk_at
        };
        let chunk = match active_cut {
            Some(cut) => match trim_pre_activation(chunk_at, raw_chunk, mic.rate, cut) {
                Some(kept) => kept,
                None => {
                    if dict_active {
                        dictate_cut = Some(cut);
                    }
                    continue;
                }
            },
            None => raw_chunk,
        };
        // Jangan dengarkan suara Jarvis sendiri atau saat mikrofon dibisukan;
        // reset VAD agar sisa ucapan sebelumnya tidak terbawa setelahnya.
        let voice = app.state::<crate::voice::Voice>();
        let muted = app.state::<Assistant>().is_muted();
        if muted || voice.is_playing() {
            if vad.in_speech() || showing {
                vad.reset();
                showing = false;
                segment_armed = false;
            }
            // Barge-in suara: selagi Jarvis bicara, suaranya dikurangkan dari mikrofon dan
            // hanya wake word yang didengarkan. Ucapan wake word memotong Jarvis.
            let barge_in = app.state::<SettingsStore>().snapshot().voice_barge_in;
            if let (false, true, Some(w)) = (muted, barge_in, wake.as_mut()) {
                let audio = resampler.process(&chunk);
                let st = echo.get_or_insert_with(EchoState::default);
                let clean = st.process(&voice, &audio);
                w.set_strict(true);
                w.force_open();
                if let Ok(true) = w.push(&clean) {
                    log::info!(
                        "barge-in suara: wake word terdengar saat GogoJarvis bicara (skor {:.2}, gema diredam {:.0} dB)",
                        w.last_score(),
                        st.aec.erle_db()
                    );
                    assistant::talk_now(app);
                    showing = true;
                }
            }
            continue;
        }
        if let Some(st) = echo.take() {
            log::debug!("peredam gema selesai ({:.0} dB)", st.aec.erle_db());
            if let Some(w) = wake.as_mut() {
                w.set_strict(false);
            }
        }

        let audio = resampler.process(&chunk);
        if dict_active {
            crate::mascot::set_mic_level(chunk_level(&audio));
            let room = MAX_DICTATE_SAMPLES.saturating_sub(dictate_buf.len());
            dictate_buf.extend_from_slice(&audio[..audio.len().min(room)]);
            continue;
        }
        // Bunyi "ting" tanda Jarvis siap jangan sampai terdengar sebagai awal ucapan.
        if app.state::<crate::voice::Voice>().is_chiming() {
            continue;
        }

        if let Some(w) = wake.as_mut() {
            match w.push(&audio) {
                Ok(true) => {
                    log::info!("wake word terdengar (skor {:.2})", w.last_score());
                    crate::voice::chime(app);
                    ear.arm();
                    (last_arm_seq, min_chunk_at) = ear.arm_snapshot();
                    // Kosongkan buffer VAD agar suara sebelum wake word tidak ikut masuk
                    // ke perintah, sementara chunk yang direkam setelah aktivasi tetap disimpan.
                    vad.reset();
                    segment_armed = false;
                    showing = true;
                    assistant::listening(app, "");
                    continue;
                }
                Ok(false) => {}
                Err(e) => {
                    log::warn!("wake word: {e}");
                    *wake = None;
                }
            }
        }
        // Whisper & Silero penuh hanya bekerja setelah dipanggil (atau bila model wake word belum ada).
        let whisper_on = ear.is_armed();
        if whisper_on && vad.in_speech() {
            segment_armed = true;
        }
        let detect_speech = wake.is_none() || whisper_on || segment_armed || vad.in_speech();
        vad_events.clear();
        vad.push_mode_into(&audio, detect_speech, &mut vad_events);
        // Level untuk maskot di pulau (mendengar mengikuti volume suaramu).
        crate::mascot::set_mic_level(vad.level());
        for event in vad_events.drain(..) {
            match event {
                VadEvent::SpeechStart => {
                    last_partial = Instant::now();
                    segment_armed = whisper_on;
                }
                VadEvent::SpeechEnd(segment) => {
                    segments += 1;
                    let for_jarvis = std::mem::take(&mut segment_armed) || ear.is_armed();
                    if !for_jarvis {
                        continue;
                    }
                    if too_faint(&segment) {
                        log::debug!("ucapan terlalu pendek/pelan, dilewati");
                        ear.disarm();
                        showing = false;
                        assistant::not_heard(app);
                        continue;
                    }
                    let assistant = app.state::<Assistant>();
                    let session = assistant.generation();
                    if assistant.is_muted() {
                        continue;
                    }
                    let started = Instant::now();
                    let settings = app.state::<SettingsStore>().get();
                    let normalized = resample::normalize_speech(&segment);
                    let text = match whisper.as_mut() {
                        Some(w) => Ok(run_whisper(w, &normalized, &settings)),
                        None => cloud::transcribe(stt, &normalized, &settings),
                    };
                    if assistant.is_muted()
                        || !assistant.is_current(session)
                        || ear.generation.load(Ordering::SeqCst) != gen
                    {
                        continue;
                    }
                    let text = match text {
                        Ok(t) => t,
                        Err(msg) => {
                            log::warn!("pengenalan suara: {msg}");
                            ear.disarm();
                            showing = false;
                            assistant::say(app, &msg);
                            continue;
                        }
                    };
                    log::info!(
                        "ucapan {:.1} dtk ditranskrip dalam {} ms",
                        segment.len() as f32 / 16_000.0,
                        started.elapsed().as_millis()
                    );
                    on_final(app, &text, &settings.prefix, showing, true, session);
                    showing = false;
                }
            }
        }

        // Transkrip parsial: munculkan overlay begitu prefix terdengar.
        // Hanya Whisper lokal: di mode cloud cukup satu permintaan per perintah.
        if let Some(w) = whisper.as_mut().filter(|_| {
            segment_armed
                && vad.in_speech()
                && last_partial.elapsed() >= PARTIAL_EVERY
                && vad.current_segment().len() >= 12_000
        }) {
            last_partial = Instant::now();
            let settings = app.state::<SettingsStore>().get();
            let text = w
                .transcribe(vad.current_segment(), &settings.language, None)
                .unwrap_or_default();
            if !text.is_empty()
                && (showing || segment_armed || prefix::strip(&text, &settings.prefix).is_some())
            {
                showing = true;
                assistant::listening(app, &text);
            }
        }

        peak = peak.max(vad.level());
        if window_start.elapsed() >= Duration::from_secs(60) {
            log::info!(
                "telinga 60 dtk: level puncak {:.2}, {segments} ucapan terdeteksi{}",
                peak,
                if peak < 0.05 {
                    " (mikrofon sangat pelan atau salah pilih)"
                } else {
                    ""
                }
            );
            if let Some(w) = wake.as_ref() {
                let (chunks, embeds) = w.stats();
                log::debug!("wake word: embedding dihitung {embeds} dari {chunks} potongan");
            }
            window_start = Instant::now();
            peak = 0.0;
            segments = 0;
        }

        if last_level.elapsed() >= Duration::from_millis(100) {
            last_level = Instant::now();
            if let Some(win) = app.get_webview_window(crate::windows::SETTINGS) {
                if win.is_visible().unwrap_or(false) {
                    let _ = win.emit(LEVEL_EVENT, vad.level());
                }
            }
        }
    }
}

/// Peredam gema selama Jarvis bicara: filter + penyesuai rate untuk audio speaker.
#[derive(Default)]
struct EchoState {
    aec: Aec,
    reference: Option<(Resampler, u32)>,
}

impl EchoState {
    /// Mikrofon 16 kHz → mikrofon tanpa suara Jarvis.
    fn process(&mut self, voice: &crate::voice::Voice, mic: &[f32]) -> Vec<f32> {
        let (played, rate) = voice.take_echo();
        if !played.is_empty() {
            if self.reference.as_ref().map(|(_, r)| *r) != Some(rate) {
                self.reference = Some((Resampler::new(rate), rate));
            }
            if let Some((rs, _)) = self.reference.as_mut() {
                self.aec.push_reference(&rs.process(&played));
            }
        }
        self.aec.process(mic)
    }
}

/// Muat model Whisper lokal (GPU kalau diminta dan tersedia, lalu CPU).
fn load_whisper(
    app: &AppHandle,
    s: &crate::settings::Settings,
) -> Result<(Transcriber, bool), String> {
    let primary = models::whisper_path(app, &s.whisper_model);
    let model = if primary.exists() {
        primary
    } else if s.stt == "auto" {
        let alt = if s.whisper_model == "turbo" {
            "id"
        } else {
            "turbo"
        };
        let alt_path = models::whisper_path(app, alt);
        if alt_path.exists() {
            alt_path
        } else {
            return Err(crate::i18n::tr("ear_local_missing"));
        }
    } else {
        return Err(crate::i18n::tr("ear_local_missing"));
    };
    let want_gpu = s.acceleration != Acceleration::Cpu && cfg!(feature = "gpu-vulkan");
    Transcriber::load(&model, want_gpu)
        .map(|t| (t, want_gpu))
        .or_else(|e| {
            if want_gpu {
                log::warn!("{e}; kembali ke CPU");
                Transcriber::load(&model, false).map(|t| (t, false))
            } else {
                Err(e)
            }
        })
}

fn run_whisper(
    whisper: &mut Transcriber,
    audio: &[f32],
    settings: &crate::settings::Settings,
) -> String {
    let prompt = crate::settings::format_stt_prompt(settings);
    whisper
        .transcribe(audio, &settings.language, prompt.as_deref())
        .unwrap_or_else(|e| {
            log::warn!("whisper: {e}");
            String::new()
        })
}

/// Potongan yang terlalu pendek atau pelan hampir selalu jadi halusinasi Whisper
/// ("Terima kasih.", "Hmm?"), jadi tidak usah ditranskrip.
fn too_faint(segment: &[f32]) -> bool {
    const MIN_SAMPLES: usize = 16_000 * 2 / 10; // 0,2 detik
    const MIN_RMS: f32 = 0.002;
    if segment.len() < MIN_SAMPLES {
        return true;
    }
    let rms = (segment.iter().map(|x| x * x).sum::<f32>() / segment.len() as f32).sqrt();
    rms < MIN_RMS
}

/// `armed` = ucapan ini dimulai atau berlangsung saat Jarvis sudah dipanggil.
fn on_final(
    app: &AppHandle,
    text: &str,
    prefix_word: &str,
    showing: bool,
    armed: bool,
    session: u64,
) {
    let ear = app.state::<Ear>();
    // Saat Jarvis menunggu "ya"/"batal", jawaban seperti "oke" adalah jawaban, bukan sisa wake word.
    let confirming = app.state::<Assistant>().has_pending();
    let matched = prefix::strip(text, prefix_word);
    let command = match matched.clone() {
        Some(rest) => Some(rest),
        // Sisa wake word ("Hai.", "Vis?") bukan perintah: tetap menunggu, tanpa ke AI.
        None if armed
            && !confirming
            && !text.trim().is_empty()
            && prefix::is_only_wake(text, prefix_word) =>
        {
            Some(String::new())
        }
        None if armed && !text.is_empty() => Some(text.to_string()),
        None => None,
    };
    // Untuk diagnosa "dipanggil tidak menyahut": apa yang didengar Whisper.
    if !text.trim().is_empty() {
        let _ = app.emit(
            HEARD_EVENT,
            Heard {
                text: text.trim().to_string(),
                for_jarvis: command.is_some(),
            },
        );
    }

    match command {
        // Bukan untuk Jarvis. Tutup overlay kalau tadi sempat muncul dari tebakan parsial,
        // atau beri umpan balik singkat bila Jarvis memang dipanggil tapi ucapan kosong.
        None => {
            if armed {
                ear.disarm();
                assistant::not_heard(app);
            } else if showing {
                assistant::cancel_if_listening(app);
            }
        }
        // Hanya prefix ("Jarvis"): tunggu perintahnya.
        Some(cmd) if cmd.trim().is_empty() => {
            ear.arm();
            assistant::listening(app, text);
        }
        Some(cmd) => {
            assistant::command(app, text, &cmd, session);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trims_only_pre_activation_audio_samples() {
        let base = Instant::now();
        let cut = base + Duration::from_millis(20);
        // Seluruh buffer direkam sebelum aktivasi (10 ms @ 1000 Hz = 10 sampel) -> dibuang.
        assert!(trim_pre_activation(base, vec![1.0; 10], 1000, cut).is_none());
        // Buffer melintasi batas aktivasi (30 ms @ 1000 Hz, 20 ms sebelum aktivasi) -> sisa 10.
        let mut buf: Vec<f32> = (0..30).map(|i| i as f32).collect();
        let expected: Vec<f32> = buf.drain(20..).collect();
        let full: Vec<f32> = (0..30).map(|i| i as f32).collect();
        assert_eq!(trim_pre_activation(base, full, 1000, cut), Some(expected));
        // Buffer setelah aktivasi -> utuh.
        let after = cut + Duration::from_millis(5);
        assert_eq!(
            trim_pre_activation(after, vec![0.5; 12], 1000, cut),
            Some(vec![0.5; 12])
        );
    }

    #[test]
    fn arm_snapshot_returns_cutoff_only_while_armed() {
        let ear = Ear::default();
        assert_eq!(ear.arm_snapshot(), (0, None));
        ear.arm_for(5);
        let (seq, cutoff) = ear.arm_snapshot();
        assert_eq!(seq, 1);
        assert!(cutoff.is_some());
        ear.disarm();
        assert_eq!(ear.arm_snapshot(), (1, None));
    }

    #[test]
    fn reopen_grace_retries_quietly_after_sleep_until_deadline_or_permanent_error() {
        let t0 = Instant::now();
        let mut grace = ReopenGrace::default();

        // Startup normal tanpa grace aktif: kegagalan langsung dilaporkan.
        assert_eq!(
            grace.on_open_error(t0, "Mikrofon tidak ditemukan."),
            ReopenDecision::ReportFailure(Duration::from_secs(5))
        );

        // Setelah wake dari sleep (stream sempat menerima audio lalu kena MIC_SILENT_LIMIT):
        // masuk grace window dan coba reopen tenang tanpa langsung membanjiri error UI.
        assert_eq!(
            grace.on_stream_lost(t0, true),
            ReopenDecision::RetryQuietly(Duration::ZERO)
        );
        // Dalam grace window, device yang belum siap dicoba ulang tenang.
        assert_eq!(
            grace.on_open_error(t0 + Duration::from_secs(2), "Mikrofon tidak ditemukan."),
            ReopenDecision::RetryQuietly(REOPEN_RETRY_INTERVAL)
        );
        // Sisa grace < REOPEN_RETRY_INTERVAL: jeda dijepit ke sisa deadline (min 100ms).
        assert_eq!(
            grace.on_open_error(
                t0 + REOPEN_GRACE_WINDOW - Duration::from_millis(250),
                "Mikrofon tidak ditemukan."
            ),
            ReopenDecision::RetryQuietly(Duration::from_millis(250))
        );
        // Jika izin OS ditolak, langsung laporkan gagal tanpa menunggu grace habis.
        assert_eq!(
            grace.on_open_error(
                t0 + Duration::from_secs(1),
                "Mikrofon tidak bisa dibuka: Access is denied (0x80070005)"
            ),
            ReopenDecision::ReportFailure(Duration::from_secs(5))
        );

        // Grace window baru: jika deadline habis dan tetap gagal, baru lapor gagal.
        assert_eq!(
            grace.on_stream_lost(t0, true),
            ReopenDecision::RetryQuietly(Duration::ZERO)
        );
        assert_eq!(
            grace.on_open_error(t0 + REOPEN_GRACE_WINDOW, "Mikrofon tidak ditemukan."),
            ReopenDecision::ReportFailure(Duration::from_secs(5))
        );

        // Jika reopen sempat sukses tapi stream baru tidak pernah mengirim 1 chunk pun:
        // stream lost kedua langsung melapor gagal agar tidak berputar diam-diam.
        assert_eq!(
            grace.on_stream_lost(t0, true),
            ReopenDecision::RetryQuietly(Duration::ZERO)
        );
        assert_eq!(
            grace.on_stream_lost(t0 + Duration::from_secs(5), false),
            ReopenDecision::ReportFailure(Duration::from_secs(1))
        );
    }
}
