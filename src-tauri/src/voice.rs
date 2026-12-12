//! Suara Jarvis: suara Windows (Microsoft Andika) untuk Bahasa Indonesia, Piper
//! (piper.exe) untuk English. Keduanya offline; cpal yang memutar hasilnya.
//!
//! piper.exe dibiarkan hidup di latar belakang dengan `--output_dir`: setiap baris
//! teks di stdin menghasilkan satu file WAV dan path-nya dicetak di stdout. Model
//! suara cukup dimuat sekali, jadi balasan berikutnya langsung terdengar.
//!
//! Balasan diucapkan per kalimat: kalimat kedua disusun Piper selagi kalimat pertama
//! diputar, dan balasan AI bisa mulai terdengar sebelum AI selesai menulis.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, StreamConfig};
use tauri::{AppHandle, Manager};

use crate::ear::models;
use crate::settings::{Settings, SettingsStore};

struct Piper {
    child: Child,
    stdin: ChildStdin,
    /// Baris stdout Piper, dibaca thread sendiri supaya bisa ditunggu dengan batas waktu.
    lines: Receiver<String>,
    /// Suara + kecepatan saat proses dibuat; berubah = proses dibuat ulang.
    config: String,
}

impl Drop for Piper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Batas waktu menyusun suara: dasar + per karakter (komputer lambat tetap cukup).
const SYNTH_BASE: Duration = Duration::from_secs(10);
const SYNTH_PER_CHAR: Duration = Duration::from_millis(40);

#[derive(Default)]
pub struct Voice {
    piper: Mutex<Option<Piper>>,
    /// Jumlah pemutar audio aktif (TTS / alarm / pratinjau); > 0 = telinga abaikan mikrofon.
    playing_owners: AtomicUsize,
    /// Bunyi tanda siap sedang diputar sampai waktu ini.
    chime_until: Mutex<Option<Instant>>,
    /// Kalimat yang sedang diputar, dibaca telinga sebagai acuan peredam gema.
    echo: Mutex<Option<EchoSource>>,
}

struct PlayGuard<'a>(&'a Voice);

impl<'a> PlayGuard<'a> {
    fn acquire(voice: &'a Voice) -> Self {
        voice.playing_owners.fetch_add(1, Ordering::SeqCst);
        Self(voice)
    }
}

impl Drop for PlayGuard<'_> {
    fn drop(&mut self) {
        self.0.playing_owners.fetch_sub(1, Ordering::SeqCst);
    }
}

/// Audio yang sedang diputar beserta posisi putarnya (dimajukan callback speaker).
struct EchoSource {
    audio: Arc<Vec<f32>>,
    pos: Arc<AtomicUsize>,
    rate: u32,
    read: usize,
}

impl Voice {
    pub fn is_playing(&self) -> bool {
        self.playing_owners.load(Ordering::SeqCst) > 0
    }

    /// True selama bunyi tanda siap diputar (mikrofon diabaikan sebentar).
    pub fn is_chiming(&self) -> bool {
        matches!(*self.chime_until.lock().unwrap_or_else(|e| e.into_inner()), Some(t) if t > Instant::now())
    }

    /// Sampel suara Jarvis yang sudah dikirim ke speaker sejak panggilan sebelumnya,
    /// beserta sample rate-nya. Kosong kalau tidak ada kalimat yang sedang diputar.
    pub fn take_echo(&self) -> (Vec<f32>, u32) {
        let mut guard = self.echo.lock().unwrap_or_else(|e| e.into_inner());
        let Some(src) = guard.as_mut() else {
            return (Vec::new(), 0);
        };
        let pos = src.pos.load(Ordering::Relaxed).min(src.audio.len());
        let out = src.audio[src.read.min(pos)..pos].to_vec();
        src.read = pos;
        (out, src.rate)
    }
}

/// Lama bunyi tanda siap.
const CHIME_MS: u64 = 60;
/// Lama bunyi notifikasi lembut (untuk notifikasi tanpa suara bawaan).
const NOTIFY_CHIME_MS: u64 = 120;

/// Bunyi "ting" pendek (dua nada naik, ~60 ms) saat wake word terdengar atau pintasan
/// ditekan, supaya pengguna tahu Jarvis siap mendengar. Disintesis langsung, tanpa file.
pub fn chime(app: &AppHandle) {
    let s = app.state::<SettingsStore>().get();
    if !s.chime_enabled || s.voice_volume == 0 {
        return;
    }
    // Mikrofon diabaikan selama bunyi + sisa buffer speaker.
    *app.state::<Voice>()
        .chime_until
        .lock()
        .unwrap_or_else(|e| e.into_inner()) =
        Some(Instant::now() + Duration::from_millis(CHIME_MS + 140));
    let volume = s.voice_volume as f32 / 100.0 * 0.35;
    let _ = std::thread::Builder::new()
        .name("jarvis-chime".into())
        .spawn(move || {
            let (samples, rate) = chime_samples();
            if let Err(e) = play(&samples, rate, volume, &|| true, None) {
                log::debug!("chime: {e}");
            }
        });
}

/// Bunyi lembut dua nada (C6 lalu G6, ~120 ms) saat notifikasi tanpa suara bawaan
/// muncul di Dynamic Island. Tidak diputar bila Jarvis sedang bicara atau volume 0.
pub fn notify_chime(app: &AppHandle) {
    let s = app.state::<SettingsStore>().get();
    if s.voice_volume == 0 || app.state::<Voice>().is_playing() {
        return;
    }
    *app.state::<Voice>()
        .chime_until
        .lock()
        .unwrap_or_else(|e| e.into_inner()) =
        Some(Instant::now() + Duration::from_millis(NOTIFY_CHIME_MS + 140));
    let volume = s.voice_volume as f32 / 100.0 * 0.28;
    let _ = std::thread::Builder::new()
        .name("jarvis-notify-chime".into())
        .spawn(move || {
            let (samples, rate) = notify_chime_samples();
            if let Err(e) = play(&samples, rate, volume, &|| true, None) {
                log::debug!("notify chime: {e}");
            }
        });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PomodoroChimeKind {
    Start,
    FocusDone,
    BreakDone,
    CycleDone,
}

/// Putar chime lembut untuk transisi sesi Pomodoro (`Start`, `FocusDone`, `BreakDone`, `CycleDone`).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn pomodoro_chime(app: &AppHandle, kind: PomodoroChimeKind) {
    let s = app.state::<SettingsStore>().get();
    if !s.pomodoro_sound || s.voice_volume == 0 || app.state::<Voice>().is_playing() {
        return;
    }
    let (samples, rate) = pomodoro_chime_samples(kind);
    let dur_ms = (samples.len() as u64 * 1000) / u64::from(rate.max(1));
    *app.state::<Voice>()
        .chime_until
        .lock()
        .unwrap_or_else(|e| e.into_inner()) =
        Some(Instant::now() + Duration::from_millis(dur_ms + 140));
    let volume = s.voice_volume as f32 / 100.0 * 0.30;
    let _ = std::thread::Builder::new()
        .name("jarvis-pomo-chime".into())
        .spawn(move || {
            if let Err(e) = play(&samples, rate, volume, &|| true, None) {
                log::debug!("pomodoro chime: {e}");
            }
        });
}

/// Sintesis chime harmonis Pomodoro (24 kHz mono, rentang -1..1).
pub fn pomodoro_chime_samples(kind: PomodoroChimeKind) -> (Vec<f32>, u32) {
    const RATE: u32 = 24_000;
    let notes: &[(f32, f32, f32)] = match kind {
        PomodoroChimeKind::Start => &[(523.25, 0.0, 0.14), (659.25, 0.08, 0.20)],
        PomodoroChimeKind::FocusDone => &[(783.99, 0.0, 0.22), (1046.5, 0.15, 0.34)],
        PomodoroChimeKind::BreakDone => &[(659.25, 0.0, 0.16), (783.99, 0.11, 0.26)],
        PomodoroChimeKind::CycleDone => &[
            (523.25, 0.0, 0.18),
            (659.25, 0.10, 0.18),
            (783.99, 0.20, 0.22),
            (1046.5, 0.30, 0.38),
        ],
    };
    let total_secs = notes.iter().map(|(_, s, d)| s + d).fold(0.2_f32, f32::max);
    let n = (total_secs * RATE as f32).ceil() as usize;
    let mut buf = vec![0.0_f32; n];
    for &(freq, start, dur) in notes {
        let i0 = (start * RATE as f32) as usize;
        let len = (dur * RATE as f32).max(1.0) as usize;
        for j in 0..len {
            let idx = i0 + j;
            if idx >= n {
                break;
            }
            let x = j as f32 / len as f32;
            let attack = (x / 0.08).min(1.0);
            let decay = (-4.2 * x).exp();
            let t = j as f32 / RATE as f32;
            let s = (std::f32::consts::TAU * freq * t).sin() * 0.85
                + (std::f32::consts::TAU * freq * 2.0 * t).sin() * 0.15;
            buf[idx] = (buf[idx] + s * attack * decay).clamp(-1.0, 1.0);
        }
    }
    (buf, RATE)
}

/// Dua nada (A5 lalu E6) dengan selubung halus supaya tidak "klik".
fn chime_samples() -> (Vec<f32>, u32) {
    const RATE: u32 = 24_000;
    let n = (RATE as u64 * CHIME_MS / 1000) as usize;
    let half = n / 2;
    let samples = (0..n)
        .map(|i| {
            let (freq, j, len) = if i < half {
                (880.0, i, half)
            } else {
                (1318.5, i - half, n - half)
            };
            let t = j as f32 / RATE as f32;
            let x = j as f32 / len as f32;
            // Naik cepat 10%, lalu turun.
            let env = if x < 0.1 { x / 0.1 } else { (1.0 - x) / 0.9 };
            (2.0 * std::f32::consts::PI * freq * t).sin() * env
        })
        .collect();
    (samples, RATE)
}

/// Nada lonceng lembut dua langkah (C6 → G6) untuk notifikasi tanpa suara bawaan.
fn notify_chime_samples() -> (Vec<f32>, u32) {
    const RATE: u32 = 24_000;
    let n = (RATE as u64 * NOTIFY_CHIME_MS / 1000) as usize;
    let split = (RATE as u64 * 55 / 1000) as usize;
    let samples = (0..n)
        .map(|i| {
            let (freq, harm, j, len) = if i < split {
                (1046.5_f32, 0.15_f32, i, split)
            } else {
                (1568.0_f32, 0.12_f32, i - split, n - split)
            };
            let t = j as f32 / RATE as f32;
            let x = j as f32 / len.max(1) as f32;
            let attack = (x / 0.12).min(1.0);
            let decay = (-3.8 * x).exp();
            let env = attack * decay;
            let base = (std::f32::consts::TAU * freq * t).sin();
            let overtone = (std::f32::consts::TAU * freq * 2.0 * t).sin() * harm;
            ((base + overtone) / (1.0 + harm)) * env
        })
        .collect();
    (samples, RATE)
}

static ALARM_PREVIEW_GEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Hentikan pratinjau nada dering alarm yang sedang diputar.
pub fn stop_alarm_preview() {
    ALARM_PREVIEW_GEN.fetch_add(1, Ordering::SeqCst);
}

/// Sintesis melodi nada dering alarm bawaan (mono 24 kHz, -1..1).
pub fn alarm_ringtone_samples(id: &str) -> (Vec<f32>, u32) {
    const RATE: u32 = 24_000;
    // Daftar (frekuensi_hz, durasi_ms, harmonik) — 0.0 Hz = jeda hening.
    let pattern: &[(f32, u32, f32)] = match id {
        "radar" => &[
            (987.8, 120, 0.25),
            (784.0, 120, 0.25),
            (659.3, 120, 0.25),
            (987.8, 180, 0.25),
            (0.0, 220, 0.0),
            (987.8, 120, 0.25),
            (784.0, 120, 0.25),
            (659.3, 120, 0.25),
            (987.8, 220, 0.25),
        ],
        "gentle" => &[
            (523.3, 240, 0.12),
            (659.3, 240, 0.12),
            (784.0, 240, 0.12),
            (1046.5, 420, 0.15),
            (0.0, 180, 0.0),
            (659.3, 240, 0.12),
            (784.0, 240, 0.12),
            (1046.5, 520, 0.15),
        ],
        "digital" => &[
            (1760.0, 95, 0.35),
            (0.0, 75, 0.0),
            (1760.0, 95, 0.35),
            (0.0, 75, 0.0),
            (1760.0, 95, 0.35),
            (0.0, 280, 0.0),
            (1760.0, 95, 0.35),
            (0.0, 75, 0.0),
            (1760.0, 95, 0.35),
            (0.0, 75, 0.0),
            (1760.0, 95, 0.35),
        ],
        "morning" => &[
            (698.5, 170, 0.18),
            (880.0, 170, 0.18),
            (1046.5, 170, 0.18),
            (1396.9, 320, 0.15),
            (0.0, 140, 0.0),
            (1046.5, 170, 0.18),
            (1396.9, 440, 0.15),
        ],
        _ => &[
            // "classic": lonceng klasik hangat
            (523.3, 210, 0.20),
            (659.3, 210, 0.20),
            (784.0, 210, 0.20),
            (1046.5, 360, 0.22),
            (0.0, 200, 0.0),
            (523.3, 210, 0.20),
            (659.3, 210, 0.20),
            (784.0, 210, 0.20),
            (1046.5, 420, 0.22),
        ],
    };
    let mut out = Vec::new();
    for &(freq, ms, harm) in pattern {
        let len = (RATE as u64 * u64::from(ms) / 1000) as usize;
        if freq <= 0.0 {
            out.resize(out.len() + len, 0.0);
            continue;
        }
        for j in 0..len {
            let t = j as f32 / RATE as f32;
            let x = j as f32 / len.max(1) as f32;
            let attack = (x / 0.08).min(1.0);
            let decay = (-2.8 * x).exp();
            let env = attack * decay;
            let base = (std::f32::consts::TAU * freq * t).sin();
            let over = (std::f32::consts::TAU * freq * 2.0 * t).sin() * harm;
            out.push(((base + over) / (1.0 + harm)) * env);
        }
    }
    (out, RATE)
}

/// Putar nada dering alarm terpilih (bawaan atau file audio kustom pengguna) hingga `max_secs`.
pub fn play_alarm_ringtone(
    app: &AppHandle,
    ringtone_id: &str,
    custom_tones: &[crate::settings::CustomRingtone],
    max_secs: u64,
    preview: bool,
) {
    play_alarm_ringtone_until(app, ringtone_id, custom_tones, max_secs, preview, || true);
}

/// Seperti `play_alarm_ringtone`, namun langsung berhenti begitu `keep_alive()` menjadi false.
/// Saat bukan pratinjau, sampel ikut dikirim ke `Voice.echo` agar AEC telinga tetap bekerja.
pub fn play_alarm_ringtone_until<F>(
    app: &AppHandle,
    ringtone_id: &str,
    custom_tones: &[crate::settings::CustomRingtone],
    max_secs: u64,
    preview: bool,
    keep_alive: F,
) where
    F: Fn() -> bool,
{
    let s = app.state::<SettingsStore>().get();
    if s.voice_volume == 0 || !keep_alive() {
        return;
    }
    let gen = if preview {
        ALARM_PREVIEW_GEN.fetch_add(1, Ordering::SeqCst) + 1
    } else {
        ALARM_PREVIEW_GEN.load(Ordering::SeqCst)
    };
    let clamped_secs = max_secs.clamp(1, 15);
    let deadline = Instant::now() + Duration::from_secs(clamped_secs);
    let alive = || {
        keep_alive()
            && Instant::now() < deadline
            && (!preview || ALARM_PREVIEW_GEN.load(Ordering::SeqCst) == gen)
    };
    if !alive() {
        return;
    }
    let volume = (s.voice_volume as f32 / 100.0 * 0.55).clamp(0.0, 1.0);
    let voice_state = app.state::<Voice>();
    let _play_guard = PlayGuard::acquire(&voice_state);
    let echo = (!preview).then_some(&voice_state.echo);

    let mut played_custom = false;
    if let Some(path) = ringtone_id
        .strip_prefix("custom:")
        .and_then(|id| custom_tones.iter().find(|t| t.id == id))
        .map(|t| Path::new(&t.path))
        .filter(|p| p.is_file())
    {
        played_custom =
            play_custom_audio_file(path, volume, s.voice_volume, clamped_secs, &alive, echo);
    }
    if !played_custom && alive() {
        let (samples, rate) = alarm_ringtone_samples(ringtone_id);
        if let Err(e) = play(&samples, rate, volume, &alive, echo) {
            log::debug!("alarm ringtone: {e}");
        }
    }
}

fn bound_custom_wav(mut samples: Vec<f32>, rate: u32, max_secs: u64) -> Option<(Vec<f32>, u32)> {
    if !(8_000..=192_000).contains(&rate) || samples.is_empty() {
        return None;
    }
    let limit = (rate as usize).saturating_mul(max_secs.clamp(1, 15) as usize);
    samples.truncate(limit);
    Some((samples, rate))
}

fn play_custom_audio_file(
    path: &Path,
    volume: f32,
    volume_pct: u8,
    max_secs: u64,
    alive: &impl Fn() -> bool,
    echo: Option<&Mutex<Option<EchoSource>>>,
) -> bool {
    const MAX_WAV_BYTES: u64 = 32 * 1024 * 1024;
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    if ext == "wav" {
        // File WAV yang gagal validasi ukuran/format langsung jatuh ke nada bawaan,
        // jangan diteruskan ke MCI.
        let Some((samples, rate)) = std::fs::metadata(path)
            .ok()
            .filter(|m| m.len() <= MAX_WAV_BYTES)
            .and_then(|_| std::fs::read(path).ok())
            .and_then(|bytes| parse_wav(&bytes).ok())
            .and_then(|(samples, rate)| bound_custom_wav(samples, rate, max_secs))
        else {
            return false;
        };
        return play(&samples, rate, volume, alive, echo).is_ok();
    }
    #[cfg(windows)]
    {
        play_mci_audio(path, volume_pct, alive)
    }
    #[cfg(not(windows))]
    {
        let _ = (volume_pct, alive);
        false
    }
}

#[cfg(windows)]
fn play_mci_audio(path: &Path, volume_pct: u8, alive: &impl Fn() -> bool) -> bool {
    use std::sync::atomic::AtomicU64;
    use windows_sys::Win32::Foundation::FreeLibrary;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    type MciSendStringWFn = unsafe extern "system" fn(*const u16, *mut u16, u32, usize) -> u32;
    static MCI_SEQ: AtomicU64 = AtomicU64::new(1);

    let Some(path_str) = path.to_str() else {
        return false;
    };
    if path_str.contains('"') || path_str.contains('\0') {
        return false;
    }
    let alias = format!("jarvis_alarm_{}", MCI_SEQ.fetch_add(1, Ordering::Relaxed));
    let dll_name: Vec<u16> = "winmm.dll\0".encode_utf16().collect();
    // SAFETY: memuat `winmm.dll` bawaan Windows dan memanggil `mciSendStringW`.
    unsafe {
        let lib = LoadLibraryW(dll_name.as_ptr());
        if lib.is_null() {
            return false;
        }
        let Some(proc) = GetProcAddress(lib, c"mciSendStringW".as_ptr().cast()) else {
            let _ = FreeLibrary(lib);
            return false;
        };
        let mci: MciSendStringWFn =
            std::mem::transmute::<unsafe extern "system" fn() -> isize, MciSendStringWFn>(proc);
        let send = |cmd: &str| -> (u32, String) {
            let wide: Vec<u16> = cmd.encode_utf16().chain(std::iter::once(0)).collect();
            let mut buf = [0u16; 128];
            let rc = mci(wide.as_ptr(), buf.as_mut_ptr(), buf.len() as u32, 0);
            let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            (rc, String::from_utf16_lossy(&buf[..len]))
        };
        let (rc, _) = send(&format!("open \"{path_str}\" alias {alias}"));
        if rc != 0 {
            let _ = FreeLibrary(lib);
            return false;
        }
        let vol = u32::from(volume_pct.min(100)) * 10;
        let _ = send(&format!("setaudio {alias} volume to {vol}"));
        if !alive() {
            let _ = send(&format!("close {alias}"));
            let _ = FreeLibrary(lib);
            return true;
        }
        let (play_rc, _) = send(&format!("play {alias}"));
        if play_rc == 0 {
            while alive() {
                let (st_rc, mode) = send(&format!("status {alias} mode"));
                if st_rc != 0 || !mode.trim().eq_ignore_ascii_case("playing") {
                    break;
                }
                std::thread::sleep(Duration::from_millis(80));
            }
        }
        let _ = send(&format!("stop {alias}"));
        let _ = send(&format!("close {alias}"));
        let _ = FreeLibrary(lib);
        play_rc == 0
    }
}

/// Mesin yang menyusun ucapan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    /// Suara bawaan Windows (OneCore), tanpa unduhan.
    Windows,
    Piper,
}

/// Bahasa untuk suara Windows, dari pilihan suara di Pengaturan.
pub fn locale(voice: &str) -> &'static str {
    match voice {
        "voice-en-gb" => "en-GB",
        "voice-en-us" => "en-US",
        _ => "id-ID",
    }
}

/// Pilihan "Mesin suara" mengarah ke suara Windows? Otomatis: Windows untuk Bahasa
/// Indonesia (Piper kurang enak didengar), Piper untuk English.
pub fn prefers_windows(tts: &str, locale: &str) -> bool {
    match tts {
        "windows" => true,
        "piper" => false,
        _ => locale == "id-ID",
    }
}

/// Mesin yang dipakai, atau `None` kalau belum ada suara sama sekali.
pub fn engine_with(tts: &str, locale: &str, windows: bool, piper: bool) -> Option<Engine> {
    let prefer = prefers_windows(tts, locale);
    match (windows, piper) {
        (true, _) if prefer => Some(Engine::Windows),
        (_, true) => Some(Engine::Piper),
        // Piper belum diunduh: suara Windows lebih baik daripada diam.
        (true, false) => Some(Engine::Windows),
        (false, false) => None,
    }
}

pub fn engine(app: &AppHandle, s: &Settings) -> Option<Engine> {
    let loc = locale(&s.voice);
    let windows = crate::winvoice::voice_name(loc).is_some();
    engine_with(&s.tts, loc, windows, piper_ready(app, s))
}

/// Mesin Piper dan model suara (.onnx + .onnx.json) sudah diunduh.
pub fn piper_ready(app: &AppHandle, s: &Settings) -> bool {
    models::is_installed(app, models::PIPER.key) && models::is_installed(app, &s.voice)
}

/// Ada suara yang bisa dipakai (Windows atau Piper).
pub fn ready(app: &AppHandle, s: &Settings) -> bool {
    engine(app, s).is_some()
}

/// Bersihkan sisa file WAV dari sesi sebelumnya (mis. jika aplikasi pernah crash).
fn cleanup_temp_wavs() {
    let Ok(entries) = std::fs::read_dir(work_dir()) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "wav") {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Muat Piper di latar belakang supaya balasan pertama tidak menunggu model dimuat.
pub fn warm_up(app: &AppHandle) {
    let app = app.clone();
    std::thread::spawn(move || {
        cleanup_temp_wavs();
        let s = effective(&app, app.state::<SettingsStore>().get());
        if s.voice_enabled && engine(&app, &s) == Some(Engine::Piper) {
            let voice = app.state::<Voice>();
            let mut guard = voice.piper.lock().unwrap_or_else(|e| e.into_inner());
            if let Err(e) = ensure(&app, &s, &mut guard) {
                log::warn!("piper: {e}");
            }
        }
    });
}

fn config_key(s: &Settings) -> String {
    format!("{}|{}", s.voice, s.voice_speed)
}

fn work_dir() -> PathBuf {
    std::env::temp_dir().join("gogojarvis-voice")
}

fn spawn(app: &AppHandle, s: &Settings) -> Result<Piper, String> {
    let exe = models::path(app, models::PIPER.key);
    let model = models::path(app, &s.voice);
    let espeak = exe
        .parent()
        .map(|p| p.join("espeak-ng-data"))
        .unwrap_or_default();
    let out = work_dir();
    std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
    let length_scale = 100.0 / s.voice_speed.max(1) as f32;

    let mut cmd = Command::new(&exe);
    cmd.arg("--model")
        .arg(&model)
        .arg("--output_dir")
        .arg(&out)
        .arg("--length_scale")
        .arg(format!("{length_scale:.2}"))
        .arg("--espeak_data")
        .arg(&espeak)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(dir) = exe.parent() {
        cmd.current_dir(dir);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Piper tidak bisa dijalankan: {e}"))?;
    let stdin = child.stdin.take().ok_or("stdin Piper tidak tersedia")?;
    let stdout = BufReader::new(child.stdout.take().ok_or("stdout Piper tidak tersedia")?);
    let (tx, lines) = mpsc::channel();
    std::thread::Builder::new()
        .name("jarvis-piper-out".into())
        .spawn(move || {
            for line in stdout.lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(Piper {
        child,
        stdin,
        lines,
        config: config_key(s),
    })
}

fn ensure<'a>(
    app: &AppHandle,
    s: &Settings,
    slot: &'a mut Option<Piper>,
) -> Result<&'a mut Piper, String> {
    let stale = match slot.as_mut() {
        Some(p) => p.config != config_key(s) || p.child.try_wait().ok().flatten().is_some(),
        None => true,
    };
    if stale {
        *slot = None;
        *slot = Some(spawn(app, s)?);
    }
    Ok(slot.as_mut().expect("baru saja diisi"))
}

/// Ubah teks jadi file WAV. Satu kali coba ulang kalau proses Piper mati atau macet.
/// Mengembalikan `Ok(None)` bila dibatalkan lebih awal oleh `alive()`.
fn synthesize(
    app: &AppHandle,
    s: &Settings,
    text: &str,
    alive: &impl Fn() -> bool,
) -> Result<Option<PathBuf>, String> {
    if !alive() {
        return Ok(None);
    }
    let voice = app.state::<Voice>();
    let mut guard = voice.piper.lock().unwrap_or_else(|e| e.into_inner());
    let line = text.replace(['\r', '\n'], " ");
    let mut last_err = String::new();
    for _ in 0..2 {
        if !alive() {
            return Ok(None);
        }
        let piper = ensure(app, s, &mut guard)?;
        enum SynthStep {
            Ready(PathBuf),
            CancelledClean,
            CancelledPending,
            Failed(String),
        }
        let step = (|| -> SynthStep {
            if let Err(e) = writeln!(piper.stdin, "{line}") {
                return SynthStep::Failed(e.to_string());
            }
            if let Err(e) = piper.stdin.flush() {
                return SynthStep::Failed(e.to_string());
            }
            // Piper yang macet tidak boleh menahan Jarvis selamanya, dan pembatalan
            // (`alive() == false`) segera melepas mutex untuk ucapan perintah pengguna.
            let timeout = SYNTH_BASE + SYNTH_PER_CHAR * line.chars().count() as u32;
            let deadline = Instant::now() + timeout;
            loop {
                let slice = deadline
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(50));
                match piper.lines.recv_timeout(slice) {
                    Ok(out) => {
                        let path = PathBuf::from(out.trim());
                        if !alive() {
                            let _ = std::fs::remove_file(&path);
                            return SynthStep::CancelledClean;
                        }
                        return SynthStep::Ready(path);
                    }
                    Err(RecvTimeoutError::Timeout) => {
                        if !alive() {
                            return SynthStep::CancelledPending;
                        }
                        if Instant::now() >= deadline {
                            return SynthStep::Failed("Piper tidak menjawab".into());
                        }
                    }
                    Err(RecvTimeoutError::Disconnected) => {
                        return SynthStep::Failed("Piper berhenti".into());
                    }
                }
            }
        })();
        match step {
            SynthStep::Ready(p) => return Ok(Some(p)),
            SynthStep::CancelledClean => return Ok(None),
            SynthStep::CancelledPending => {
                // Hentikan proses Piper agar baris stdout yang tertunda tidak mengacaukan
                // permintaan berikutnya yang memakai mutex yang sama.
                *guard = None;
                return Ok(None);
            }
            SynthStep::Failed(e) => {
                last_err = e;
                *guard = None;
            }
        }
    }
    Err(format!("Piper gagal menyusun suara: {last_err}"))
}

/// Ucapkan teks dan tunggu sampai selesai. Berhenti lebih awal kalau `alive()` jadi false.
pub fn speak(app: &AppHandle, text: &str, alive: impl Fn() -> bool + Sync) -> Result<(), String> {
    let s = effective(app, app.state::<SettingsStore>().get());
    speak_with(app, &s, text, alive)
}

/// Pengaturan suara setelah persona wake word diterapkan. Kalau suara persona belum
/// diunduh, pakai suara umum (kecepatan persona tetap berlaku).
pub fn effective(app: &AppHandle, s: Settings) -> Settings {
    let general = s.voice.clone();
    let mut p = s.with_persona_voice();
    if p.voice != general && !ready(app, &p) {
        p.voice = general;
    }
    p
}

pub fn speak_with(
    app: &AppHandle,
    s: &Settings,
    text: &str,
    alive: impl Fn() -> bool + Sync,
) -> Result<(), String> {
    let (tx, rx) = mpsc::channel();
    for sentence in sentences(text) {
        let _ = tx.send(sentence);
    }
    drop(tx);
    speak_stream(app, s, rx, &alive).map(|_| ())
}

/// Ucapkan kalimat yang datang lewat `rx` sampai pengirimnya selesai. Piper menyusun
/// kalimat berikutnya selagi kalimat sekarang diputar. Hasil `true` = ada yang diputar.
pub fn speak_stream(
    app: &AppHandle,
    s: &Settings,
    rx: Receiver<String>,
    alive: &(impl Fn() -> bool + Sync),
) -> Result<bool, String> {
    if !s.voice_enabled {
        return Ok(false);
    }
    let Some(engine) = engine(app, s) else {
        // Kosongkan antrean supaya pengirim tidak menunggu siapa-siapa.
        let any = rx.iter().any(|t| !t.trim().is_empty());
        return if any {
            Err(crate::i18n::tr("voice_not_ready"))
        } else {
            Ok(false)
        };
    };
    let voice = app.state::<Voice>();
    let (audio_tx, audio_rx) = mpsc::sync_channel::<Result<(Vec<f32>, u32), String>>(2);
    std::thread::scope(|scope| {
        scope.spawn(move || {
            for text in rx {
                if !alive() {
                    break;
                }
                if text.trim().is_empty() {
                    continue;
                }
                let audio = match synth_audio(app, s, engine, &text, alive) {
                    Ok(Some(a)) => Ok(a),
                    Ok(None) => break,
                    Err(e) => Err(e),
                };
                let failed = audio.is_err();
                if audio_tx.send(audio).is_err() || failed {
                    break;
                }
            }
        });

        let mut played = false;
        let mut play_guard: Option<PlayGuard<'_>> = None;
        let mut result = Ok(());
        for audio in audio_rx.iter() {
            if !alive() {
                break;
            }
            let (samples, rate) = match audio {
                Ok(a) => a,
                Err(e) => {
                    result = Err(e);
                    break;
                }
            };
            if play_guard.is_none() {
                play_guard = Some(PlayGuard::acquire(&voice));
            }
            played = true;
            let volume = s.voice_volume as f32 / 100.0;
            if let Err(e) = play(&samples, rate, volume, alive, Some(&voice.echo)) {
                result = Err(e);
                break;
            }
        }
        // Lepaskan penyusun suara kalau pemutaran berhenti lebih awal.
        drop(audio_rx);
        if played {
            // Beri jeda kecil agar gema terakhir tidak tertangkap mikrofon. Kalau dipotong
            // (barge-in), langsung dengarkan lagi supaya awal perintah tidak hilang.
            if alive() {
                std::thread::sleep(Duration::from_millis(150));
            }
            drop(play_guard);
        }
        result.map(|()| played)
    })
}

/// Susun satu kalimat jadi audio. Kalau suara Windows gagal, coba Piper (kalau ada).
fn synth_audio(
    app: &AppHandle,
    s: &Settings,
    engine: Engine,
    text: &str,
    alive: &impl Fn() -> bool,
) -> Result<Option<(Vec<f32>, u32)>, String> {
    if !alive() {
        return Ok(None);
    }
    if engine == Engine::Windows {
        let line = text.replace(['\r', '\n'], " ");
        let result = crate::winvoice::synthesize(&line, locale(&s.voice), s.voice_speed)
            .and_then(|wav| parse_wav(&wav));
        if !alive() {
            return Ok(None);
        }
        match result {
            Ok(audio) => return Ok(Some(audio)),
            Err(e) if piper_ready(app, s) => log::warn!("{e}; pakai Piper"),
            Err(e) => {
                // Instalasi baru dengan suara Windows tidak mengunduh Piper. Kalau suara
                // Windows ternyata gagal, unduh Piper di latar supaya kalimat berikutnya
                // tetap bersuara (yang sekarang gagal, karena unduhannya puluhan MB).
                fetch_piper_later(app, s);
                return Err(e);
            }
        }
    }
    let Some(wav) = synthesize(app, s, text, alive)? else {
        return Ok(None);
    };
    let audio = read_wav(&wav);
    let _ = std::fs::remove_file(&wav);
    audio.map(Some)
}

/// Unduh mesin Piper + suara yang dipilih di latar, sekali per sesi aplikasi.
fn fetch_piper_later(app: &AppHandle, s: &Settings) {
    // Satu unduhan per suara; selesai (berhasil atau gagal) boleh dicoba lagi.
    static IN_FLIGHT: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let key = s.voice.clone();
    {
        let mut busy = IN_FLIGHT.lock().unwrap_or_else(|e| e.into_inner());
        if busy.contains(&key) {
            return;
        }
        busy.push(key.clone());
    }
    log::warn!("suara Windows gagal, Piper diunduh sebagai cadangan ({key})");
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        if let Err(e) = models::download(app, key.clone()).await {
            log::warn!("unduh Piper cadangan: {e}");
        }
        IN_FLIGHT
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|k| k != &key);
    });
}

/// Potong teks jadi kalimat untuk diucapkan satu per satu.
pub fn sentences(text: &str) -> Vec<String> {
    let mut buf = text.to_string();
    let mut out = take_sentences(&mut buf);
    let rest = buf.trim();
    if !rest.is_empty() {
        out.push(rest.to_string());
    }
    out
}

/// Kalimat terpendek yang diucapkan sendiri; yang lebih pendek digabung ke kalimat
/// berikutnya (mis. "Oke." atau singkatan "dr.").
const MIN_SENTENCE: usize = 12;

/// Ambil kalimat yang sudah lengkap dari depan `buf` (diakhiri . ! ? … atau baris baru
/// lalu spasi). Sisa yang belum lengkap tetap di `buf`, untuk teks yang datang bertahap.
pub fn take_sentences(buf: &mut String) -> Vec<String> {
    let mut out = Vec::new();
    let mut start = 0;
    let chars: Vec<(usize, char)> = buf.char_indices().collect();
    for (k, &(i, c)) in chars.iter().enumerate() {
        let end_mark = matches!(c, '.' | '!' | '?' | '…' | '\n');
        if !end_mark {
            continue;
        }
        let Some(&(_, next)) = chars.get(k + 1) else {
            break; // belum tahu: bisa jadi "3." dari "3.5"
        };
        if c != '\n' && !next.is_whitespace() {
            continue;
        }
        let end = i + c.len_utf8();
        let sentence = buf[start..end].trim();
        if sentence.chars().count() >= MIN_SENTENCE {
            out.push(sentence.to_string());
            start = end;
        }
    }
    buf.drain(..start);
    out
}

/// Baca WAV PCM 16-bit (keluaran Piper dan suara Windows) menjadi mono f32.
pub fn read_wav(path: &Path) -> Result<(Vec<f32>, u32), String> {
    let bytes = std::fs::read(path).map_err(|e| format!("WAV tidak bisa dibaca: {e}"))?;
    parse_wav(&bytes)
}

pub fn parse_wav(bytes: &[u8]) -> Result<(Vec<f32>, u32), String> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("Bukan file WAV".into());
    }
    let u16_at = |i: usize| u16::from_le_bytes([bytes[i], bytes[i + 1]]);
    let u32_at =
        |i: usize| u32::from_le_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
    let mut pos = 12;
    let (mut channels, mut rate, mut bits) = (1u16, 22050u32, 16u16);
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32_at(pos + 4) as usize;
        let body = pos + 8;
        if id == b"fmt " && body + 16 <= bytes.len() {
            channels = u16_at(body + 2).max(1);
            rate = u32_at(body + 4);
            bits = u16_at(body + 14);
        } else if id == b"data" {
            if rate == 0 {
                return Err("WAV dengan sample rate tidak valid".into());
            }
            if bits != 16 {
                return Err(format!("WAV {bits}-bit belum didukung"));
            }
            let end = (body + size).min(bytes.len());
            let ch = channels as usize;
            let frame = 2 * ch;
            let inv = 1.0 / (32768.0 * ch as f32);
            let samples = bytes[body..end]
                .chunks_exact(frame)
                .map(|f| {
                    let sum: f32 = f
                        .chunks_exact(2)
                        .map(|c| i16::from_le_bytes([c[0], c[1]]) as f32)
                        .sum();
                    sum * inv
                })
                .collect();
            return Ok((samples, rate));
        }
        pos = body + size + (size & 1);
    }
    Err("WAV tanpa data audio".into())
}

/// Ubah sample rate secara linear (cukup untuk suara).
pub fn resample(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || input.is_empty() {
        return input.to_vec();
    }
    let ratio = from as f64 / to as f64;
    let len = (input.len() as f64 / ratio) as usize;
    (0..len)
        .map(|i| {
            let x = i as f64 * ratio;
            let j = x as usize;
            let t = (x - j as f64) as f32;
            let a = input[j.min(input.len() - 1)];
            let b = input[(j + 1).min(input.len() - 1)];
            a + (b - a) * t
        })
        .collect()
}

/// Batas atas sampel setelah resample (~10 menit pada 48 kHz ≈ 115 MB) agar header WAV
/// cacat (mis. sample rate 1 Hz) tidak pernah memicu alokasi memori berlebih.
const MAX_RESAMPLED_SAMPLES: usize = 48_000 * 600;

fn projected_resampled_len(input_len: usize, from: u32, to: u32) -> Option<usize> {
    if from == 0 {
        return None;
    }
    if from == to || input_len == 0 {
        return Some(input_len);
    }
    let scaled = (input_len as u128).checked_mul(u128::from(to))?;
    usize::try_from(scaled / u128::from(from)).ok()
}

fn play(
    samples: &[f32],
    rate: u32,
    volume: f32,
    alive: &impl Fn() -> bool,
    echo: Option<&Mutex<Option<EchoSource>>>,
) -> Result<(), String> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or("Speaker tidak ditemukan")?;
    let supported = device
        .default_output_config()
        .map_err(|e| format!("Speaker tidak bisa dibuka: {e}"))?;
    let format = supported.sample_format();
    let config: StreamConfig = supported.config();
    let Some(projected) = projected_resampled_len(samples.len(), rate, config.sample_rate) else {
        return Err("Sample rate audio tidak valid".into());
    };
    if projected > MAX_RESAMPLED_SAMPLES {
        return Err("Durasi atau ukuran audio melebihi batas aman".into());
    }
    let audio: Arc<Vec<f32>> = Arc::new(
        resample(samples, rate, config.sample_rate)
            .into_iter()
            .map(|x| (x * volume).clamp(-1.0, 1.0))
            .collect(),
    );
    let pos = Arc::new(AtomicUsize::new(0));
    let failed = Arc::new(AtomicBool::new(false));
    let f = failed.clone();

    let stream = match format {
        SampleFormat::F32 => build::<f32>(&device, &config, audio.clone(), pos.clone(), f),
        SampleFormat::I16 => build::<i16>(&device, &config, audio.clone(), pos.clone(), f),
        SampleFormat::U16 => build::<u16>(&device, &config, audio.clone(), pos.clone(), f),
        SampleFormat::I32 => build::<i32>(&device, &config, audio.clone(), pos.clone(), f),
        other => return Err(format!("Format speaker {other:?} belum didukung")),
    }
    .map_err(|e| format!("Speaker tidak bisa dibuka: {e}"))?;
    if let Some(echo) = echo {
        *echo.lock().unwrap_or_else(|e| e.into_inner()) = Some(EchoSource {
            audio: audio.clone(),
            pos: pos.clone(),
            rate: config.sample_rate,
            read: 0,
        });
    }
    // Acuan gema dilepas lagi apa pun hasilnya (selesai, dipotong, atau speaker error).
    struct ClearEcho<'a>(Option<(&'a Mutex<Option<EchoSource>>, Arc<AtomicUsize>)>);
    impl Drop for ClearEcho<'_> {
        fn drop(&mut self) {
            if let Some((echo, pos)) = &self.0 {
                let mut guard = echo.lock().unwrap_or_else(|e| e.into_inner());
                // Hapus hanya acuan milik putaran ini; putaran lain mungkin sudah menggantinya.
                if guard.as_ref().is_some_and(|src| Arc::ptr_eq(&src.pos, pos)) {
                    *guard = None;
                }
            }
        }
    }
    let _clear = ClearEcho(echo.map(|e| (e, pos.clone())));
    stream
        .play()
        .map_err(|e| format!("Speaker gagal memutar: {e}"))?;

    // Tunggu sampai habis (ditambah sisa buffer perangkat) atau sesi dibatalkan.
    // Kalau speaker dicabut/berganti di tengah jalan, stream berhenti memanggil kita:
    // jangan menunggu selamanya (mikrofon diabaikan selama Jarvis bicara).
    let length = Duration::from_secs_f64(audio.len() as f64 / config.sample_rate.max(1) as f64);
    let deadline = std::time::Instant::now() + length + Duration::from_secs(2);
    // Level suara untuk mulut maskot; selalu dinolkan lagi saat selesai.
    struct QuietMascot;
    impl Drop for QuietMascot {
        fn drop(&mut self) {
            crate::mascot::set_speaker_level(0.0);
        }
    }
    let _quiet = QuietMascot;
    let window = (config.sample_rate as usize / 50).max(64);
    while pos.load(Ordering::Relaxed) < audio.len() && alive() {
        let at = pos.load(Ordering::Relaxed).min(audio.len());
        let end = (at + window).min(audio.len());
        crate::mascot::set_speaker_level(
            crate::mascot::rms_level(&audio[at..end]) / volume.max(0.05),
        );
        if failed.load(Ordering::Relaxed) {
            return Err("Speaker terputus saat GogoJarvis bicara".into());
        }
        if std::time::Instant::now() > deadline {
            return Err("Speaker berhenti memutar suara".into());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    if alive() {
        std::thread::sleep(Duration::from_millis(120));
    }
    Ok(())
}

fn build<T>(
    device: &cpal::Device,
    config: &StreamConfig,
    audio: Arc<Vec<f32>>,
    pos: Arc<AtomicUsize>,
    failed: Arc<AtomicBool>,
) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = config.channels as usize;
    device.build_output_stream::<T, _, _>(
        *config,
        move |out: &mut [T], _| {
            let mut i = pos.load(Ordering::Relaxed);
            for frame in out.chunks_mut(channels) {
                let v = audio.get(i).copied().unwrap_or(0.0);
                for s in frame {
                    *s = T::from_sample_(v);
                }
                i += 1;
            }
            pos.store(i.min(audio.len()), Ordering::Relaxed);
        },
        move |e| crate::ear::capture::handle_stream_error("speaker", &e, &failed),
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(samples: &[i16], rate: u32) -> Vec<u8> {
        let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let mut b = Vec::new();
        b.extend(b"RIFF");
        b.extend((36 + data.len() as u32).to_le_bytes());
        b.extend(b"WAVEfmt ");
        b.extend(16u32.to_le_bytes());
        b.extend(1u16.to_le_bytes()); // PCM
        b.extend(1u16.to_le_bytes()); // mono
        b.extend(rate.to_le_bytes());
        b.extend((rate * 2).to_le_bytes());
        b.extend(2u16.to_le_bytes());
        b.extend(16u16.to_le_bytes());
        b.extend(b"data");
        b.extend((data.len() as u32).to_le_bytes());
        b.extend(data);
        b
    }

    #[test]
    fn parses_piper_wav() {
        let (s, rate) = parse_wav(&wav(&[0, 16384, -32768], 22050)).unwrap();
        assert_eq!(rate, 22050);
        assert_eq!(s, vec![0.0, 0.5, -1.0]);
        assert!(parse_wav(b"nope").is_err());
    }

    #[test]
    fn picks_engine() {
        // Otomatis: Bahasa Indonesia pakai suara Windows, English pakai Piper.
        assert_eq!(
            engine_with("auto", "id-ID", true, true),
            Some(Engine::Windows)
        );
        assert_eq!(
            engine_with("auto", "en-US", true, true),
            Some(Engine::Piper)
        );
        // Andika belum terpasang: Piper.
        assert_eq!(
            engine_with("auto", "id-ID", false, true),
            Some(Engine::Piper)
        );
        assert_eq!(
            engine_with("windows", "en-GB", true, true),
            Some(Engine::Windows)
        );
        assert_eq!(
            engine_with("piper", "id-ID", true, true),
            Some(Engine::Piper)
        );
        // Piper belum diunduh: tetap bersuara lewat Windows.
        assert_eq!(
            engine_with("piper", "id-ID", true, false),
            Some(Engine::Windows)
        );
        assert_eq!(engine_with("auto", "id-ID", false, false), None);
        assert_eq!(locale("voice-id"), "id-ID");
        assert_eq!(locale("voice-en-gb"), "en-GB");
    }

    #[test]
    fn splits_sentences() {
        assert_eq!(
            sentences("Ibu kota Jepang adalah Tokyo. Penduduknya 14 juta orang! Ada lagi?"),
            vec![
                "Ibu kota Jepang adalah Tokyo.",
                "Penduduknya 14 juta orang!",
                "Ada lagi?",
            ]
        );
        assert_eq!(sentences("Oke."), vec!["Oke."]);
        assert_eq!(
            sentences("Versi 3.5 sudah keluar."),
            vec!["Versi 3.5 sudah keluar."]
        );
        // Teks bertahap dari AI: kalimat yang belum selesai tetap di buffer.
        let mut buf = String::from("Cuaca Bandung hari ini cerah. Suhu");
        assert_eq!(
            take_sentences(&mut buf),
            vec!["Cuaca Bandung hari ini cerah."]
        );
        assert_eq!(buf, " Suhu");
        buf.push_str(" 24 derajat.");
        assert!(take_sentences(&mut buf).is_empty());
        assert_eq!(sentences(&buf), vec!["Suhu 24 derajat."]);
    }

    #[test]
    fn chime_is_short_and_quiet_at_edges() {
        let (s, rate) = chime_samples();
        assert_eq!(s.len() as u32, rate * CHIME_MS as u32 / 1000);
        assert!(s[0].abs() < 0.01 && s[s.len() - 1].abs() < 0.05);
        assert!(s.iter().all(|x| x.abs() <= 1.0));
    }

    #[test]
    fn resamples_length() {
        let input = vec![0.0; 22050];
        assert_eq!(resample(&input, 22050, 48000).len(), 48000);
        assert_eq!(resample(&input, 22050, 22050).len(), 22050);
    }

    #[test]
    fn synthesizes_all_builtin_alarm_ringtones_safely() {
        for id in ["classic", "radar", "gentle", "digital", "morning"] {
            let (samples, rate) = alarm_ringtone_samples(id);
            assert_eq!(rate, 24_000);
            assert!(samples.len() > 24_000, "ringtone {id} terlalu pendek");
            assert!(samples.iter().all(|x| x.is_finite() && x.abs() <= 1.0));
        }
    }

    #[test]
    fn pomodoro_chime_synthesizes_clean_audio_for_all_phases() {
        for kind in [
            PomodoroChimeKind::Start,
            PomodoroChimeKind::FocusDone,
            PomodoroChimeKind::BreakDone,
            PomodoroChimeKind::CycleDone,
        ] {
            let (samples, rate) = pomodoro_chime_samples(kind);
            assert_eq!(rate, 24_000);
            assert!(!samples.is_empty());
            assert!(samples.iter().all(|x| x.is_finite() && x.abs() <= 1.0));
        }
    }

    #[test]
    fn bounds_custom_wav_rate_and_duration() {
        assert!(bound_custom_wav(vec![0.1; 100], 1, 5).is_none());
        assert!(bound_custom_wav(vec![0.1; 100], 500_000, 5).is_none());
        assert!(bound_custom_wav(vec![], 44_100, 5).is_none());
        let (clipped, rate) = bound_custom_wav(vec![0.25; 48_000 * 10], 48_000, 3).unwrap();
        assert_eq!(rate, 48_000);
        assert_eq!(clipped.len(), 48_000 * 3);
        assert_eq!(projected_resampled_len(100, 0, 48_000), None);
        assert!(projected_resampled_len(65_536, 1, 48_000).unwrap() > MAX_RESAMPLED_SAMPLES);
        assert!(
            projected_resampled_len(48_000 * 10, 48_000, 48_000).unwrap() <= MAX_RESAMPLED_SAMPLES
        );
    }
}
