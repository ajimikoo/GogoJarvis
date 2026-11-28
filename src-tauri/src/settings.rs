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
    /// Prefix suara satu kata, mis. "Jarvis" untuk "Jarvis, buka Chrome".
    pub prefix: String,
    /// ID mikrofon dari cpal; `None` = mikrofon default Windows.
    pub mic_device: Option<String>,
    /// Kode bahasa Whisper: "id", "en", atau "auto".
    pub language: String,
    /// "base" atau "small".
    pub whisper_model: String,
    pub acceleration: Acceleration,
    /// 1..=10, makin tinggi makin mudah mendeteksi suara.
    pub sensitivity: u8,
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
            prefix: "Jarvis".into(),
            mic_device: None,
            language: "id".into(),
            whisper_model: "base".into(),
            acceleration: Acceleration::Auto,
            sensitivity: 6,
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
        if !matches!(self.whisper_model.as_str(), "base" | "small") {
            self.whisper_model = "base".into();
        }
        if self.prefix.trim().is_empty() {
            self.prefix = "Jarvis".into();
        }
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
        fs::write(&self.path, text).map_err(|e| format!("Gagal menyimpan pengaturan: {e}"))?;
        *self.current.lock().unwrap() = settings.clone();
        Ok(settings)
    }
}
