//! Pengaturan Jarvis, disimpan sebagai TOML di `%APPDATA%\id.gogojarvis.app\config.toml`.

use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf, sync::Mutex};
use tauri::{AppHandle, Manager};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum OverlayPosition {
    Top,
    Center,
    Bottom,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Acceleration {
    Auto,
    Cpu,
    Gpu,
}

/// Jenis target perintah buatan pengguna.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CommandKind {
    /// Aplikasi, file, atau folder: dibuka seperti klik dua kali.
    App,
    /// Tautan web.
    Url,
    /// Perintah cmd yang dijalankan tanpa jendela.
    Shell,
}

/// Satu baris tabel perintah: ucapan → aksi.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UserCommand {
    /// Ucapan setelah prefix, mis. "mode kerja" untuk "Jarvis, mode kerja".
    pub phrase: String,
    pub kind: CommandKind,
    /// Path aplikasi/folder, URL, atau baris perintah.
    pub target: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Jalankan Jarvis saat Windows menyala (langsung ke tray).
    pub launch_at_startup: bool,
    /// Tombol tutup menyembunyikan jendela ke tray, bukan keluar.
    pub close_to_tray: bool,
    /// Pintasan global untuk bicara, format plugin global-shortcut, mis. "Ctrl+Space".
    pub hotkey: String,
    pub overlay_position: OverlayPosition,
    /// Kepekatan kaca 20..=90 (persen).
    pub glass_opacity: u8,
    /// Detik sebelum overlay hilang setelah Jarvis selesai bicara.
    pub hide_after_secs: u8,
    /// Prefix suara, mis. "Hey Jarvis" untuk "Hey Jarvis, buka Chrome", atau satu kata ("Friday").
    pub prefix: String,
    /// ID mikrofon dari cpal; `None` = mikrofon default Windows.
    pub mic_device: Option<String>,
    /// Kode bahasa Whisper: "id", "en", atau "auto".
    pub language: String,
    /// Pengenalan suara: "cloud" (Groq, paling ringan) atau "local" (Whisper offline).
    pub stt: String,
    /// "base" atau "small" (hanya untuk mode lokal).
    pub whisper_model: String,
    pub acceleration: Acceleration,
    /// 1..=10, makin tinggi makin mudah mendeteksi suara.
    pub sensitivity: u8,
    /// Jarvis membalas dengan suara Piper (kalau suaranya sudah diunduh).
    pub voice_enabled: bool,
    /// Kunci suara Piper, mis. "voice-id" (lihat ear::models::VOICES).
    pub voice: String,
    /// Kecepatan bicara 50..=200 (persen).
    pub voice_speed: u8,
    /// Volume suara 0..=100.
    pub voice_volume: u8,
    /// Tabel perintah buatan pengguna, dicek sebelum perintah bawaan.
    pub commands: Vec<UserCommand>,
    /// Penyedia AI: "none", "gemini", "groq", "openrouter", atau "ollama". API key ada di Credential Manager.
    pub ai_provider: String,
    /// Nama model; kosong = model bawaan penyedia.
    pub ai_model: String,
    /// Simpan percakapan di tab Riwayat.
    pub history_enabled: bool,
    /// Unduh dan pasang versi baru otomatis saat Jarvis sedang diam.
    pub auto_update: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            launch_at_startup: true,
            close_to_tray: true,
            hotkey: "Ctrl+Space".into(),
            overlay_position: OverlayPosition::Center,
            glass_opacity: 40,
            hide_after_secs: 4,
            prefix: "Hey Jarvis".into(),
            mic_device: None,
            language: "id".into(),
            stt: "cloud".into(),
            whisper_model: "base".into(),
            acceleration: Acceleration::Auto,
            sensitivity: 6,
            voice_enabled: true,
            voice: "voice-id".into(),
            voice_speed: 100,
            voice_volume: 80,
            commands: Vec::new(),
            ai_provider: "none".into(),
            ai_model: String::new(),
            history_enabled: true,
            auto_update: true,
        }
    }
}

impl Settings {
    pub fn sanitized(mut self) -> Self {
        self.glass_opacity = self.glass_opacity.clamp(20, 90);
        self.hide_after_secs = self.hide_after_secs.clamp(1, 30);
        self.sensitivity = self.sensitivity.clamp(1, 10);
        if !matches!(self.language.as_str(), "id" | "en" | "auto") {
            self.language = "id".into();
        }
        if !matches!(self.stt.as_str(), "cloud" | "local") {
            self.stt = "cloud".into();
        }
        if !matches!(self.whisper_model.as_str(), "base" | "small") {
            self.whisper_model = "base".into();
        }
        if self.prefix.trim().is_empty() {
            self.prefix = "Hey Jarvis".into();
        }
        self.voice_speed = self.voice_speed.clamp(50, 200);
        self.voice_volume = self.voice_volume.min(100);
        if !self.voice.starts_with("voice-") {
            self.voice = Settings::default().voice;
        }
        if !matches!(
            self.ai_provider.as_str(),
            "none" | "gemini" | "groq" | "openrouter" | "ollama"
        ) {
            self.ai_provider = "none".into();
        }
        self.ai_model = self.ai_model.trim().to_string();
        self.commands
            .retain(|c| !c.phrase.trim().is_empty() && !c.target.trim().is_empty());
        if self.hotkey.trim().is_empty() {
            self.hotkey = Settings::default().hotkey;
        }
        self
    }
}

pub struct SettingsStore {
    path: PathBuf,
    current: Mutex<Settings>,
}

impl SettingsStore {
    pub fn load(app: &AppHandle) -> Self {
        let dir = app
            .path()
            .app_config_dir()
            .unwrap_or_else(|_| std::env::temp_dir().join("gogojarvis"));
        let path = dir.join("config.toml");
        let current = fs::read_to_string(&path)
            .ok()
            .and_then(|s| toml::from_str::<Settings>(&s).ok())
            .unwrap_or_default()
            .sanitized();
        Self {
            path,
            current: Mutex::new(current),
        }
    }

    pub fn get(&self) -> Settings {
        self.current.lock().unwrap().clone()
    }

    pub fn set(&self, settings: Settings) -> Result<Settings, String> {
        let settings = settings.sanitized();
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir).map_err(|e| format!("Gagal membuat folder pengaturan: {e}"))?;
        }
        let text = toml::to_string_pretty(&settings).map_err(|e| e.to_string())?;
        let tmp = self.path.with_extension("toml.tmp");
        fs::write(&tmp, text).map_err(|e| format!("Gagal menyimpan pengaturan: {e}"))?;
        fs::rename(&tmp, &self.path).map_err(|e| format!("Gagal menyimpan pengaturan: {e}"))?;
        *self.current.lock().unwrap() = settings.clone();
        Ok(settings)
    }
}
