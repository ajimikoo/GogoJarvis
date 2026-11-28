//! "Telinga" Jarvis: mikrofon → resample 16 kHz → wake word → VAD → Whisper.
//!
//! Berjalan di thread sendiri. Dengan model wake word terpasang, yang berjalan
//! terus hanya openWakeWord (ringan); Whisper baru dinyalakan setelah prefix
//! terdengar atau Ctrl+Space ditekan. Tanpa model wake word, Jarvis kembali ke
//! cara lama: Whisper membaca setiap ucapan lalu mengecek kata pertamanya.

pub mod capture;
pub mod models;
pub mod prefix;
pub mod resample;
pub mod transcriber;
pub mod vad;
pub mod wake;

use serde::Serialize;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

use crate::assistant::{self, Assistant};
use crate::settings::{Acceleration, SettingsStore};
use resample::Resampler;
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
const END_SILENCE_MS: u32 = 700;
/// Jeda antar transkrip parsial selama pengguna bicara.
const PARTIAL_EVERY: Duration = Duration::from_millis(700);
/// Panjang awal ucapan (sampel 16 kHz) yang dicek untuk prefix sebelum Jarvis dipanggil.
const HEAD: usize = 16_000 * 5 / 2;
const HEAD_PARTIAL: usize = 16_000 * 3 / 2;
/// Setelah Ctrl+Space atau prefix tanpa perintah, tunggu perintah selama ini.
pub const ARM_SECS: u64 = 7;

#[derive(Debug, Clone, Serialize, Default)]
pub struct EarStatus {
    pub ok: bool,
    pub message: String,
    pub mic: Option<String>,
    pub gpu: bool,
    /// True kalau prefix dideteksi model wake word (hemat CPU).
    pub wake_word: bool,
}

#[derive(Default)]
pub struct Ear {
    generation: AtomicU64,
    /// Ucapan berikutnya langsung dianggap perintah sampai waktu ini.
    armed_until: Mutex<Option<Instant>>,
    status: Mutex<EarStatus>,
}

impl Ear {
    /// Bangun ulang mikrofon dan model (mis. setelah pengaturan berubah).
    pub fn restart(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    pub fn arm(&self) {
        *self.armed_until.lock().unwrap() = Some(Instant::now() + Duration::from_secs(ARM_SECS));
    }

    pub fn disarm(&self) {
        *self.armed_until.lock().unwrap() = None;
    }

    fn is_armed(&self) -> bool {
        matches!(*self.armed_until.lock().unwrap(), Some(t) if t > Instant::now())
    }

    /// True sekali saat masa tunggu habis tanpa perintah.
    fn arm_expired(&self) -> bool {
        let mut guard = self.armed_until.lock().unwrap();
        if matches!(*guard, Some(t) if t <= Instant::now()) {
            *guard = None;
            return true;
        }
        false
    }

    pub fn status(&self) -> EarStatus {
        self.status.lock().unwrap().clone()
    }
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
    let message = message.into();
    if ok {
        log::info!("telinga: {message}");
    } else {
        log::warn!("telinga: {message}");
    }
    let status = EarStatus {
        ok,
        message,
        mic,
        gpu,
        wake_word,
    };
    *app.state::<Ear>().status.lock().unwrap() = status.clone();
    let _ = app.emit(STATUS_EVENT, status);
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

        // 1. Model Whisper
        let model = models::whisper_path(&app, &s.whisper_model);
        if !model.exists() {
            set_status(
                &app,
                false,
                "Model pengenalan suara belum diunduh. Unduh di Pengaturan > Prefix suara.",
                None,
                false,
            );
            wait_restart(&app, gen, Duration::from_secs(3600));
            continue;
        }
        let want_gpu = s.acceleration != Acceleration::Cpu && cfg!(feature = "gpu-vulkan");
        let loaded = Transcriber::load(&model, want_gpu)
            .map(|t| (t, want_gpu))
            .or_else(|e| {
                if want_gpu {
                    log::warn!("{e}; kembali ke CPU");
                    Transcriber::load(&model, false).map(|t| (t, false))
                } else {
                    Err(e)
                }
            });
        let (mut whisper, gpu) = match loaded {
            Ok(v) => v,
            Err(e) => {
                set_status(&app, false, e, None, false);
                wait_restart(&app, gen, Duration::from_secs(3600));
                continue;
            }
        };

        // 2. Wake word (opsional): kalau modelnya ada, Whisper hanya jalan setelah prefix terdengar.
        let wake_path = models::path(&app, &models::wake_key(&s.prefix));
        let mut wake = if wake_path.exists() {
            match WakeWord::load(
                &models::path(&app, models::OWW_MEL.key),
                &models::path(&app, models::OWW_EMBED.key),
                &wake_path,
                wake::threshold_for(s.sensitivity),
            ) {
                Ok(w) => Some(w),
                Err(e) => {
                    log::warn!("{e}; memakai Whisper untuk prefix");
                    None
                }
            }
        } else {
            None
        };

        // 3. Mikrofon
        let (tx, rx) = mpsc::channel::<Vec<f32>>();
        let mic = match capture::open(s.mic_device.as_deref(), tx) {
            Ok(m) => m,
            Err(e) => {
                set_status(&app, false, e, None, gpu);
                // Coba lagi berkala, siapa tahu mikrofon baru dicolok.
                wait_restart(&app, gen, Duration::from_secs(5));
                continue;
            }
        };
        let message = if wake.is_some() {
            format!("Mendengarkan “{}” dengan wake word (hemat CPU)", s.prefix)
        } else {
            format!(
                "Mendengarkan “{}” lewat Whisper. Pasang model wake word agar lebih hemat CPU.",
                s.prefix
            )
        };
        set_status_full(
            &app,
            true,
            message,
            Some(mic.name.clone()),
            gpu,
            wake.is_some(),
        );

        // 4. Loop pendengaran
        let mut resampler = Resampler::new(mic.rate);
        let mut vad = Vad::new(s.sensitivity, END_SILENCE_MS);
        // Overlay sedang menampilkan ucapan ini.
        let mut showing = false;
        // Awal ucapan sudah dicek untuk prefix (sekali per ucapan, sebelum dipanggil).
        let mut head_checked = false;
        let mut last_partial = Instant::now();
        let mut last_level = Instant::now();
        // Ringkasan berkala di log: membantu membedakan mikrofon terlalu pelan,
        // tidak ada ucapan, atau Whisper yang salah dengar.
        let mut window_start = Instant::now();
        let mut peak = 0f32;
        let mut segments = 0u32;

        while ear.generation.load(Ordering::SeqCst) == gen {
            let chunk = match rx.recv_timeout(Duration::from_millis(100)) {
                Ok(c) => c,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if !vad.in_speech() && ear.arm_expired() {
                        assistant::cancel_if_listening(&app);
                    }
                    continue;
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    set_status(&app, false, "Mikrofon terputus. Mencoba lagi…", None, gpu);
                    std::thread::sleep(Duration::from_secs(2));
                    break;
                }
            };
            // Jangan dengarkan suara Jarvis sendiri.
            if app.state::<Assistant>().is_muted()
                || app.state::<crate::voice::Voice>().is_playing()
            {
                continue;
            }

            let audio = resampler.process(&chunk);
            let settings = app.state::<SettingsStore>().get();

            if let Some(w) = wake.as_mut() {
                match w.push(&audio) {
                    Ok(true) => {
                        log::info!("wake word terdengar (skor {:.2})", w.last_score());
                        ear.arm();
                        showing = true;
                        assistant::listening(&app, "");
                    }
                    Ok(false) => {}
                    Err(e) => {
                        log::warn!("wake word: {e}; memakai Whisper untuk prefix");
                        wake = None;
                    }
                }
            }
            // Dengan wake word, Whisper hanya bekerja saat Jarvis sudah dipanggil.
            let whisper_on = wake.is_none() || ear.is_armed();

            for event in vad.push(&audio) {
                match event {
                    VadEvent::SpeechStart => {
                        last_partial = Instant::now();
                        head_checked = false;
                    }
                    VadEvent::SpeechEnd(_) if !whisper_on => segments += 1,
                    VadEvent::SpeechEnd(segment) if too_faint(&segment) => {
                        segments += 1;
                        log::debug!("ucapan terlalu pendek/pelan, dilewati");
                    }
                    VadEvent::SpeechEnd(segment) => {
                        segments += 1;
                        let started = Instant::now();
                        // Belum dipanggil: prefix pasti di awal ucapan. Cek bagian awalnya
                        // dulu, dan baru transkrip semuanya kalau prefix memang terdengar.
                        // Obrolan, TV, dan musik jadi jauh lebih murah.
                        let head_only = !showing && !ear.is_armed() && segment.len() > HEAD;
                        let mut text = if head_only {
                            run_whisper(&mut whisper, &segment[..HEAD], &settings.language)
                        } else {
                            String::new()
                        };
                        if !head_only || prefix::strip(&text, &settings.prefix).is_some() {
                            text = run_whisper(&mut whisper, &segment, &settings.language);
                        }
                        log::info!(
                            "ucapan {:.1} dtk ditranskrip dalam {} ms: “{}”",
                            segment.len() as f32 / 16_000.0,
                            started.elapsed().as_millis(),
                            text.trim()
                        );
                        on_final(&app, &text, &settings.prefix, showing);
                        showing = false;
                    }
                }
            }

            // Transkrip parsial: munculkan overlay begitu prefix terdengar.
            // Sebelum prefix terdengar cukup sekali, dari 1,5 detik pertama; setelah itu
            // (overlay tampil atau sudah dipanggil) diperbarui berkala.
            let following = showing || ear.is_armed();
            if whisper_on
                && vad.in_speech()
                && last_partial.elapsed() >= PARTIAL_EVERY
                && vad.current_segment().len() >= HEAD_PARTIAL
                && (following || !head_checked)
            {
                last_partial = Instant::now();
                head_checked = true;
                let audio = vad.current_segment();
                let audio = if following {
                    audio
                } else {
                    &audio[..HEAD_PARTIAL]
                };
                let text = whisper
                    .transcribe(audio, &settings.language)
                    .unwrap_or_default();
                if !text.is_empty()
                    && (showing
                        || ear.is_armed()
                        || prefix::strip(&text, &settings.prefix).is_some())
                {
                    showing = true;
                    assistant::listening(&app, &text);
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
        drop(mic);
    }
}

fn run_whisper(whisper: &mut Transcriber, audio: &[f32], language: &str) -> String {
    whisper.transcribe(audio, language).unwrap_or_else(|e| {
        log::warn!("whisper: {e}");
        String::new()
    })
}

/// Potongan yang terlalu pendek atau pelan hampir selalu jadi halusinasi Whisper
/// ("Terima kasih.", "Hmm?"), jadi tidak usah ditranskrip.
fn too_faint(segment: &[f32]) -> bool {
    const MIN_SAMPLES: usize = 16_000 * 3 / 10; // 0,3 detik
    const MIN_RMS: f32 = 0.004;
    if segment.len() < MIN_SAMPLES {
        return true;
    }
    let rms = (segment.iter().map(|x| x * x).sum::<f32>() / segment.len() as f32).sqrt();
    rms < MIN_RMS
}

fn on_final(app: &AppHandle, text: &str, prefix_word: &str, showing: bool) {
    let ear = app.state::<Ear>();
    let armed = ear.is_armed();
    let matched = prefix::strip(text, prefix_word);
    let command = match matched.clone() {
        Some(rest) => Some(rest),
        None if armed && !text.is_empty() => Some(text.to_string()),
        None => None,
    };
    // Untuk diagnosa "dipanggil tidak menyahut": apa yang didengar Whisper.
    if !text.trim().is_empty() {
        log::info!(
            "terdengar: “{text}” → {}",
            if matched.is_some() {
                "prefix cocok"
            } else if armed {
                "perintah (sudah dipanggil)"
            } else {
                "bukan untuk Jarvis"
            }
        );
        let _ = app.emit(
            HEARD_EVENT,
            Heard {
                text: text.trim().to_string(),
                for_jarvis: command.is_some(),
            },
        );
    }

    match command {
        // Bukan untuk Jarvis. Tutup overlay kalau tadi sempat muncul dari tebakan parsial.
        None => {
            if showing && !armed {
                assistant::cancel_if_listening(app);
            }
        }
        // Hanya prefix ("Jarvis"): tunggu perintahnya.
        Some(cmd) if cmd.trim().is_empty() => {
            ear.arm();
            assistant::listening(app, text);
        }
        Some(cmd) => {
            ear.disarm();
            assistant::command(app, text, &cmd);
        }
    }
}
