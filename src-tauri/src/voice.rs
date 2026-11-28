//! Suara Jarvis: Piper (piper.exe) menyusun ucapan, cpal memutarnya.
//!
//! piper.exe dibiarkan hidup di latar belakang dengan `--output_dir`: setiap baris
//! teks di stdin menghasilkan satu file WAV dan path-nya dicetak di stdout. Model
//! suara cukup dimuat sekali, jadi balasan berikutnya langsung terdengar.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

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
    /// True selama audio sedang diputar; telinga mengabaikan mikrofon saat ini.
    playing: AtomicBool,
}

impl Voice {
    pub fn is_playing(&self) -> bool {
        self.playing.load(Ordering::Relaxed)
    }
}

/// Suara siap dipakai: mesin Piper dan model suara (.onnx + .onnx.json) sudah diunduh.
pub fn ready(app: &AppHandle, s: &Settings) -> bool {
    models::is_installed(app, models::PIPER.key) && models::is_installed(app, &s.voice)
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
        if s.voice_enabled && ready(&app, &s) {
            let voice = app.state::<Voice>();
            let mut guard = voice.piper.lock().unwrap();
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
fn synthesize(app: &AppHandle, s: &Settings, text: &str) -> Result<PathBuf, String> {
    let voice = app.state::<Voice>();
    let mut guard = voice.piper.lock().unwrap();
    let line = text.replace(['\r', '\n'], " ");
    let mut last_err = String::new();
    for _ in 0..2 {
        let piper = ensure(app, s, &mut guard)?;
        let result = (|| -> Result<PathBuf, String> {
            writeln!(piper.stdin, "{line}").map_err(|e| e.to_string())?;
            piper.stdin.flush().map_err(|e| e.to_string())?;
            // Piper yang macet tidak boleh menahan Jarvis selamanya.
            let timeout = SYNTH_BASE + SYNTH_PER_CHAR * line.chars().count() as u32;
            match piper.lines.recv_timeout(timeout) {
                Ok(out) => Ok(PathBuf::from(out.trim())),
                Err(RecvTimeoutError::Timeout) => Err("Piper tidak menjawab".into()),
                Err(RecvTimeoutError::Disconnected) => Err("Piper berhenti".into()),
            }
        })();
        match result {
            Ok(p) => return Ok(p),
            Err(e) => {
                last_err = e;
                *guard = None;
            }
        }
    }
    Err(format!("Piper gagal menyusun suara: {last_err}"))
}

/// Ucapkan teks dan tunggu sampai selesai. Berhenti lebih awal kalau `alive()` jadi false.
pub fn speak(app: &AppHandle, text: &str, alive: impl Fn() -> bool) -> Result<(), String> {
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
    alive: impl Fn() -> bool,
) -> Result<(), String> {
    if !s.voice_enabled || text.trim().is_empty() {
        return Ok(());
    }
    if !ready(app, s) {
        return Err("Suara Piper belum diunduh".into());
    }
    let wav = synthesize(app, s, text)?;
    let audio = read_wav(&wav);
    let _ = std::fs::remove_file(&wav);
    let (samples, rate) = audio?;
    if !alive() {
        return Ok(());
    }
    let voice = app.state::<Voice>();
    voice.playing.store(true, Ordering::Relaxed);
    let result = play(&samples, rate, s.voice_volume as f32 / 100.0, &alive);
    // Beri jeda kecil agar gema terakhir tidak tertangkap mikrofon.
    std::thread::sleep(Duration::from_millis(150));
    voice.playing.store(false, Ordering::Relaxed);
    result
}

/// Baca WAV PCM 16-bit (keluaran Piper) menjadi mono f32.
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
            if bits != 16 {
                return Err(format!("WAV {bits}-bit belum didukung"));
            }
            let end = (body + size).min(bytes.len());
            let frame = 2 * channels as usize;
            let samples = bytes[body..end]
                .chunks_exact(frame)
                .map(|f| i16::from_le_bytes([f[0], f[1]]) as f32 / 32768.0)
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

fn play(samples: &[f32], rate: u32, volume: f32, alive: &impl Fn() -> bool) -> Result<(), String> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or("Speaker tidak ditemukan")?;
    let supported = device
        .default_output_config()
        .map_err(|e| format!("Speaker tidak bisa dibuka: {e}"))?;
    let format = supported.sample_format();
    let config: StreamConfig = supported.config();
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
    stream
        .play()
        .map_err(|e| format!("Speaker gagal memutar: {e}"))?;

    // Tunggu sampai habis (ditambah sisa buffer perangkat) atau sesi dibatalkan.
    // Kalau speaker dicabut/berganti di tengah jalan, stream berhenti memanggil kita:
    // jangan menunggu selamanya (mikrofon diabaikan selama Jarvis bicara).
    let length = Duration::from_secs_f64(audio.len() as f64 / config.sample_rate.max(1) as f64);
    let deadline = std::time::Instant::now() + length + Duration::from_secs(2);
    while pos.load(Ordering::Relaxed) < audio.len() && alive() {
        if failed.load(Ordering::Relaxed) {
            return Err("Speaker terputus saat Jarvis bicara".into());
        }
        if std::time::Instant::now() > deadline {
            return Err("Speaker berhenti memutar suara".into());
        }
        std::thread::sleep(Duration::from_millis(30));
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
        move |e| {
            log::warn!("speaker: {e}");
            failed.store(true, Ordering::Relaxed);
        },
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
    fn resamples_length() {
        let input = vec![0.0; 22050];
        assert_eq!(resample(&input, 22050, 48000).len(), 48000);
        assert_eq!(resample(&input, 22050, 22050).len(), 22050);
    }
}
