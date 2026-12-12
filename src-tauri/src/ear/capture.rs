//! Tangkap audio mikrofon dengan cpal (WASAPI di Windows).

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, InputCallbackInfo, SampleFormat, SizedSample, Stream, StreamConfig};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Serialize)]
pub struct MicInfo {
    pub id: String,
    pub name: String,
    pub is_default: bool,
    pub is_headset: bool,
}

/// True bila nama perangkat input menandakan mikrofon headset/earphone eksternal
/// (bukan perangkat virtual/loopback seperti Stereo Mix).
pub fn is_headset_mic(name: &str) -> bool {
    let n = name.to_lowercase();
    const EXCLUDE: &[&str] = &[
        "stereo mix",
        "what u hear",
        "loopback",
        "cable output",
        "virtual",
        "voicemeeter",
        "wave out",
    ];
    if EXCLUDE.iter().any(|k| n.contains(k)) {
        return false;
    }
    const HEADSET: &[&str] = &[
        "headset",
        "hands-free",
        "handsfree",
        "hand-free",
        "headphone",
        "earphone",
        "earbud",
        "airpods",
        "buds",
        "external mic",
        "jack mic",
        "bluetooth",
    ];
    HEADSET.iter().any(|k| n.contains(k))
}

fn device_name(device: &cpal::Device) -> String {
    device
        .description()
        .map(|d| d.name().to_string())
        .unwrap_or_else(|_| "Mikrofon".into())
}

fn is_supported_format(fmt: SampleFormat) -> bool {
    matches!(
        fmt,
        SampleFormat::F32
            | SampleFormat::I16
            | SampleFormat::U16
            | SampleFormat::I32
            | SampleFormat::U32
            | SampleFormat::I8
            | SampleFormat::U8
            | SampleFormat::F64
    )
}

fn pick_config(device: &cpal::Device) -> Result<cpal::SupportedStreamConfig, String> {
    if let Some(cfg) = device
        .default_input_config()
        .ok()
        .filter(|c| is_supported_format(c.sample_format()))
    {
        return Ok(cfg);
    }
    let configs = device
        .supported_input_configs()
        .map_err(|e| crate::i18n::trf("mic_open_failed", &[("detail", &e.to_string())]))?;
    for range in configs {
        if !is_supported_format(range.sample_format()) {
            continue;
        }
        let cfg = if range.contains_rate(16_000) {
            range.with_sample_rate(16_000)
        } else if range.contains_rate(48_000) {
            range.with_sample_rate(48_000)
        } else {
            range.with_max_sample_rate()
        };
        return Ok(cfg);
    }
    Err("Format audio mikrofon belum didukung".into())
}

fn preferred_device(host: &cpal::Host) -> Option<cpal::Device> {
    let default = host.default_input_device();
    if default
        .as_ref()
        .is_some_and(|d| is_headset_mic(&device_name(d)) && pick_config(d).is_ok())
    {
        return default;
    }
    if let Ok(devices) = host.input_devices() {
        for dev in devices {
            if is_headset_mic(&device_name(&dev)) && pick_config(&dev).is_ok() {
                return Some(dev);
            }
        }
    }
    default
}

pub fn list() -> Vec<MicInfo> {
    let host = cpal::default_host();
    let default_id = host
        .default_input_device()
        .and_then(|d| d.id().ok())
        .map(|id| id.to_string());
    let Ok(devices) = host.input_devices() else {
        return Vec::new();
    };
    devices
        .filter_map(|d| {
            let id = d.id().ok()?.to_string();
            let name = d
                .description()
                .map(|desc| desc.name().to_string())
                .unwrap_or_else(|_| id.clone());
            let is_headset = is_headset_mic(&name);
            Some(MicInfo {
                is_default: Some(&id) == default_id.as_ref(),
                is_headset,
                id,
                name,
            })
        })
        .collect()
}

/// Mikrofon yang sedang merekam. Stream berhenti saat nilai ini di-drop.
pub struct Mic {
    _stream: Stream,
    pub rate: u32,
    pub name: String,
    /// ID perangkat yang dibuka, untuk mendeteksi perubahan mikrofon default/headset Windows.
    pub id: Option<String>,
    /// ID perangkat prioritas saat `open` dipanggil (dipakai sebagai baseline pemantau).
    pub preferred_id: Option<String>,
    /// Diset saat WASAPI melapor error (mis. mikrofon dicabut, headset Bluetooth putus).
    failed: Arc<AtomicBool>,
}

impl Mic {
    /// True kalau stream sudah mati dan mikrofon harus dibuka ulang.
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }
}

/// ID mikrofon yang diprioritaskan saat mode otomatis: headset aktif bila ada, lalu default Windows.
pub fn preferred_id() -> Option<String> {
    let host = cpal::default_host();
    preferred_device(&host)
        .and_then(|d| d.id().ok())
        .map(|id| id.to_string())
}

/// True bila perangkat dengan `id` saat ini tersambung dan memiliki konfigurasi input valid.
pub fn has_device(id: &str) -> bool {
    let host = cpal::default_host();
    id.parse()
        .ok()
        .and_then(|parsed| host.device_by_id(&parsed))
        .is_some_and(|d| pick_config(&d).is_ok())
}

/// Buka mikrofon (`id` dari pengaturan, atau otomatis: headset aktif lalu default Windows).
/// Setiap potongan audio dikirim ke `tx` bersama waktu tangkapnya (mono f32 pada sample rate perangkat).
pub fn open(id: Option<&str>, tx: Sender<(Instant, Vec<f32>)>) -> Result<Mic, String> {
    let host = cpal::default_host();
    let mut candidates: Vec<cpal::Device> = Vec::new();
    let mut resolved_preferred = None;
    if let Some(wanted) = id {
        if let Some(dev) = wanted.parse().ok().and_then(|id| host.device_by_id(&id)) {
            candidates.push(dev);
        }
    } else if let Some(dev) = preferred_device(&host) {
        resolved_preferred = dev.id().ok().map(|id| id.to_string());
        candidates.push(dev);
    }
    if let Some(default) = host.default_input_device() {
        let def_id = default.id().ok().map(|id| id.to_string());
        let already = candidates
            .iter()
            .any(|c| c.id().ok().map(|id| id.to_string()) == def_id);
        if !already {
            candidates.push(default);
        }
    }
    if candidates.is_empty() {
        return Err(crate::i18n::tr("mic_not_found"));
    }
    let mut last_err = String::new();
    for (i, device) in candidates.iter().enumerate() {
        match open_device(device, tx.clone(), resolved_preferred.clone()) {
            Ok(mic) => return Ok(mic),
            Err(e) => {
                if i + 1 < candidates.len() {
                    log::warn!(
                        "mikrofon {} gagal dibuka ({e}), mencoba cadangan",
                        device_name(device)
                    );
                }
                last_err = e;
            }
        }
    }
    Err(last_err)
}

fn open_device(
    device: &cpal::Device,
    tx: Sender<(Instant, Vec<f32>)>,
    preferred_id: Option<String>,
) -> Result<Mic, String> {
    let name = device_name(device);
    let device_id = device.id().ok().map(|id| id.to_string());
    let failed = Arc::new(AtomicBool::new(false));

    let supported = pick_config(device)?;
    let format = supported.sample_format();
    let config: StreamConfig = supported.config();
    let channels = config.channels as usize;
    let rate = config.sample_rate;

    let stream = match format {
        SampleFormat::F32 => build::<f32>(device, &config, channels, tx, failed.clone()),
        SampleFormat::I16 => build::<i16>(device, &config, channels, tx, failed.clone()),
        SampleFormat::U16 => build::<u16>(device, &config, channels, tx, failed.clone()),
        SampleFormat::I32 => build::<i32>(device, &config, channels, tx, failed.clone()),
        SampleFormat::U32 => build::<u32>(device, &config, channels, tx, failed.clone()),
        SampleFormat::I8 => build::<i8>(device, &config, channels, tx, failed.clone()),
        SampleFormat::U8 => build::<u8>(device, &config, channels, tx, failed.clone()),
        SampleFormat::F64 => build::<f64>(device, &config, channels, tx, failed.clone()),
        other => {
            return Err(crate::i18n::trf(
                "mic_unsupported_format",
                &[("format", &format!("{other:?}"))],
            ))
        }
    }
    .map_err(|e| crate::i18n::trf("mic_open_failed", &[("detail", &e.to_string())]))?;
    stream
        .play()
        .map_err(|e| crate::i18n::trf("mic_start_failed", &[("detail", &e.to_string())]))?;

    Ok(Mic {
        _stream: stream,
        rate,
        name,
        id: device_id,
        preferred_id,
        failed,
    })
}

/// Tangani error stream cpal (`label` untuk log, mis. `"mikrofon"` / `"speaker"`).
/// Buffer underrun/overrun (`Xrun`) bersifat sementara (sering muncul saat stream
/// WASAPI baru dibuka); stream tetap berjalan, jadi jangan dianggap putus.
pub(crate) fn handle_stream_error(label: &str, err: &cpal::Error, failed: &AtomicBool) {
    if err.kind() == cpal::ErrorKind::Xrun {
        log::debug!("{label} xrun (diabaikan): {err}");
        return;
    }
    log::warn!("{label}: {err}");
    failed.store(true, Ordering::Relaxed);
}

/// Konversi waktu rekam CPAL (`capture`) ke domain `std::time::Instant` yang dipakai aktivasi.
fn capture_instant(now: Instant, info: &InputCallbackInfo) -> Instant {
    let ts = info.timestamp();
    let lag = ts
        .callback
        .duration_since(ts.capture)
        .min(Duration::from_secs(2));
    now.checked_sub(lag).unwrap_or(now)
}

fn build<T>(
    device: &cpal::Device,
    config: &StreamConfig,
    channels: usize,
    tx: Sender<(Instant, Vec<f32>)>,
    failed: Arc<AtomicBool>,
) -> Result<Stream, cpal::Error>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    device.build_input_stream::<T, _, _>(
        *config,
        move |data: &[T], info: &InputCallbackInfo| {
            let captured_at = capture_instant(Instant::now(), info);
            // Satu alokasi saja: konversi dan penggabungan kanal dilakukan sekali jalan.
            let mono: Vec<f32> = if channels <= 1 {
                data.iter().map(|&s| f32::from_sample_(s)).collect()
            } else {
                data.chunks(channels)
                    .map(|frame| {
                        frame.iter().map(|&s| f32::from_sample_(s)).sum::<f32>()
                            / frame.len() as f32
                    })
                    .collect()
            };
            let _ = tx.send((captured_at, mono));
        },
        move |e| handle_stream_error("mikrofon", &e, &failed),
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xrun_does_not_mark_mic_failed() {
        let failed = AtomicBool::new(false);
        handle_stream_error(
            "mikrofon",
            &cpal::Error::from(cpal::ErrorKind::Xrun),
            &failed,
        );
        assert!(!failed.load(Ordering::Relaxed));
    }

    #[test]
    fn fatal_error_marks_mic_failed() {
        let failed = AtomicBool::new(false);
        handle_stream_error(
            "mikrofon",
            &cpal::Error::from(cpal::ErrorKind::DeviceNotAvailable),
            &failed,
        );
        assert!(failed.load(Ordering::Relaxed));
    }

    #[test]
    fn recognizes_headset_microphones() {
        assert!(is_headset_mic("Headset (WH-1000XM5 Hands-Free)"));
        assert!(is_headset_mic("External Mic (Realtek(R) Audio)"));
        assert!(is_headset_mic("Jack Mic (Realtek Audio)"));
        assert!(is_headset_mic("AirPods Pro Hands-Free AG Audio"));
        assert!(!is_headset_mic("Microphone Array (Realtek(R) Audio)"));
        assert!(!is_headset_mic("Stereo Mix (Realtek(R) Audio)"));
        assert!(!is_headset_mic("Virtual Headset Loopback"));
    }
}
