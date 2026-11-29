//! "Telinga" Jarvis: mikrofon → resample 16 kHz → wake word → VAD → pengenalan suara.
//!
//! Berjalan di thread sendiri. Yang berjalan terus hanya openWakeWord (ringan).
//! Setelah prefix terdengar atau Ctrl+Space ditekan, potongan perintah dikirim ke
//! Groq (mode cloud, bawaan) atau ditranskrip Whisper lokal (mode offline).
//!
//! Selagi Jarvis bicara, mikrofon dibersihkan dari suaranya sendiri oleh peredam gema
//! (`aec`) sehingga wake word tetap bisa memotongnya (barge-in suara). Voice Match
//! (`voicematch`, bawaan mati) memastikan perintah datang dari suara yang didaftarkan.

pub mod aec;
pub mod capture;
pub mod cloud;
pub mod models;
pub mod prefix;
pub mod resample;
pub mod silero;
pub mod speaker;
pub mod transcriber;
pub mod vad;
pub mod voicematch;
pub mod wake;

use serde::Serialize;
use std::collections::VecDeque;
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
/// Audio terakhir yang disimpan (16 kHz): ucapan wake word ikut dinilai Voice Match.
const RECENT_SAMPLES: usize = 16_000 * 16 / 10;
/// Rekaman wake word dipakai Voice Match selama ini (termasuk pertanyaan lanjutan).
const WAKE_AUDIO_FOR: Duration = Duration::from_secs(20);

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
    /// Sesi ini dibuka dengan pintasan keyboard (bukan suara): Voice Match tidak perlu.
    hotkey_armed: AtomicBool,
    /// Pendaftaran Voice Match yang sedang berjalan: rekaman yang sudah terkumpul.
    enroll: Mutex<Option<(Vec<Vec<f32>>, Instant)>>,
    /// Naik setiap pendaftaran dimulai, dibatalkan, atau sidik suara dihapus:
    /// penyimpanan dari pendaftaran lama tidak boleh menimpa keputusan baru.
    enroll_epoch: AtomicU64,
    /// Rekaman lengkap sedang dihitung dan disimpan.
    enroll_saving: AtomicBool,
    status: Mutex<EarStatus>,
}

impl Ear {
    /// Bangun ulang mikrofon dan model (mis. setelah pengaturan berubah).
    pub fn restart(&self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    /// Dipanggil oleh pintasan keyboard.
    pub fn arm(&self) {
        self.hotkey_armed.store(true, Ordering::SeqCst);
        self.arm_for(ARM_SECS);
    }

    /// Dipanggil saat wake word atau prefix terdengar.
    pub fn arm_by_voice(&self) {
        self.hotkey_armed.store(false, Ordering::SeqCst);
        self.arm_for(ARM_SECS);
    }

    /// Hanya prefix yang terdengar: perpanjang sesi tanpa mengubah asalnya. `from_hotkey`
    /// dicatat per ucapan, jadi sesi dari pintasan tetap bebas Voice Match meski transkripnya
    /// selesai setelah masa tunggu habis, dan tanda pintasan lama tidak terbawa ke sesi suara.
    pub fn extend_arm(&self, from_hotkey: bool) {
        if from_hotkey {
            self.arm();
        } else {
            self.arm_by_voice();
        }
    }

    /// Ucapan ini bagian dari sesi pintasan yang masih aktif.
    fn hotkey_session(&self) -> bool {
        self.hotkey_armed.load(Ordering::SeqCst) && self.is_armed()
    }

    /// Mulai pendaftaran Voice Match: beberapa ucapan berikutnya direkam sebagai sidik suara.
    pub fn start_enroll(&self) {
        let mut guard = self.enroll.lock().unwrap();
        self.enroll_epoch.fetch_add(1, Ordering::SeqCst);
        self.enroll_saving.store(false, Ordering::SeqCst);
        *guard = Some((Vec::new(), Instant::now()));
    }

    /// Batalkan pendaftaran, termasuk penyimpanan yang belum selesai.
    pub fn cancel_enroll(&self) {
        let mut guard = self.enroll.lock().unwrap();
        self.enroll_epoch.fetch_add(1, Ordering::SeqCst);
        self.enroll_saving.store(false, Ordering::SeqCst);
        *guard = None;
    }

    pub fn is_enrolling(&self) -> bool {
        self.enroll.lock().unwrap().is_some() || self.enroll_saving.load(Ordering::SeqCst)
    }

    /// Mikrofon dan pengenalan suara sedang berjalan.
    pub fn is_ready(&self) -> Result<(), String> {
        let st = self.status.lock().unwrap();
        if st.ok {
            Ok(())
        } else if st.message.is_empty() {
            Err("Mikrofon belum siap".into())
        } else {
            Err(st.message.clone())
        }
    }

    /// Seperti `arm`, dengan masa tunggu sendiri (mis. menunggu jawaban pertanyaan balik).
    pub fn arm_for(&self, secs: u64) {
        *self.armed_until.lock().unwrap() = Some(Instant::now() + Duration::from_secs(secs));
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

        // 1. Pengenalan suara: cloud (Groq/Gemini) tanpa model di RAM, atau Whisper lokal.
        let stt = cloud::engine(&s.stt);
        log::info!("pengenalan suara: {stt:?} (pilihan “{}”)", s.stt);
        let (mut whisper, gpu) = if stt != cloud::Engine::Local {
            (None, false)
        } else {
            match load_whisper(&app, &s) {
                Ok((t, gpu)) => (Some(t), gpu),
                Err(e) => {
                    set_status(&app, false, e, None, false);
                    wait_restart(&app, gen, Duration::from_secs(3600));
                    continue;
                }
            }
        };

        // 2. Wake word: satu-satunya pendeteksi prefix. Whisper hanya menyala setelah
        //    prefix terdengar (atau Ctrl+Space), jadi CPU tetap ringan saat diam atau ada obrolan.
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
                    log::warn!("wake word: {e}");
                    None
                }
            }
        } else {
            None
        };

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
        while ear.generation.load(Ordering::SeqCst) == gen {
            // Saat dibisukan, stream mikrofon ditutup supaya Windows tidak lagi menampilkan
            // "Microphone used by Jarvis". Model tetap di memori; mikrofon dibuka lagi
            // begitu bisu dimatikan.
            if app.state::<Assistant>().is_muted() {
                set_status_full(&app, true, "Mikrofon dibisukan", None, gpu, wake.is_some());
                while app.state::<Assistant>().is_muted()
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
                whisper.as_mut(),
                &mut wake,
                silero.as_ref(),
                gpu,
            );
        }
    }
}

/// Buka mikrofon lalu dengarkan sampai pengaturan berubah atau mikrofonnya hilang.
fn listen(
    app: &AppHandle,
    gen: u64,
    s: &crate::settings::Settings,
    mut whisper: Option<&mut Transcriber>,
    wake: &mut Option<WakeWord>,
    silero: Option<&Silero>,
    gpu: bool,
) {
    let ear = app.state::<Ear>();
    let stt = cloud::engine(&s.stt);
    let (tx, rx) = mpsc::channel::<Vec<f32>>();
    let mut wanted_present = s.mic_device.as_deref().is_some_and(capture::has_device);
    let mic = match capture::open(s.mic_device.as_deref(), tx) {
        Ok(m) => m,
        Err(e) => {
            set_status(app, false, e, None, gpu);
            // Coba lagi berkala, siapa tahu mikrofon baru dicolok.
            wait_restart(app, gen, Duration::from_secs(5));
            return;
        }
    };
    let mut last_preferred = mic.preferred_id.clone();
    let message = if wake.is_some() {
        let mode = match stt {
            _ if whisper.is_some() => "Whisper lokal",
            cloud::Engine::Groq if crate::brain::api_key("groq").is_some() => {
                "perintah dikenali lewat Groq"
            }
            cloud::Engine::Gemini if crate::brain::api_key("gemini").is_some() => {
                "perintah dikenali lewat Gemini"
            }
            cloud::Engine::Gemini => {
                "isi API key Gemini di tab Model AI agar perintah bisa dikenali"
            }
            _ => "isi API key Groq di tab Model AI agar perintah bisa dikenali",
        };
        format!("Mendengarkan “{}” dengan wake word ({mode})", s.prefix)
    } else {
        format!(
            "Model wake word “{}” belum ada. Pilih “Hey Jarvis” atau “Hey Luna”, atau tekan Ctrl+Space untuk memberi perintah.",
            s.prefix
        )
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
    // Segmen ini dimulai saat pendaftaran Voice Match berjalan.
    let mut segment_enrolling = false;
    // Segmen ini dimulai di dalam sesi pintasan keyboard (bebas Voice Match).
    let mut segment_hotkey = false;
    let mut last_partial = Instant::now();
    let mut last_level = Instant::now();
    let mut last_chunk = Instant::now();
    let mut last_device_check = Instant::now();
    let retry_at = Instant::now() + Duration::from_secs(30);
    // Ringkasan berkala di log: membantu membedakan mikrofon terlalu pelan,
    // tidak ada ucapan, atau Whisper yang salah dengar.
    let mut window_start = Instant::now();
    let mut peak = 0f32;
    let mut segments = 0u32;
    // Peredam gema: hanya ada selama Jarvis bicara.
    let mut echo: Option<EchoState> = None;
    // Audio terakhir dan rekaman wake word untuk Voice Match.
    let mut recent: VecDeque<f32> = VecDeque::with_capacity(RECENT_SAMPLES);
    let mut wake_audio: Option<(Vec<f32>, Instant)> = None;
    let mut matcher = voicematch::Matcher::default();
    let speaker_path = models::path(app, models::SPEAKER.key);

    while ear.generation.load(Ordering::SeqCst) == gen {
        // Dibisukan: kembali ke `run`, yang menutup mikrofon (drop stream) selama bisu.
        if app.state::<Assistant>().is_muted() {
            assistant::cancel_if_listening(app);
            return;
        }
        // Mikrofon dicabut / headset Bluetooth putus: stream mati tanpa menutup channel.
        if mic.failed() || last_chunk.elapsed() >= MIC_SILENT_LIMIT {
            set_status(app, false, "Mikrofon terputus. Mencoba lagi…", None, gpu);
            assistant::cancel_if_listening(app);
            std::thread::sleep(Duration::from_secs(1));
            return;
        }
        // Deteksi headset baru disambungkan/dicabut atau mikrofon pilihan tersambung kembali
        // (hanya saat tidak sedang di tengah ucapan agar perintah tidak terpotong).
        if !vad.in_speech() && last_device_check.elapsed() >= Duration::from_secs(3) {
            last_device_check = Instant::now();
            let retry_due = Instant::now() >= retry_at;
            if let Some(wanted) = s.mic_device.as_deref() {
                let now_present = capture::has_device(wanted);
                let reappeared = now_present && !wanted_present;
                wanted_present = now_present;
                if mic.id.as_deref() != Some(wanted) && now_present && (reappeared || retry_due) {
                    log::info!("mikrofon pilihan tersambung kembali, membuka ulang");
                    return;
                }
            } else {
                let now = capture::preferred_id();
                let changed = now != last_preferred;
                last_preferred = now.clone();
                if now != mic.id && (changed || retry_due) {
                    log::info!("perangkat mikrofon berubah, membuka ulang");
                    return;
                }
            }
        }
        // Cek masa tunggu di setiap iterasi (bukan hanya saat recv_timeout),
        // karena mikrofon mengirim potongan audio terus-menerus tiap ~10–20 ms.
        let enroll_expired = matches!(
            &*ear.enroll.lock().unwrap(),
            Some((_, started)) if started.elapsed() >= voicematch::ENROLL_TIMEOUT
        );
        if enroll_expired {
            ear.cancel_enroll();
            let _ = app.emit(
                voicematch::ENROLL_EVENT,
                voicematch::EnrollProgress {
                    done: true,
                    error: Some("Waktu habis. Coba daftarkan lagi.".into()),
                    total: voicematch::ENROLL_PHRASES,
                    ..Default::default()
                },
            );
        }
        if !vad.in_speech() && ear.arm_expired() {
            showing = false;
            segment_armed = false;
            assistant::cancel_if_listening(app);
        }
        let chunk = match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(c) => {
                last_chunk = Instant::now();
                c
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                set_status(app, false, "Mikrofon terputus. Mencoba lagi…", None, gpu);
                std::thread::sleep(Duration::from_secs(2));
                return;
            }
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
            let barge_in = app.state::<SettingsStore>().get().voice_barge_in;
            if let (false, true, Some(w)) = (muted, barge_in, wake.as_mut()) {
                if ear.is_enrolling() {
                    continue;
                }
                let audio = resampler.process(&chunk);
                let st = echo.get_or_insert_with(EchoState::default);
                let clean = st.process(&voice, &audio);
                push_recent(&mut recent, &clean);
                w.set_strict(true);
                w.force_open();
                if let Ok(true) = w.push(&clean) {
                    log::info!(
                        "barge-in suara: wake word terdengar saat Jarvis bicara (skor {:.2}, gema diredam {:.0} dB)",
                        w.last_score(),
                        st.aec.erle_db()
                    );
                    wake_audio = Some((recent.iter().copied().collect(), Instant::now()));
                    assistant::talk_now(app);
                    ear.arm_by_voice();
                    showing = true;
                    let s = app.state::<SettingsStore>().get();
                    if s.voice_match && speaker_path.exists() {
                        matcher.prepare(&speaker_path);
                    }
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
        push_recent(&mut recent, &audio);
        // Bunyi "ting" tanda Jarvis siap jangan sampai terdengar sebagai awal ucapan.
        if app.state::<crate::voice::Voice>().is_chiming() {
            continue;
        }
        let settings = app.state::<SettingsStore>().get();

        let enrolling = ear.is_enrolling();
        if let Some(w) = wake.as_mut() {
            match w.push(&audio) {
                // Saat mendaftarkan suara, kalimat contoh "Hey Jarvis, …" bukan panggilan.
                Ok(true) if enrolling => {}
                Ok(true) => {
                    log::info!("wake word terdengar (skor {:.2})", w.last_score());
                    wake_audio = Some((recent.iter().copied().collect(), Instant::now()));
                    crate::voice::chime(app);
                    ear.arm_by_voice();
                    showing = true;
                    assistant::listening(app, "");
                    if settings.voice_match && speaker_path.exists() {
                        // Muat model di latar selagi pengguna mengucapkan perintah.
                        matcher.prepare(&speaker_path);
                    }
                }
                Ok(false) => {}
                Err(e) => {
                    log::warn!("wake word: {e}");
                    *wake = None;
                }
            }
        }
        // Whisper hanya bekerja setelah dipanggil (wake word atau Ctrl+Space).
        let whisper_on = ear.is_armed();
        if whisper_on && vad.in_speech() {
            segment_armed = true;
            // Pintasan ditekan di tengah kalimat: asal pintasan dipegang sampai
            // kalimat selesai, walau jendela 7 detiknya habis lebih dulu.
            if ear.hotkey_session() {
                segment_hotkey = true;
            }
        }

        for event in vad.push(&audio) {
            match event {
                VadEvent::SpeechStart => {
                    last_partial = Instant::now();
                    segment_armed = whisper_on;
                    segment_enrolling = enrolling;
                    segment_hotkey = ear.hotkey_session();
                }
                VadEvent::SpeechEnd(segment) => {
                    segments += 1;
                    let began_enrolling = std::mem::take(&mut segment_enrolling);
                    let from_hotkey = std::mem::take(&mut segment_hotkey) || ear.hotkey_session();
                    if enrolling {
                        enroll_segment(app, &speaker_path, &segment);
                        continue;
                    }
                    if began_enrolling {
                        // Pendaftaran dibatalkan di tengah kalimat: kalimat contoh
                        // (diawali prefix) tidak boleh dijalankan sebagai perintah.
                        segment_armed = false;
                        continue;
                    }
                    let for_jarvis = std::mem::take(&mut segment_armed) || ear.is_armed();
                    if !for_jarvis {
                        continue;
                    }
                    if too_faint(&segment) {
                        log::debug!("ucapan terlalu pendek/pelan, dilewati");
                        continue;
                    }
                    let assistant = app.state::<Assistant>();
                    let session = assistant.generation();
                    if assistant.is_muted() {
                        continue;
                    }
                    let started = Instant::now();
                    let normalized = resample::normalize_speech(&segment);
                    // Voice Match dinilai bersamaan dengan pengenalan suara, jadi hampir
                    // tidak menambah jeda. Sesi dari pintasan keyboard tidak perlu dicek.
                    let check = voice_check(
                        app,
                        &settings,
                        &mut matcher,
                        &speaker_path,
                        wake_audio.as_ref(),
                        &segment,
                        from_hotkey,
                    );
                    let (text, verdict) = std::thread::scope(|scope| {
                        let verdict = check.map(|c| {
                            c.map(|(model, print, audio)| {
                                scope.spawn(move || voicematch::score(&model, &print, &audio))
                            })
                        });
                        let text = match whisper.as_deref_mut() {
                            Some(w) => Ok(run_whisper(w, &normalized, &settings.language)),
                            None => cloud::transcribe(stt, &normalized, &settings),
                        };
                        (text, verdict.map(|c| c.map(|h| h.join())))
                    });
                    // Hasil untuk sesi yang sudah lewat dibuang sebelum berefek apa pun.
                    if assistant.is_muted()
                        || !assistant.is_current(session)
                        || ear.generation.load(Ordering::SeqCst) != gen
                    {
                        continue;
                    }
                    let threshold = speaker::threshold_for(settings.voice_match_strictness);
                    let rejected = match verdict {
                        None => None,
                        Some(Err(reason)) => Some(reason),
                        Some(Ok(Ok(Ok(score)))) if score.is_finite() && score >= threshold => {
                            log::info!("Voice Match: cocok (skor {score:.2})");
                            None
                        }
                        Some(Ok(Ok(Ok(score)))) => Some(format!(
                            "suara tidak cocok (skor {score:.2} < {threshold:.2})"
                        )),
                        Some(Ok(Ok(Err(e)))) => Some(format!("suara tidak bisa dinilai: {e}")),
                        Some(Ok(Err(_))) => Some("penilaian suara gagal".into()),
                    };
                    if let Some(reason) = rejected {
                        log::info!("Voice Match: {reason}, perintah diabaikan");
                        let _ = app.emit(
                            HEARD_EVENT,
                            Heard {
                                text: "(suara tidak cocok dengan Voice Match, diabaikan)".into(),
                                for_jarvis: false,
                            },
                        );
                        ear.disarm();
                        showing = false;
                        if assistant.is_current(session) {
                            assistant::cancel_if_listening(app);
                        }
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
                    on_final(
                        app,
                        &text,
                        &settings.prefix,
                        showing,
                        true,
                        session,
                        from_hotkey,
                    );
                    showing = false;
                }
            }
        }

        // Transkrip parsial: munculkan overlay begitu prefix terdengar.
        // Hanya Whisper lokal: di mode cloud cukup satu permintaan per perintah.
        if let Some(w) = whisper.as_deref_mut().filter(|_| {
            segment_armed
                && vad.in_speech()
                && last_partial.elapsed() >= PARTIAL_EVERY
                && vad.current_segment().len() >= 12_000
        }) {
            last_partial = Instant::now();
            let text = w
                .transcribe(vad.current_segment(), &settings.language)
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
            matcher.idle();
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

fn push_recent(recent: &mut VecDeque<f32>, audio: &[f32]) {
    recent.extend(audio.iter().copied());
    let extra = recent.len().saturating_sub(RECENT_SAMPLES);
    recent.drain(..extra);
}

type VoiceCheck = (std::sync::Arc<speaker::Speaker>, Vec<f32>, Vec<f32>);

/// Siapkan penilaian Voice Match untuk satu perintah: model, sidik suara, dan audionya
/// (rekaman wake word + perintah). `None` = tidak perlu dicek (mati, sesi dari pintasan,
/// atau suara belum didaftarkan). `Some(Err)` = harus dicek tetapi tidak bisa: perintah ditolak.
fn voice_check(
    app: &AppHandle,
    settings: &crate::settings::Settings,
    matcher: &mut voicematch::Matcher,
    model_path: &std::path::Path,
    wake_audio: Option<&(Vec<f32>, Instant)>,
    segment: &[f32],
    from_hotkey: bool,
) -> Option<Result<VoiceCheck, String>> {
    if !settings.voice_match || from_hotkey {
        return None;
    }
    if !voicematch::has_print(app) {
        log::warn!("Voice Match menyala tetapi suara belum didaftarkan; perintah diterima");
        return None;
    }
    let Some(print) = voicematch::load_print(app) else {
        return Some(Err("sidik suara tidak bisa dibaca".into()));
    };
    if !model_path.exists() {
        return Some(Err("model Voice Match belum diunduh".into()));
    }
    let Some(model) = matcher.model(model_path) else {
        return Some(Err("model Voice Match gagal dimuat".into()));
    };
    let mut audio = wake_audio
        .filter(|(_, at)| at.elapsed() < WAKE_AUDIO_FOR)
        .map(|(a, _)| a.clone())
        .unwrap_or_default();
    audio.extend_from_slice(segment);
    Some(Ok((model, print, audio)))
}

/// Satu kalimat pendaftaran Voice Match terdengar.
fn enroll_segment(app: &AppHandle, model_path: &std::path::Path, segment: &[f32]) {
    use voicematch::{EnrollProgress, ENROLL_EVENT, ENROLL_PHRASES};
    let ear = app.state::<Ear>();
    // Kalimat contoh sekitar 2 detik; yang terlalu pendek biasanya batuk atau bunyi lain.
    if segment.len() < 16_000 || too_faint(segment) {
        return;
    }
    let samples = {
        let mut guard = ear.enroll.lock().unwrap();
        let Some((samples, _)) = guard.as_mut() else {
            return;
        };
        samples.push(segment.to_vec());
        let step = samples.len();
        let _ = app.emit(
            ENROLL_EVENT,
            EnrollProgress {
                step,
                total: ENROLL_PHRASES,
                ..Default::default()
            },
        );
        if step < ENROLL_PHRASES {
            return;
        }
        // Tetap dianggap mendaftar sampai sidik suara selesai disimpan.
        ear.enroll_saving.store(true, Ordering::SeqCst);
        guard.take().map(|(s, _)| s).unwrap_or_default()
    };
    let epoch = ear.enroll_epoch.load(Ordering::SeqCst);
    let done = |app: &AppHandle, result: Result<(), String>| {
        match &result {
            Ok(()) => log::info!("Voice Match: suara terdaftar"),
            Err(e) => log::warn!("Voice Match: pendaftaran gagal: {e}"),
        }
        let _ = app.emit(
            ENROLL_EVENT,
            EnrollProgress {
                step: ENROLL_PHRASES,
                total: ENROLL_PHRASES,
                done: true,
                error: result.err(),
            },
        );
    };
    let worker_app = app.clone();
    let model_path = model_path.to_path_buf();
    let spawned = std::thread::Builder::new()
        .name("jarvis-enroll".into())
        .spawn(move || {
            let app = worker_app;
            let ear = app.state::<Ear>();
            let result = voicematch::finish_enroll(&app, &model_path, &samples, || {
                // Dicek sambil memegang kunci pendaftaran, jadi batal/hapus tidak bisa menyela.
                let guard = ear.enroll.lock().unwrap();
                let current = guard.is_none() && ear.enroll_epoch.load(Ordering::SeqCst) == epoch;
                current.then_some(guard)
            });
            if ear.enroll_epoch.load(Ordering::SeqCst) == epoch {
                ear.enroll_saving.store(false, Ordering::SeqCst);
                done(&app, result);
            }
        });
    if let Err(e) = spawned {
        ear.enroll_saving.store(false, Ordering::SeqCst);
        done(app, Err(format!("Pendaftaran tidak bisa diproses: {e}")));
    }
}

/// Muat model Whisper lokal (GPU kalau diminta dan tersedia, lalu CPU).
fn load_whisper(
    app: &AppHandle,
    s: &crate::settings::Settings,
) -> Result<(Transcriber, bool), String> {
    let model = models::whisper_path(app, &s.whisper_model);
    if !model.exists() {
        return Err(
            "Model pengenalan suara lokal belum diunduh. Unduh di Pengaturan > Prefix suara, atau pakai mode cloud."
                .into(),
        );
    }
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

fn run_whisper(whisper: &mut Transcriber, audio: &[f32], language: &str) -> String {
    whisper.transcribe(audio, language).unwrap_or_else(|e| {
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
    from_hotkey: bool,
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
        // Bukan untuk Jarvis. Tutup overlay kalau tadi sempat muncul dari tebakan parsial.
        None => {
            if showing && !armed {
                assistant::cancel_if_listening(app);
            }
        }
        // Hanya prefix ("Jarvis"): tunggu perintahnya.
        Some(cmd) if cmd.trim().is_empty() => {
            ear.extend_arm(from_hotkey);
            assistant::listening(app, text);
        }
        Some(cmd) => {
            assistant::command(app, text, &cmd, session);
        }
    }
}

#[cfg(test)]
mod ear_arm_tests {
    use super::*;

    #[test]
    fn prefix_only_keeps_hotkey_origin_after_deadline() {
        let ear = Ear::default();
        ear.arm();
        // Ucapan dimulai di sesi pintasan...
        let from_hotkey = ear.hotkey_session();
        assert!(from_hotkey);
        // ...lalu transkripnya selesai setelah masa tunggu habis.
        *ear.armed_until.lock().unwrap() = Some(Instant::now() - Duration::from_secs(1));
        assert!(!ear.hotkey_session());
        ear.extend_arm(from_hotkey);
        assert!(ear.hotkey_session());
    }

    #[test]
    fn stale_hotkey_flag_does_not_exempt_a_new_voice_session() {
        let ear = Ear::default();
        ear.arm();
        // Sesi pintasan sudah lama habis; ucapan baru bukan bagian darinya.
        *ear.armed_until.lock().unwrap() = Some(Instant::now() - Duration::from_secs(30));
        let from_hotkey = ear.hotkey_session();
        assert!(!from_hotkey);
        ear.extend_arm(from_hotkey);
        assert!(!ear.hotkey_session());
        assert!(ear.is_armed());
    }
}
