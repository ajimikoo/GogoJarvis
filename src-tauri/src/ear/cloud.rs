//! Speech-to-text di cloud: Groq (Whisper large-v3-turbo) atau Gemini (audio ke model flash).
//!
//! Paling ringan untuk PC: tidak ada model Whisper di RAM dan tidak ada beban CPU.
//! Yang dikirim hanya potongan audio perintah setelah wake word "Hey Jarvis"
//! (atau Ctrl+Space), bukan suara sepanjang hari.

use std::time::Duration;

use serde::Deserialize;

use super::transcriber::{clean, is_hallucination, is_prompt_echo, NO_SPEECH};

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

/// Mesin pengenalan suara yang benar-benar dipakai.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Engine {
    Groq,
    Gemini,
    Local,
}

/// Pilihan di Pengaturan → mesin. "auto": Groq kalau ada key-nya (paling cepat),
/// lalu Gemini, lalu Whisper lokal.
pub fn engine(stt: &str) -> Engine {
    engine_with(stt, |p| crate::brain::api_key(p).is_some())
}

pub fn engine_with(stt: &str, has_key: impl Fn(&str) -> bool) -> Engine {
    match stt {
        "groq" => Engine::Groq,
        "gemini" => Engine::Gemini,
        "local" => Engine::Local,
        _ if has_key("groq") => Engine::Groq,
        _ if has_key("gemini") => Engine::Gemini,
        _ => Engine::Local,
    }
}

/// Pesan yang langsung ditampilkan di overlay kalau gagal.
pub fn transcribe(
    engine: Engine,
    audio: &[f32],
    settings: &crate::settings::Settings,
) -> Result<String, String> {
    let language = settings.language.as_str();
    match engine {
        Engine::Gemini => {
            let Some(key) = crate::brain::api_key("gemini") else {
                return Err(
                    crate::i18n::text(&settings.ui_language, "ear_need_cloud_or_local").into(),
                );
            };
            tauri::async_runtime::block_on(send_gemini(audio, settings, &key))
        }
        Engine::Groq => {
            let Some(key) = crate::brain::api_key("groq") else {
                return Err(
                    crate::i18n::text(&settings.ui_language, "ear_need_cloud_or_local").into(),
                );
            };
            let prompt = (audio.len() >= 16_000)
                .then(|| crate::settings::format_stt_prompt(settings))
                .flatten();
            let res =
                tauri::async_runtime::block_on(send(audio, language, prompt.as_deref(), &key));
            if res.is_err() && settings.stt == "auto" {
                if let Some(gem_key) = crate::brain::api_key("gemini") {
                    log::warn!("STT Groq error; falling back to Gemini");
                    return tauri::async_runtime::block_on(send_gemini(audio, settings, &gem_key));
                }
            }
            res
        }
        Engine::Local => {
            Err(crate::i18n::text(&settings.ui_language, "ear_need_cloud_or_local").into())
        }
    }
}

/// Gemini: kirim WAV sebagai inline_data, minta transkrip kata per kata.
async fn send_gemini(
    audio: &[f32],
    settings: &crate::settings::Settings,
    key: &str,
) -> Result<String, String> {
    let model = if settings.ai_provider == "gemini" && !settings.ai_model.is_empty() {
        settings.ai_model.clone()
    } else {
        match crate::brain::provider("gemini") {
            Some(p) => crate::brain::resolved_default(&p, key).await,
            None => "gemini-3.8-flash".into(),
        }
    };
    if !is_valid_gemini_model(&model) {
        return Err("Nama model Gemini tidak valid.".into());
    }
    let lang = match settings.language.as_str() {
        "en" => "bahasa Inggris",
        "id" => "Bahasa Indonesia",
        _ => "bahasa yang diucapkan",
    };
    let prompt_hint = if audio.len() >= 16_000 {
        let terms = crate::settings::effective_glossary_terms(settings);
        (!terms.is_empty()).then(|| {
            format!(
                "Daftar ejaan istilah/nama bila terdengar: {}",
                terms.join(", ")
            )
        })
    } else {
        None
    };
    let glossary_note = prompt_hint
        .as_deref()
        .map(|hint| format!(" {hint}."))
        .unwrap_or_default();
    let make_body = |with_thinking: bool| {
        let mut cfg = serde_json::json!({"temperature": 0, "maxOutputTokens": 1024});
        if with_thinking {
            cfg["thinkingConfig"] = serde_json::json!({"thinkingBudget": 0});
        }
        serde_json::json!({
            "contents": [{"parts": [
                {"text": format!(
                    "Transkripsikan ucapan dalam audio ini kata per kata dalam {lang}. \
                     Ini perintah suara untuk asisten komputer. Tulis HANYA transkripnya, tanpa \
                     komentar, tanpa tanda kutip. Kalau tidak ada ucapan yang jelas, jawab kosong.{glossary_note}"
                )},
                {"inline_data": {"mime_type": "audio/wav", "data": base64(&wav(audio))}}
            ]}],
            "generationConfig": cfg
        })
    };
    let url =
        format!("https://generativelanguage.googleapis.com/v1beta/models/{model}:generateContent");
    let send = |with_thinking: bool| {
        let url = url.clone();
        let body = make_body(with_thinking).to_string();
        async move {
            crate::net::client()
                .post(url)
                .timeout(Duration::from_secs(15))
                .header("x-goog-api-key", key)
                .header("content-type", "application/json")
                .body(body)
                .send()
                .await
                .map_err(|e| {
                    log::warn!("gemini stt: {e}");
                    crate::i18n::trf("stt_unreachable", &[("provider", "Gemini")])
                })
        }
    };
    let mut res = send(true).await?;
    let mut status = res.status();
    let mut text = res.text().await.map_err(|e| e.to_string())?;
    if status.as_u16() == 400 && text.to_lowercase().contains("thinking") {
        // Model Gemini lama belum mendukung thinkingConfig: ulang sekali tanpa field itu.
        res = send(false).await?;
        status = res.status();
        text = res.text().await.map_err(|e| e.to_string())?;
    }
    if !status.is_success() {
        log::warn!("gemini stt {status} ({model})");
        return Err(match status.as_u16() {
            400 if text.to_lowercase().contains("api key") => {
                crate::i18n::trf("stt_key_rejected", &[("provider", "Gemini")])
            }
            401 | 403 => crate::i18n::trf("stt_key_rejected", &[("provider", "Gemini")]),
            404 => crate::i18n::trf(
                "stt_model_missing",
                &[("model", &model), ("provider", "Gemini")],
            ),
            429 => crate::i18n::trf("ai_quota", &[("provider", "Gemini")]),
            _ => crate::i18n::trf(
                "stt_failed",
                &[("provider", "Gemini"), ("status", &status.to_string())],
            ),
        });
    }
    let v: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    Ok(gemini_text(&v, prompt_hint.as_deref()))
}

/// Gabungkan teks jawaban Gemini, lalu buang halusinasi umum dan pantulan prompt kamus.
fn gemini_text(v: &serde_json::Value, prompt_hint: Option<&str>) -> String {
    let raw: String = v
        .pointer("/candidates/0/content/parts")
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        // Bagian "thought" (model berpikir) bukan transkrip.
        .filter(|p| p.get("thought").and_then(serde_json::Value::as_bool) != Some(true))
        .filter_map(|p| p.get("text").and_then(serde_json::Value::as_str))
        .collect::<Vec<_>>()
        .join(" ");
    let text = clean(raw.trim().trim_matches(['"', '“', '”']));
    if is_hallucination(&text) || is_prompt_echo(&text, prompt_hint) {
        String::new()
    } else {
        text
    }
}

/// Base64 standar (tanpa crate tambahan).
fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            chunk.get(1).copied().unwrap_or(0),
            chunk.get(2).copied().unwrap_or(0),
        ];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

async fn send(
    audio: &[f32],
    language: &str,
    prompt: Option<&str>,
    key: &str,
) -> Result<String, String> {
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
    if let Some(p) = prompt.map(str::trim).filter(|p| !p.is_empty()) {
        form = form.text("prompt", p.to_string());
    }
    let res = crate::net::client()
        .post(URL)
        .timeout(Duration::from_secs(15))
        .bearer_auth(key)
        .multipart(form)
        .send()
        .await
        .map_err(|e| {
            log::warn!("groq stt: {e}");
            crate::i18n::trf("stt_unreachable", &[("provider", "Groq")])
        })?;
    let status = res.status();
    let body = res.text().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        log::warn!("groq stt {status}");
        return Err(match status.as_u16() {
            401 | 403 => crate::i18n::trf("stt_key_rejected", &[("provider", "Groq")]),
            429 => crate::i18n::tr("stt_quota_groq"),
            _ => crate::i18n::trf(
                "stt_failed",
                &[("provider", "Groq"), ("status", &status.to_string())],
            ),
        });
    }
    let v: Verbose = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    let out = pick_text(v);
    Ok(if is_prompt_echo(&out, prompt) {
        String::new()
    } else {
        out
    })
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

fn is_valid_gemini_model(model: &str) -> bool {
    !model.is_empty()
        && model.len() <= 96
        && model
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | ':'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_base64() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn picks_engine() {
        let none = |_: &str| false;
        let gemini_only = |p: &str| p == "gemini";
        let both = |_: &str| true;
        assert_eq!(engine_with("auto", none), Engine::Local);
        assert_eq!(engine_with("auto", gemini_only), Engine::Gemini);
        assert_eq!(engine_with("auto", both), Engine::Groq);
        assert_eq!(engine_with("gemini", both), Engine::Gemini);
        assert_eq!(engine_with("local", both), Engine::Local);
    }

    #[test]
    fn reads_gemini_reply() {
        let v = serde_json::json!({"candidates": [{"content": {"parts": [
            {"text": "berpikir…", "thought": true},
            {"text": "Hey Jarvis, buka Chrome.\n"}
        ]}}]});
        assert_eq!(gemini_text(&v, None), "Hey Jarvis, buka Chrome.");

        let hint = Some("Daftar ejaan istilah/nama bila terdengar: Budi, GogoJarvis, Rust");
        let echoed = serde_json::json!({"candidates": [{"content": {"parts": [
            {"text": "Daftar ejaan istilah/nama bila terdengar: Budi, GogoJarvis, Rust."}
        ]}}]});
        assert_eq!(gemini_text(&echoed, hint), "");

        let single = serde_json::json!({"candidates": [{"content": {"parts": [
            {"text": "TypeScript."}
        ]}}]});
        assert_eq!(
            gemini_text(
                &single,
                Some("Daftar ejaan istilah/nama bila terdengar: TypeScript")
            ),
            "TypeScript."
        );
    }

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

    #[test]
    fn validates_gemini_model_id_for_url() {
        assert!(is_valid_gemini_model("gemini-2.5-flash"));
        assert!(is_valid_gemini_model("gemini-3.8-flash:latest"));
        assert!(!is_valid_gemini_model(""));
        assert!(!is_valid_gemini_model("gemini/evil?key=x"));
        assert!(!is_valid_gemini_model("gemini#frag"));
        assert!(!is_valid_gemini_model("../models/evil"));
    }
}
