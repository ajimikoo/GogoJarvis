//! "Otak" Jarvis: pertanyaan bebas dan perintah di luar tabel dijawab AI lewat API.
//!
//! Gemini, Groq, dan OpenRouter sama-sama punya endpoint berformat OpenAI
//! (`/chat/completions` + tool calling), jadi cukup satu klien. API key disimpan
//! di Windows Credential Manager, bukan di config.toml.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};

use crate::hands::{self, intent::Intent, Outcome};
use crate::settings::Settings;

pub(crate) const KEYRING_SERVICE: &str = "id.gogojarvis.app";
/// Percakapan dilupakan setelah diam selama ini.
const MEMORY: Duration = Duration::from_secs(300);
const MAX_HISTORY: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Provider {
    pub id: &'static str,
    pub name: &'static str,
    pub url: &'static str,
    /// Daftar model (format OpenAI `GET /models`).
    pub models_url: &'static str,
    /// Model yang dicoba dulu kalau kolom model dikosongkan. Kalau sudah tidak ada
    /// di penyedia, Jarvis memilih sendiri dari daftar model (lihat `pick_default`).
    pub default_model: &'static str,
    pub key_url: &'static str,
    /// `false` untuk penyedia lokal seperti Ollama yang tidak butuh API key.
    pub needs_key: bool,
}

pub const PROVIDERS: [Provider; 4] = [
    Provider {
        id: "gemini",
        name: "Gemini",
        url: "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions",
        models_url: "https://generativelanguage.googleapis.com/v1beta/openai/models",
        default_model: "gemini-3.8-flash",
        key_url: "https://aistudio.google.com/apikey",
        needs_key: true,
    },
    Provider {
        id: "groq",
        name: "Groq",
        url: "https://api.groq.com/openai/v1/chat/completions",
        models_url: "https://api.groq.com/openai/v1/models",
        default_model: "openai/gpt-oss-120b",
        key_url: "https://console.groq.com/keys",
        needs_key: true,
    },
    Provider {
        id: "openrouter",
        name: "OpenRouter",
        url: "https://openrouter.ai/api/v1/chat/completions",
        models_url: "https://openrouter.ai/api/v1/models",
        default_model: "google/gemini-3.8-flash",
        key_url: "https://openrouter.ai/settings/keys",
        needs_key: true,
    },
    Provider {
        id: "ollama",
        name: "Ollama",
        url: "http://localhost:11434/v1/chat/completions",
        models_url: "http://localhost:11434/v1/models",
        default_model: "llama3.2",
        key_url: "https://ollama.com/download",
        needs_key: false,
    },
];

pub fn provider(id: &str) -> Option<Provider> {
    PROVIDERS.into_iter().find(|p| p.id == id)
}

// ---------- API key ----------

fn entry(provider: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(KEYRING_SERVICE, provider).map_err(|e| e.to_string())
}

pub fn api_key(provider: &str) -> Option<String> {
    entry(provider)
        .ok()?
        .get_password()
        .ok()
        .filter(|k| !k.trim().is_empty())
}

/// Simpan API key; string kosong menghapusnya.
pub fn set_api_key(provider: &str, key: &str) -> Result<(), String> {
    let e = entry(provider)?;
    let key = key.trim();
    if key.is_empty() {
        match e.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(err) => Err(format!("API key tidak bisa dihapus: {err}")),
        }
    } else {
        e.set_password(key)
            .map_err(|err| format!("API key tidak bisa disimpan: {err}"))
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ProviderInfo {
    pub id: &'static str,
    pub name: &'static str,
    pub default_model: &'static str,
    pub key_url: &'static str,
    pub has_key: bool,
    pub needs_key: bool,
}

pub fn providers_info() -> Vec<ProviderInfo> {
    PROVIDERS
        .iter()
        .map(|p| ProviderInfo {
            id: p.id,
            name: p.name,
            default_model: p.default_model,
            key_url: p.key_url,
            has_key: !p.needs_key || api_key(p.id).is_some(),
            needs_key: p.needs_key,
        })
        .collect()
}

/// AI siap dipakai: penyedia dipilih dan (jika butuh) API key-nya ada.
pub fn configured(s: &Settings) -> bool {
    provider(&s.ai_provider).is_some_and(|p| !p.needs_key || api_key(p.id).is_some())
}

// ---------- Percakapan ----------

#[derive(Default)]
pub struct Brain {
    history: Mutex<(Vec<Value>, Option<Instant>)>,
}

impl Brain {
    fn recent(&self) -> Vec<Value> {
        let mut h = self.history.lock().unwrap();
        if h.1.is_some_and(|t| t.elapsed() > MEMORY) {
            h.0.clear();
        }
        h.0.clone()
    }

    fn remember(&self, user: &str, reply: &str) {
        let mut h = self.history.lock().unwrap();
        h.0.push(json!({"role": "user", "content": user}));
        h.0.push(json!({"role": "assistant", "content": reply}));
        let extra = h.0.len().saturating_sub(MAX_HISTORY);
        h.0.drain(..extra);
        h.1 = Some(Instant::now());
    }
}

fn system_prompt(s: &Settings) -> String {
    let now = chrono::Local::now().format("%Y-%m-%d %H:%M (%A)");
    let lang = match s.language.as_str() {
        "en" => "Reply in English.",
        "id" => "Jawab dalam Bahasa Indonesia yang santai tapi sopan.",
        _ => "Jawab dalam bahasa yang dipakai pengguna.",
    };
    format!(
        "Kamu adalah {name}, asisten suara seperti Jarvis di komputer Windows milik pengguna. \
         Jawabanmu akan dibacakan dengan suara, jadi jawab singkat (maksimal 2 kalimat), \
         tanpa markdown, tanpa daftar, tanpa emoji, tanpa URL. {lang} \
         Teks pengguna berasal dari pengenalan suara, jadi bisa ada salah dengar: tafsirkan maksud \
         yang paling masuk akal (mis. 'spotifai' = Spotify). \
         Kalau pengguna meminta aksi di komputer, SELALU panggil tool yang sesuai (boleh beberapa \
         tool berurutan untuk perintah majemuk, mis. buka Spotify lalu play_pause). \
         Untuk memutar musik/video di Spotify atau YouTube, pakai play_media. \
         Jangan pernah bilang sudah melakukan aksi tanpa memanggil tool, dan jangan mengarang hasil. \
         Kalau maksudnya tidak jelas, tanyakan balik dalam satu kalimat pendek. \
         Kalau pengguna hanya menyapa, jawab sangat singkat dan tanyakan perintahnya. Waktu sekarang: {now}.",
        name = assistant_name(&s.prefix),
    )
}

/// Nama asisten dari prefix: "Hey Jarvis" → "Jarvis".
fn assistant_name(prefix: &str) -> &str {
    prefix.split_whitespace().last().unwrap_or("Jarvis")
}

const SYSTEM_ACTIONS: &[&str] = &[
    "volume_up",
    "volume_down",
    "mute",
    "play_pause",
    "next_track",
    "previous_track",
    "show_desktop",
    "screenshot",
    "screen_off",
    "lock",
    "sleep",
    "shutdown",
    "restart",
];

fn tools(s: &Settings) -> Value {
    let mut list = vec![
        json!({"type": "function", "function": {
            "name": "open_target",
            "description": "Buka aplikasi (nama di menu Start), folder (unduhan, dokumen, gambar), situs populer, atau URL lengkap.",
            "parameters": {"type": "object", "properties": {
                "target": {"type": "string", "description": "Nama aplikasi/situs seperti diucapkan, mis. 'chrome', 'youtube', atau URL https://..."}
            }, "required": ["target"]}
        }}),
        json!({"type": "function", "function": {
            "name": "close_target",
            "description": "Tutup aplikasi (mis. 'spotify', 'chrome') atau tab/jendela yang judulnya memuat nama itu (mis. 'youtube').",
            "parameters": {"type": "object", "properties": {
                "target": {"type": "string", "description": "Nama aplikasi atau judul tab/jendela seperti diucapkan"}
            }, "required": ["target"]}
        }}),
        json!({"type": "function", "function": {
            "name": "play_media",
            "description": "Putar musik di Spotify atau video di YouTube. Spotify dibuka otomatis kalau belum jalan. Untuk YouTube, query = judul/kata kunci video (video pertama hasil pencarian diputar).",
            "parameters": {"type": "object", "properties": {
                "service": {"type": "string", "enum": ["spotify", "youtube"]},
                "query": {"type": "string", "description": "Judul lagu/video; kosongkan untuk melanjutkan musik terakhir di Spotify"}
            }, "required": ["service"]}
        }}),
        json!({"type": "function", "function": {
            "name": "web_search",
            "description": "Buka hasil pencarian Google di browser.",
            "parameters": {"type": "object", "properties": {
                "query": {"type": "string"}
            }, "required": ["query"]}
        }}),
        json!({"type": "function", "function": {
            "name": "system_action",
            "description": "Aksi sistem Windows. shutdown dan restart akan meminta konfirmasi pengguna.",
            "parameters": {"type": "object", "properties": {
                "action": {"type": "string", "enum": SYSTEM_ACTIONS}
            }, "required": ["action"]}
        }}),
    ];
    let phrases: Vec<&str> = s.commands.iter().map(|c| c.phrase.trim()).collect();
    if !phrases.is_empty() {
        list.push(json!({"type": "function", "function": {
            "name": "run_custom_command",
            "description": "Jalankan perintah buatan pengguna dari tabel perintah.",
            "parameters": {"type": "object", "properties": {
                "phrase": {"type": "string", "enum": phrases}
            }, "required": ["phrase"]}
        }}));
    }
    Value::Array(list)
}

/// Ubah satu tool call menjadi niat yang dijalankan "tangan" Jarvis.
pub fn tool_intent(name: &str, args: &Value, s: &Settings) -> Option<Intent> {
    let arg = |k: &str| {
        args.get(k)
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
    };
    match name {
        "open_target" if !arg("target").is_empty() => {
            Some(Intent::Open(arg("target").to_lowercase()))
        }
        "close_target" if !arg("target").is_empty() => {
            Some(Intent::Close(arg("target").to_lowercase()))
        }
        "play_media" => {
            let q = (!arg("query").is_empty()).then(|| arg("query").to_string());
            match arg("service").to_lowercase().as_str() {
                "spotify" => Some(Intent::PlaySpotify(q)),
                "youtube" => Some(Intent::PlayYouTube(q)),
                _ => None,
            }
        }
        "web_search" if !arg("query").is_empty() => Some(Intent::Search(arg("query").to_string())),
        "run_custom_command" => s
            .commands
            .iter()
            .position(|c| c.phrase.trim().eq_ignore_ascii_case(arg("phrase")))
            .map(Intent::User),
        "system_action" => Some(match arg("action") {
            "volume_up" => Intent::VolumeUp,
            "volume_down" => Intent::VolumeDown,
            "mute" => Intent::Mute,
            "play_pause" => Intent::PlayPause,
            "next_track" => Intent::NextTrack,
            "previous_track" => Intent::PrevTrack,
            "show_desktop" => Intent::ShowDesktop,
            "screenshot" => Intent::Screenshot,
            "screen_off" => Intent::ScreenOff,
            "lock" => Intent::Lock,
            "sleep" => Intent::Sleep,
            "shutdown" => Intent::Shutdown,
            "restart" => Intent::Restart,
            _ => return None,
        }),
        _ => None,
    }
}

/// Jawaban model: teks (boleh kosong) dan tool call (nama, argumen).
#[derive(Debug, Default, PartialEq)]
pub struct Reply {
    pub text: String,
    pub calls: Vec<(String, Value)>,
}

pub fn parse_reply(body: &Value) -> Result<Reply, String> {
    let msg = body
        .pointer("/choices/0/message")
        .ok_or("Jawaban AI kosong")?;
    let text = msg
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let calls = msg
        .get("tool_calls")
        .and_then(Value::as_array)
        .map(|calls| {
            calls
                .iter()
                .filter_map(|c| {
                    let f = c.get("function")?;
                    let name = f.get("name")?.as_str()?.to_string();
                    // `arguments` biasanya string JSON, kadang sudah objek.
                    let args = match f.get("arguments") {
                        Some(Value::String(s)) => serde_json::from_str(s).unwrap_or(Value::Null),
                        Some(v) => v.clone(),
                        None => Value::Null,
                    };
                    Some((name, args))
                })
                .collect()
        })
        .unwrap_or_default();
    Ok(Reply { text, calls })
}

/// Bersihkan sisa markdown supaya enak dibacakan.
pub fn speakable(text: &str) -> String {
    text.replace(['*', '#', '`', '_'], "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn friendly_error(p: &Provider, status: reqwest::StatusCode, body: &str, model: &str) -> String {
    let detail = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| {
            v.pointer("/error/message")
                .or_else(|| v.pointer("/0/error/message"))
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_default();
    let base = match status.as_u16() {
        400 if detail.to_lowercase().contains("api key") => format!("API key {} ditolak.", p.name),
        401 | 403 => format!(
            "API key {} ditolak. Periksa lagi di Pengaturan > Model AI.",
            p.name
        ),
        404 => format!(
            "Model “{model}” tidak ada di {}. Pilih model lain dari daftar.",
            p.name
        ),
        429 => format!(
            "Kuota {} habis atau terlalu banyak permintaan. Coba lagi sebentar lagi.",
            p.name
        ),
        500..=599 => format!("Server {} sedang bermasalah.", p.name),
        _ => format!("{} menolak permintaan ({status}).", p.name),
    };
    if !detail.is_empty() {
        log::warn!("{}: {detail}", p.name);
    }
    base
}

/// Kirim satu permintaan chat. `with_tools` = izinkan AI menjalankan aksi.
pub async fn chat(s: &Settings, messages: Vec<Value>, with_tools: bool) -> Result<Reply, String> {
    let p = provider(&s.ai_provider).ok_or("Pilih penyedia AI di Pengaturan > Model AI.")?;
    let key = if p.needs_key {
        api_key(p.id).ok_or_else(|| format!("API key {} belum diisi.", p.name))?
    } else {
        String::new()
    };
    let auto = s.ai_model.trim().is_empty();
    let model = if auto {
        resolved_default(&p, &key).await
    } else {
        s.ai_model.trim().to_string()
    };
    let tools = with_tools.then(|| tools(s));
    match send(&p, &key, &model, &messages, tools.clone()).await {
        // Model bawaan sudah dipensiunkan penyedia: pilih ulang dari daftar model, coba sekali lagi.
        Err(Failure::NotFound(_)) if auto => {
            forget_default(p.id);
            let models = list_models_with(&p, &key).await?;
            let model = pick_default(&p, &models)
                .ok_or_else(|| format!("Tidak ada model chat yang cocok di {}.", p.name))?;
            remember_default(p.id, &model);
            send(&p, &key, &model, &messages, tools)
                .await
                .map_err(Failure::message)
        }
        // Server penuh ("high demand", 503/429): tunggu sebentar dan coba lagi, lalu pindah
        // ke model cadangan supaya Jarvis tetap menjawab.
        Err(Failure::Busy(msg)) => {
            log::warn!("{} sibuk untuk {model}; mencoba lagi", p.name);
            tokio::time::sleep(Duration::from_millis(1500)).await;
            match send(&p, &key, &model, &messages, tools.clone()).await {
                Err(Failure::Busy(_)) => {
                    let models = list_models_with(&p, &key).await.unwrap_or_default();
                    let Some(backup) = pick_backup(&p, &models, &model) else {
                        return Err(msg);
                    };
                    log::warn!("{} masih sibuk; memakai {backup}", p.name);
                    send(&p, &key, &backup, &messages, tools)
                        .await
                        .map_err(Failure::message)
                }
                r => r.map_err(Failure::message),
            }
        }
        r => r.map_err(Failure::message),
    }
}

enum Failure {
    NotFound(String),
    /// Server sedang penuh: layak dicoba lagi atau dialihkan ke model lain.
    Busy(String),
    Other(String),
}

impl Failure {
    fn message(self) -> String {
        match self {
            Failure::NotFound(m) | Failure::Busy(m) | Failure::Other(m) => m,
        }
    }
}

async fn send(
    p: &Provider,
    key: &str,
    model: &str,
    messages: &[Value],
    tools: Option<Value>,
) -> Result<Reply, Failure> {
    let mut body = json!({
        "model": model,
        "messages": messages,
        "temperature": 0.2,
        // Cukup longgar untuk model yang "berpikir" dulu (Gemini 3, gpt-oss): token berpikir
        // ikut dihitung, dan batas 300 bisa membuat jawabannya kosong. Panjang jawaban
        // tetap dibatasi lewat system prompt (maksimal 2 kalimat).
        "max_tokens": 2048,
    });
    if let Some(t) = tools {
        body["tools"] = t;
    }

    let mut req = crate::net::client()
        .post(p.url)
        .timeout(Duration::from_secs(25))
        .header("content-type", "application/json")
        .header("X-Title", "Jarvis");
    if !key.is_empty() {
        req = req.bearer_auth(key);
    }
    let resp = req.body(body.to_string()).send().await.map_err(|e| {
        Failure::Other(if e.is_timeout() {
            format!("{} terlalu lama menjawab.", p.name)
        } else if !p.needs_key {
            format!(
                "Tidak bisa terhubung ke {}. Pastikan Ollama sedang berjalan.",
                p.name
            )
        } else {
            format!("Tidak bisa terhubung ke {}. Periksa internet.", p.name)
        })
    })?;
    let status = resp.status();
    let text = resp
        .text()
        .await
        .map_err(|e| Failure::Other(e.to_string()))?;
    if !status.is_success() {
        let msg = friendly_error(p, status, &text, model);
        return Err(if is_model_missing(status, &text) {
            Failure::NotFound(msg)
        } else if is_busy(status, &text) {
            Failure::Busy(msg)
        } else {
            Failure::Other(msg)
        });
    }
    let value: Value = serde_json::from_str(&text)
        .map_err(|_| Failure::Other(format!("Jawaban {} tidak bisa dibaca.", p.name)))?;
    parse_reply(&value).map_err(Failure::Other)
}

/// 404, atau 400 yang menyebut model tidak ada/tidak didukung (Gemini dan Groq kadang
/// menjawab begitu untuk model yang sudah dipensiunkan).
fn is_model_missing(status: reqwest::StatusCode, body: &str) -> bool {
    let b = body.to_lowercase();
    status.as_u16() == 404
        || (status.is_client_error()
            && b.contains("model")
            && (b.contains("not found")
                || b.contains("does not exist")
                || b.contains("not supported")
                || b.contains("no longer available")
                || b.contains("decommissioned")))
}

/// Server penuh sementara: 503, 529, atau pesan "high demand"/"overloaded".
/// 429 karena kuota habis tidak termasuk (mencoba lagi tidak akan menolong).
fn is_busy(status: reqwest::StatusCode, body: &str) -> bool {
    let b = body.to_lowercase();
    matches!(status.as_u16(), 503 | 529) || b.contains("high demand") || b.contains("overloaded")
}

// ---------- Daftar model ----------

/// Model bawaan yang sudah dicek per penyedia (selama Jarvis berjalan).
fn defaults() -> &'static std::sync::Mutex<std::collections::HashMap<&'static str, String>> {
    static D: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<&'static str, String>>,
    > = std::sync::OnceLock::new();
    D.get_or_init(Default::default)
}

fn remember_default(id: &'static str, model: &str) {
    defaults().lock().unwrap().insert(id, model.to_string());
}

fn forget_default(id: &str) {
    defaults().lock().unwrap().remove(id);
}

async fn resolved_default(p: &Provider, _key: &str) -> String {
    defaults()
        .lock()
        .unwrap()
        .get(p.id)
        .cloned()
        .unwrap_or_else(|| p.default_model.to_string())
}

/// Ambil daftar model chat dari penyedia (untuk pilihan di Pengaturan).
pub async fn list_models(provider_id: &str) -> Result<Vec<String>, String> {
    let p = provider(provider_id).ok_or("Penyedia AI tidak dikenal")?;
    let key = if p.needs_key {
        api_key(p.id).ok_or_else(|| format!("Isi API key {} dulu.", p.name))?
    } else {
        String::new()
    };
    list_models_with(&p, &key).await
}

async fn list_models_with(p: &Provider, key: &str) -> Result<Vec<String>, String> {
    let mut req = crate::net::client()
        .get(p.models_url)
        .timeout(Duration::from_secs(15));
    if !key.is_empty() {
        req = req.bearer_auth(key);
    }
    let resp = req.send().await.map_err(|_| {
        if !p.needs_key {
            format!(
                "Tidak bisa terhubung ke {}. Pastikan Ollama sedang berjalan.",
                p.name
            )
        } else {
            format!("Tidak bisa terhubung ke {}. Periksa internet.", p.name)
        }
    })?;
    let status = resp.status();
    let text = resp.text().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(friendly_error(p, status, &text, ""));
    }
    let value: Value = serde_json::from_str(&text)
        .map_err(|_| format!("Daftar model {} tidak bisa dibaca.", p.name))?;
    Ok(chat_models(p, &value))
}

/// Ambil id model chat dari jawaban `GET /models`, buang model non-chat.
fn chat_models(p: &Provider, value: &Value) -> Vec<String> {
    const NOT_CHAT: [&str; 12] = [
        "embed",
        "whisper",
        "tts",
        "image",
        "imagen",
        "veo",
        "aqa",
        "guard",
        "audio",
        "live",
        "vision-preview",
        "computer-use",
    ];
    let mut out: Vec<String> = value
        .get("data")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|m| {
            // OpenRouter: hanya model yang mendukung tool calling.
            m.get("supported_parameters")
                .and_then(Value::as_array)
                .map_or(true, |ps| ps.iter().any(|x| x == "tools"))
        })
        .filter_map(|m| m.get("id").and_then(Value::as_str))
        .map(|id| id.trim_start_matches("models/").to_string())
        .filter(|id| {
            let l = id.to_lowercase();
            !NOT_CHAT.iter().any(|w| l.contains(w))
                && (p.id != "gemini" || l.starts_with("gemini") || l.starts_with("gemma"))
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Pilih model bawaan dari daftar: yang tercatat kalau masih ada, kalau tidak
/// model "flash" Gemini terbaru yang stabil, atau pilihan aman per penyedia.
fn pick_default(p: &Provider, models: &[String]) -> Option<String> {
    if models.iter().any(|m| m == p.default_model) {
        return Some(p.default_model.to_string());
    }
    pick_backup(p, models, "")
}

/// Model cadangan yang cepat selain `not`. Kalau daftar model tidak bisa diambil,
/// pakai cadangan yang tertulis di sini.
fn pick_backup(p: &Provider, models: &[String], not: &str) -> Option<String> {
    const GEMINI_FLASH: &str = "gemini-3.8-flash";
    let models: Vec<String> = if models.is_empty() && p.id == "gemini" && not != GEMINI_FLASH {
        vec![GEMINI_FLASH.to_string()]
    } else {
        models.iter().filter(|m| *m != not).cloned().collect()
    };
    let models = &models[..];
    if p.id == "openrouter" {
        return (not != "openrouter/auto").then(|| "openrouter/auto".to_string());
    }
    if models.is_empty() {
        return None;
    }
    let stable = |m: &&String| {
        let l = m.to_lowercase();
        !["preview", "exp", "lite", "thinking", "latest", "-0", "-1"]
            .iter()
            .any(|w| l.contains(w))
    };
    match p.id {
        "gemini" => models
            .iter()
            .filter(|m| m.starts_with("gemini-") && m.ends_with("-flash"))
            .filter(stable)
            .max_by(|a, b| version(a).total_cmp(&version(b)))
            .or_else(|| models.iter().find(|m| m.contains("flash")))
            .cloned(),
        // llama-3.3-70b-versatile dimatikan Groq pada 16-08-2026; penggantinya gpt-oss-120b.
        "groq" => [
            "gpt-oss-120b",
            "gpt-oss",
            "qwen",
            "llama-4",
            "versatile",
            "llama",
        ]
        .iter()
        .find_map(|w| models.iter().find(|m| m.contains(w)))
        .or(models.first())
        .cloned(),
        "ollama" => models.first().cloned(),
        _ => Some("openrouter/auto".to_string()),
    }
}

/// "gemini-2.5-flash" -> 2.5
fn version(model: &str) -> f64 {
    model
        .split('-')
        .find_map(|part| part.parse::<f64>().ok())
        .unwrap_or(0.0)
}

/// Tanyakan ke AI, jalankan tool yang dipanggil, dan kembalikan hasil untuk overlay + suara.
pub fn ask(app: &AppHandle, text: &str, s: &Settings) -> Outcome {
    let brain = app.state::<Brain>();
    let mut messages = vec![json!({"role": "system", "content": system_prompt(s)})];
    messages.extend(brain.recent());
    messages.push(json!({"role": "user", "content": text}));

    let reply = match tauri::async_runtime::block_on(chat(s, messages, true)) {
        Ok(r) => r,
        Err(e) => {
            return Outcome {
                reply: e,
                ..Default::default()
            }
        }
    };

    // Jalankan aksi yang diminta AI lewat jalur yang sama dengan perintah suara
    // (termasuk "buka Spotify" + play_pause → putar di Spotify tanpa jeda).
    let intents: Vec<Intent> = reply
        .calls
        .iter()
        .filter_map(|(name, args)| {
            let intent = tool_intent(name, args, s);
            match &intent {
                Some(i) => log::info!("AI → {i:?}"),
                None => log::warn!("AI memanggil tool tidak dikenal: {name} {args}"),
            }
            intent
        })
        .collect();
    let mut said = Vec::new();
    let mut combined = Outcome::default();
    if !intents.is_empty() {
        combined = hands::run_steps(intents, s);
        said.push(std::mem::take(&mut combined.reply));
    }
    let text_reply = speakable(&reply.text);
    // Kalau ada aksi yang dijalankan, yang diucapkan adalah hasil nyatanya (bukan klaim AI).
    // Konfirmasi aksi berisiko juga harus terdengar apa adanya.
    combined.reply = if !said.is_empty() || text_reply.is_empty() {
        said.join(" ")
    } else {
        text_reply
    };
    // Tidak ada aksi dan tidak ada teks (jawaban terpotong, diblokir, atau tool tidak dikenal):
    // jangan bilang "Sudah." seolah-olah ada yang dikerjakan.
    if combined.reply.is_empty() {
        log::warn!("AI tidak memberi jawaban maupun aksi untuk “{text}”");
        combined.reply = if s.language == "en" {
            "Sorry, the AI gave no answer. Please try again."
        } else {
            "Maaf, AI tidak memberi jawaban. Coba ulangi."
        }
        .into();
    }
    if combined.action.is_none() {
        if let Some(p) = provider(&s.ai_provider) {
            combined.action = Some(p.name.to_string());
        }
    }
    brain.remember(text, &combined.reply);
    combined
}

/// Tombol "Tes koneksi": satu pertanyaan pendek tanpa tool.
pub async fn test(s: &Settings) -> Result<String, String> {
    let messages = vec![
        json!({"role": "system", "content": system_prompt(s)}),
        json!({"role": "user", "content": "Sapa saya dalam satu kalimat pendek."}),
    ];
    let r = chat(s, messages, false).await?;
    Ok(speakable(&r.text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{CommandKind, UserCommand};

    #[test]
    fn picks_newest_stable_gemini_flash_when_default_is_gone() {
        let gemini = provider("gemini").unwrap();
        let list = json!({"data": [
            {"id": "models/gemini-2.0-flash"},
            {"id": "models/gemini-3-flash"},
            {"id": "models/gemini-3-flash-lite"},
            {"id": "models/gemini-3.5-flash-preview-09"},
            {"id": "models/gemini-3-pro"},
            {"id": "models/text-embedding-004"},
            {"id": "models/gemini-3-flash-image"}
        ]});
        let models = chat_models(&gemini, &list);
        assert!(!models
            .iter()
            .any(|m| m.contains("embed") || m.contains("image")));
        assert_eq!(
            pick_default(&gemini, &models).as_deref(),
            Some("gemini-3-flash")
        );

        let with_default = vec![
            "gemini-4-hydrogen".to_string(),
            "gemini-3.8-flash".to_string(),
        ];
        assert_eq!(
            pick_default(&gemini, &with_default).as_deref(),
            Some("gemini-3.8-flash")
        );
    }

    #[test]
    fn openrouter_lists_only_tool_models() {
        let or = provider("openrouter").unwrap();
        let list = json!({"data": [
            {"id": "a/tools", "supported_parameters": ["tools", "temperature"]},
            {"id": "b/no-tools", "supported_parameters": ["temperature"]}
        ]});
        assert_eq!(chat_models(&or, &list), vec!["a/tools".to_string()]);
        assert_eq!(pick_default(&or, &[]).as_deref(), Some("openrouter/auto"));
    }

    #[test]
    fn busy_falls_back_to_another_flash() {
        use reqwest::StatusCode;
        let gemini = provider("gemini").unwrap();
        assert!(is_busy(
            StatusCode::SERVICE_UNAVAILABLE,
            "This model is currently experiencing high demand."
        ));
        assert!(!is_busy(StatusCode::TOO_MANY_REQUESTS, "quota exceeded"));
        let models = vec![
            "gemini-4-hydrogen".to_string(),
            "gemini-3.8-flash".to_string(),
            "gemini-3-flash".to_string(),
        ];
        assert_eq!(
            pick_backup(&gemini, &models, "gemini-4-hydrogen").as_deref(),
            Some("gemini-3.8-flash")
        );
        assert_eq!(
            pick_backup(&gemini, &[], "gemini-4-hydrogen").as_deref(),
            Some("gemini-3.8-flash")
        );
        assert!(is_model_missing(
            StatusCode::NOT_FOUND,
            "models/gemini-2.5-flash is no longer available to new users"
        ));
    }

    #[test]
    fn groq_picks_gpt_oss_when_llama_is_gone() {
        let groq = provider("groq").unwrap();
        let list = json!({"data": [
            {"id": "whisper-large-v3"},
            {"id": "llama-3.1-8b-instant"},
            {"id": "openai/gpt-oss-20b"},
            {"id": "openai/gpt-oss-120b"}
        ]});
        let models = chat_models(&groq, &list);
        assert!(!models.iter().any(|m| m.contains("whisper")));
        assert_eq!(
            pick_default(&groq, &models).as_deref(),
            Some("openai/gpt-oss-120b")
        );
        assert_eq!(
            pick_backup(&groq, &models, "openai/gpt-oss-120b").as_deref(),
            Some("openai/gpt-oss-20b")
        );
    }

    #[test]
    fn detects_missing_model() {
        use reqwest::StatusCode;
        assert!(is_model_missing(StatusCode::NOT_FOUND, ""));
        assert!(is_model_missing(
            StatusCode::BAD_REQUEST,
            r#"{"error":{"message":"The model `x` has been decommissioned"}}"#
        ));
        assert!(!is_model_missing(
            StatusCode::BAD_REQUEST,
            "API key not valid"
        ));
    }

    #[test]
    fn parses_text_and_tool_calls() {
        let body = json!({"choices": [{"message": {
            "content": null,
            "tool_calls": [
                {"id": "1", "type": "function", "function": {"name": "open_target", "arguments": "{\"target\":\"Spotify\"}"}},
                {"id": "2", "type": "function", "function": {"name": "system_action", "arguments": {"action": "volume_up"}}}
            ]
        }}]});
        let r = parse_reply(&body).unwrap();
        assert_eq!(r.text, "");
        assert_eq!(r.calls.len(), 2);
        let s = Settings::default();
        assert_eq!(
            tool_intent(&r.calls[0].0, &r.calls[0].1, &s),
            Some(Intent::Open("spotify".into()))
        );
        assert_eq!(
            tool_intent(&r.calls[1].0, &r.calls[1].1, &s),
            Some(Intent::VolumeUp)
        );

        let plain =
            json!({"choices": [{"message": {"content": " Ibu kota Jepang adalah **Tokyo**. "}}]});
        assert_eq!(
            speakable(&parse_reply(&plain).unwrap().text),
            "Ibu kota Jepang adalah Tokyo."
        );
        assert!(parse_reply(&json!({})).is_err());
    }

    #[test]
    fn custom_command_tool() {
        let mut s = Settings::default();
        s.commands.push(UserCommand {
            phrase: "Mode kerja".into(),
            kind: CommandKind::Shell,
            target: "start slack".into(),
        });
        let t = tools(&s);
        assert_eq!(t.as_array().unwrap().len(), 6);
        assert_eq!(
            tool_intent("play_media", &json!({"service": "spotify"}), &s),
            Some(Intent::PlaySpotify(None))
        );
        assert_eq!(
            tool_intent(
                "play_media",
                &json!({"service": "youtube", "query": "lofi"}),
                &s
            ),
            Some(Intent::PlayYouTube(Some("lofi".into())))
        );
        assert_eq!(
            tool_intent("run_custom_command", &json!({"phrase": "mode kerja"}), &s),
            Some(Intent::User(0))
        );
        assert_eq!(
            tool_intent("system_action", &json!({"action": "explode"}), &s),
            None
        );
        assert_eq!(tools(&Settings::default()).as_array().unwrap().len(), 5);
    }

    #[test]
    fn providers_have_defaults() {
        for p in PROVIDERS {
            assert!(p.url.ends_with("/chat/completions"));
            assert!(!p.default_model.is_empty());
        }
        assert!(provider("ollama").is_some_and(|p| !p.needs_key));
        assert!(provider("tidak-ada").is_none());
    }
}
