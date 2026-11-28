//! Tangkap audio mikrofon dengan cpal (WASAPI di Windows).

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, Stream, StreamConfig};
use serde::Serialize;
use std::sync::mpsc::Sender;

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

    let supported = device
        .default_input_config()
        .map_err(|e| format!("Mikrofon tidak bisa dibuka: {e}"))?;
    let format = supported.sample_format();
    let config: StreamConfig = supported.config();
    let channels = config.channels as usize;
    let rate = config.sample_rate;

    let stream = match format {
        SampleFormat::F32 => build::<f32>(&device, &config, channels, tx),
        SampleFormat::I16 => build::<i16>(&device, &config, channels, tx),
        SampleFormat::U16 => build::<u16>(&device, &config, channels, tx),
        SampleFormat::I32 => build::<i32>(&device, &config, channels, tx),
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
    })
}

fn build<T>(
    device: &cpal::Device,
    config: &StreamConfig,
    channels: usize,
    tx: Sender<Vec<f32>>,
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
        |e| log::warn!("mikrofon: {e}"),
        None,
    )
}
