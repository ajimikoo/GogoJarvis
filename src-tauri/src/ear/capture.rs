//! Tangkap audio mikrofon dengan cpal (WASAPI di Windows).

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, Stream, StreamConfig};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;

use super::resample::to_mono;

#[derive(Debug, Clone, Serialize)]
pub struct MicInfo {
    pub id: String,
    pub name: String,
    pub is_default: bool,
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
            Some(MicInfo {
                is_default: Some(&id) == default_id.as_ref(),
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
    /// ID perangkat yang dibuka, untuk mendeteksi perubahan mikrofon default Windows.
    pub id: Option<String>,
    /// Diset saat WASAPI melapor error (mis. mikrofon dicabut, headset Bluetooth putus).
    failed: Arc<AtomicBool>,
}

impl Mic {
    /// True kalau stream sudah mati dan mikrofon harus dibuka ulang.
    pub fn failed(&self) -> bool {
        self.failed.load(Ordering::Relaxed)
    }
}

/// ID mikrofon default Windows saat ini.
pub fn default_id() -> Option<String> {
    cpal::default_host()
        .default_input_device()
        .and_then(|d| d.id().ok())
        .map(|id| id.to_string())
}

/// Buka mikrofon (`id` dari pengaturan, atau default Windows). Setiap potongan
/// audio dikirim ke `tx` sebagai mono f32 pada sample rate perangkat.
pub fn open(id: Option<&str>, tx: Sender<Vec<f32>>) -> Result<Mic, String> {
    let host = cpal::default_host();
    let chosen = id
        .and_then(|id| id.parse().ok())
        .and_then(|id| host.device_by_id(&id));
    let device = chosen
        .or_else(|| host.default_input_device())
        .ok_or("Mikrofon tidak ditemukan. Sambungkan mikrofon lalu coba lagi.")?;
    let name = device
        .description()
        .map(|d| d.name().to_string())
        .unwrap_or_else(|_| "Mikrofon".into());
    let device_id = device.id().ok().map(|id| id.to_string());
    let failed = Arc::new(AtomicBool::new(false));

    let supported = device
        .default_input_config()
        .map_err(|e| format!("Mikrofon tidak bisa dibuka: {e}"))?;
    let format = supported.sample_format();
    let config: StreamConfig = supported.config();
    let channels = config.channels as usize;
    let rate = config.sample_rate;

    let stream = match format {
        SampleFormat::F32 => build::<f32>(&device, &config, channels, tx.clone(), failed.clone()),
        SampleFormat::I16 => build::<i16>(&device, &config, channels, tx.clone(), failed.clone()),
        SampleFormat::U16 => build::<u16>(&device, &config, channels, tx.clone(), failed.clone()),
        SampleFormat::I32 => build::<i32>(&device, &config, channels, tx.clone(), failed.clone()),
        other => return Err(format!("Format audio {other:?} belum didukung")),
    }
    .map_err(|e| format!("Mikrofon tidak bisa dibuka: {e}"))?;
    stream
        .play()
        .map_err(|e| format!("Mikrofon tidak bisa mulai merekam: {e}"))?;

    Ok(Mic {
        _stream: stream,
        rate,
        name,
        id: device_id,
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

fn build<T>(
    device: &cpal::Device,
    config: &StreamConfig,
    channels: usize,
    tx: Sender<Vec<f32>>,
    failed: Arc<AtomicBool>,
) -> Result<Stream, cpal::Error>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    device.build_input_stream::<T, _, _>(
        *config,
        move |data: &[T], _| {
            let samples: Vec<f32> = data.iter().map(|&s| f32::from_sample_(s)).collect();
            let _ = tx.send(to_mono(&samples, channels));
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
}
