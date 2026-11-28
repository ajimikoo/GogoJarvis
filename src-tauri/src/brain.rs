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

const KEYRING_SERVICE: &str = "id.gogojarvis.app";
/// Percakapan dilupakan setelah diam selama ini.
const MEMORY: Duration = Duration::from_secs(300);
const MAX_HISTORY: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Provider {
    pub id: &'static str,
    pub name: &'static str,
    pub url: &'static str,
    pub default_model: &'static str,
    pub key_url: &'static str,
}

pub const PROVIDERS: [Provider; 3] = [
    Provider {
        id: "gemini",
        name: "Gemini",
        url: "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions",
        default_model: "gemini-2.5-flash",
        key_url: "https://aistudio.google.com/apikey",
    },
    Provider {
        id: "groq",
        name: "Groq",
        url: "https://api.groq.com/openai/v1/chat/completions",
        default_model: "llama-3.3-70b-versatile",
        key_url: "https://console.groq.com/keys",
    },
    Provider {
        id: "openrouter",
        name: "OpenRouter",
        url: "https://openrouter.ai/api/v1/chat/completions",
        default_model: "google/gemini-2.5-flash",
        key_url: "https://openrouter.ai/settings/keys",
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
}

pub fn providers_info() -> Vec<ProviderInfo> {
    PROVIDERS
        .iter()
        .map(|p| ProviderInfo {
            id: p.id,
            name: p.name,
            default_model: p.default_model,
            key_url: p.key_url,
            has_key: api_key(p.id).is_some(),
        })
        .collect()
}

/// AI siap dipakai: penyedia dipilih dan API key-nya ada.
pub fn configured(s: &Settings) -> bool {
    provider(&s.ai_provider).is_some() && api_key(&s.ai_provider).is_some()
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
         Kalau pengguna meminta aksi di komputer, panggil tool yang sesuai lalu beri konfirmasi singkat. \
         Jangan mengarang hasil aksi yang tidak bisa kamu lakukan. Waktu sekarang: {now}.",
        name = s.prefix,
    )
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

fn friendly_error(p: &Provider, status: reqwest::StatusCode, body: &str) -> String {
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
            "Model tidak ditemukan di {}. Periksa nama modelnya.",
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
    let key = api_key(p.id).ok_or_else(|| format!("API key {} belum diisi.", p.name))?;
    let model = if s.ai_model.trim().is_empty() {
        p.default_model.to_string()
    } else {
        s.ai_model.trim().to_string()
    };
    let mut body = json!({
        "model": model,
        "messages": messages,
        "temperature": 0.4,
        "max_tokens": 300,
    });
    if with_tools {
        body["tools"] = tools(s);
    }

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client
        .post(p.url)
        .bearer_auth(key)
        .header("content-type", "application/json")
        .header("X-Title", "Jarvis")
        .body(body.to_string())
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                format!("{} terlalu lama menjawab.", p.name)
            } else {
                format!("Tidak bisa terhubung ke {}. Periksa internet.", p.name)
            }
        })?;
    let status = resp.status();
    let text = resp.text().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(friendly_error(&p, status, &text));
    }
    let value: Value = serde_json::from_str(&text)
        .map_err(|_| format!("Jawaban {} tidak bisa dibaca.", p.name))?;
    parse_reply(&value)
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

    // Jalankan aksi yang diminta AI lewat jalur yang sama dengan perintah suara.
    let mut combined = Outcome::default();
    let mut said = Vec::new();
    let mut actions = Vec::new();
    for (name, args) in &reply.calls {
        let Some(intent) = tool_intent(name, args, s) else {
            continue;
        };
        let o = hands::act(intent, s);
        said.push(o.reply);
        actions.extend(o.action);
        combined.after = combined.after.or(o.after);
        combined.confirm = combined.confirm.or(o.confirm);
    }
    let text_reply = speakable(&reply.text);
    // Konfirmasi aksi berisiko harus terdengar apa adanya.
    combined.reply = if combined.confirm.is_some() || text_reply.is_empty() {
        said.join(" ")
    } else {
        text_reply
    };
    if combined.reply.is_empty() {
        combined.reply = if s.language == "en" {
            "Done."
        } else {
            "Sudah."
        }
        .into();
    }
    if !actions.is_empty() {
        combined.action = Some(actions.join(" · "));
    } else if let Some(p) = provider(&s.ai_provider) {
        combined.action = Some(p.name.to_string());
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
        assert_eq!(t.as_array().unwrap().len(), 4);
        assert_eq!(
            tool_intent("run_custom_command", &json!({"phrase": "mode kerja"}), &s),
            Some(Intent::User(0))
        );
        assert_eq!(
            tool_intent("system_action", &json!({"action": "explode"}), &s),
            None
        );
        assert_eq!(tools(&Settings::default()).as_array().unwrap().len(), 3);
    }

    #[test]
    fn providers_have_defaults() {
        for p in PROVIDERS {
            assert!(p.url.ends_with("/chat/completions"));
            assert!(!p.default_model.is_empty());
        }
        assert!(provider("ollama").is_none());
    }
}
