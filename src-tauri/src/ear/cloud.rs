//! Speech-to-text di cloud lewat Groq (Whisper large-v3-turbo).
//!
//! Paling ringan untuk PC: tidak ada model Whisper di RAM dan tidak ada beban CPU.
//! Yang dikirim hanya potongan audio perintah setelah wake word "Hey Jarvis"
//! (atau Ctrl+Space), bukan suara sepanjang hari.

use std::time::Duration;

use serde::Deserialize;

use super::transcriber::{clean, is_hallucination, NO_SPEECH};

const URL: &str = "https://api.groq.com/openai/v1/audio/transcriptions";
const MODEL: &str = "whisper-large-v3-turbo";

#[derive(Deserialize)]
struct Verbose {
    #[serde(default)]
    text: String,
    #[serde(default)]
    segments: Option<Vec<Segment>>,
}

#[derive(Deserialize)]
struct Segment {
    #[serde(default)]
    text: String,
    #[serde(default)]
    no_speech_prob: f32,
}

/// Pesan yang langsung ditampilkan di overlay kalau gagal.
pub fn transcribe(audio: &[f32], language: &str) -> Result<String, String> {
    let Some(key) = crate::brain::api_key("groq") else {
        return Err(
            "Isi API key Groq di Pengaturan > AI dulu, untuk pengenalan suara cloud.".into(),
        );
    };
    tauri::async_runtime::block_on(send(audio, language, &key))
}

async fn send(audio: &[f32], language: &str, key: &str) -> Result<String, String> {
    let file = reqwest::multipart::Part::bytes(wav(audio))
        .file_name("perintah.wav")
        .mime_str("audio/wav")
        .map_err(|e| e.to_string())?;
    let mut form = reqwest::multipart::Form::new()
        .part("file", file)
        .text("model", MODEL)
        .text("response_format", "verbose_json")
        .text("temperature", "0");
    if language != "auto" {
        form = form.text("language", language.to_string());
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())?;
    let res = client
        .post(URL)
        .bearer_auth(key)
        .multipart(form)
        .send()
        .await
        .map_err(|e| {
            log::warn!("groq stt: {e}");
            "Tidak bisa menghubungi Groq. Periksa koneksi internet.".to_string()
        })?;
    let status = res.status();
    let body = res.text().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        log::warn!("groq stt {status}: {body}");
        return Err(match status.as_u16() {
            401 | 403 => "API key Groq ditolak. Periksa kuncinya di Pengaturan > AI.".into(),
            429 => "Batas pemakaian Groq tercapai. Coba lagi sebentar lagi.".into(),
            _ => format!("Pengenalan suara Groq gagal ({status})."),
        });
    }
    let v: Verbose = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    Ok(pick_text(v))
}

/// Buang segmen yang kemungkinan besar hening/bising, lalu halusinasi umum.
fn pick_text(v: Verbose) -> String {
    let raw = match v.segments {
        Some(segs) => segs
            .into_iter()
            .filter(|s| s.no_speech_prob <= NO_SPEECH)
            .map(|s| s.text)
            .collect::<Vec<_>>()
            .join(" "),
        None => v.text,
    };
    let text = clean(&raw);
    if is_hallucination(&text) {
        String::new()
    } else {
        text
    }
}

/// WAV PCM 16-bit mono 16 kHz.
fn wav(audio: &[f32]) -> Vec<u8> {
    let data_len = (audio.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes()); // PCM
    out.extend_from_slice(&1u16.to_le_bytes()); // mono
    out.extend_from_slice(&16_000u32.to_le_bytes());
    out.extend_from_slice(&32_000u32.to_le_bytes()); // byte rate
    out.extend_from_slice(&2u16.to_le_bytes()); // block align
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in audio {
        let v = (s.clamp(-1.0, 1.0) * i16::MAX as f32) as i16;
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_header() {
        let w = wav(&[0.0, 1.0, -1.0]);
        assert_eq!(w.len(), 44 + 6);
        assert_eq!(&w[0..4], b"RIFF");
        assert_eq!(&w[44..46], &0i16.to_le_bytes());
        assert_eq!(&w[46..48], &i16::MAX.to_le_bytes());
    }

    #[test]
    fn filters_silent_segments() {
        let v: Verbose = serde_json::from_str(
            r#"{"text":"x","segments":[
                {"text":" Hey Jarvis, buka Chrome.","no_speech_prob":0.01},
                {"text":" Terima kasih.","no_speech_prob":0.9}]}"#,
        )
        .unwrap();
        assert_eq!(pick_text(v), "Hey Jarvis, buka Chrome.");
        let v: Verbose =
            serde_json::from_str(r#"{"text":" Terima kasih.","segments":[]}"#).unwrap();
        assert_eq!(pick_text(v), "");
    }
}
