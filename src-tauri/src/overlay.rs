//! Overlay Jarvis native: pil kecil di tepi atas layar yang hanya muncul saat
//! fitur Jarvis membutuhkannya (mendengar, memproses, bicara, dikte, alarm berbunyi,
//! hitung mundur timer, progres unduhan model, ajakan suara, atau sapaan).
//!
//! Digambar langsung oleh kartu grafis (Direct2D + DirectComposition di `island_view`),
//! tanpa webview. Saat Jarvis diam dan tidak ada timer/alarm/unduhan, jendela disembunyikan.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::AppHandle;

use crate::assistant::StatePayload;

/// Alarm yang sedang berbunyi di overlay Jarvis (dapat diklik untuk dihentikan).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlarmRinging {
    pub id: crate::alarm::RingSessionId,
    pub title: String,
    pub body: String,
    pub en: bool,
    pub attempt: u8,
    pub total: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadPhase {
    Downloading,
    Verifying,
    Ready,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadFailureKind {
    Offline,
    DiskFull,
    Checksum,
    Cancelled,
    Interrupted,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DownloadSource {
    Setup,
    Settings,
}

/// Progress unduhan aktif/gagal (model suara atau Piper) untuk overlay, Settings, dan tray.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct DownloadNotice {
    pub key: String,
    pub label: String,
    pub phase: DownloadPhase,
    pub downloaded: u64,
    pub total: Option<u64>,
    pub percent: Option<u8>,
    pub error_kind: Option<DownloadFailureKind>,
    pub error: Option<String>,
    pub source: DownloadSource,
}

/// Ajakan satu kali di overlay setelah model suara pertama kali siap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceInvite {
    pub mic_muted: bool,
    pub until: Instant,
}

/// Sapaan singkat maskot saat dibuka, tampil sampai `until`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Greeting {
    pub text: String,
    pub until: Instant,
}

/// Hitung mundur timer/alarm Jarvis terdekat di overlay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IslandTimer {
    pub id: Option<u64>,
    pub label: String,
    /// Kapan berbunyi (jam monoton, tidak terpengaruh perubahan jam sistem).
    pub due: Instant,
    /// Sisa waktu tersimpan bila timer sedang dijeda sementara.
    pub paused_left: Option<Duration>,
    /// Lama keseluruhan, untuk lingkar sisa waktu.
    pub total: Duration,
}

impl IslandTimer {
    pub fn remaining(&self, now: Instant) -> Duration {
        self.paused_left
            .unwrap_or_else(|| self.due.saturating_duration_since(now))
    }
}

/// Apa yang harus digambar overlay Jarvis.
#[derive(Debug, Clone)]
pub struct Model {
    /// Status asisten Jarvis dan mikrofonnya.
    pub jarvis_enabled: bool,
    pub language: &'static str,
    pub jarvis_mic_muted: bool,
    /// Jarvis sedang mendengar, berpikir, bicara, atau dikte.
    pub active: bool,
    pub assistant: StatePayload,
    /// Alarm aktif yang sedang berbunyi hingga dihentikan atau selesai diulang.
    pub alarm_ringing: Option<AlarmRinging>,
    /// Ring unduhan model aktif / gagal.
    pub download: Option<DownloadNotice>,
    /// Alarm/timer terdekat untuk hitung mundur di overlay.
    pub timer: Option<IslandTimer>,
    /// Sapaan singkat maskot, tampil sampai `until`.
    pub greeting: Option<Greeting>,
    /// Ajakan satu kali setelah unduhan model suara pertama kali siap.
    pub voice_invite: Option<VoiceInvite>,
    /// Setelan animasi overlay Jarvis.
    pub mascot_fps: u8,
    pub reduce_motion: bool,
    pub mascot_expressive: bool,
}

impl Model {
    /// Ringkasan teks status overlay untuk pembaca layar.
    pub fn accessible_summary(&self) -> String {
        let clip = |s: &str| s.trim().chars().take(100).collect::<String>();
        let text = if let Some(a) = &self.alarm_ringing {
            format!("Alarm: {}", clip(&a.title))
        } else if let Some(action) = self.assistant.action.as_deref() {
            clip(action)
        } else {
            String::new()
        };
        let text = text.trim();
        if text.is_empty() {
            "Jarvis".to_string()
        } else {
            format!("Jarvis, {text}")
        }
    }
}

impl Default for Model {
    fn default() -> Self {
        Self {
            jarvis_enabled: false,
            language: "en",
            jarvis_mic_muted: true,
            active: false,
            assistant: StatePayload::default(),
            alarm_ringing: None,
            download: None,
            timer: None,
            greeting: None,
            voice_invite: None,
            mascot_fps: 60,
            reduce_motion: false,
            mascot_expressive: true,
        }
    }
}

static MODEL: OnceLock<Mutex<Model>> = OnceLock::new();

fn model() -> &'static Mutex<Model> {
    MODEL.get_or_init(|| Mutex::new(Model::default()))
}

/// Salinan model saat ini (dibaca thread penggambar).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn snapshot() -> Model {
    model().lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Ubah model lalu bangunkan penggambar.
pub fn update(change: impl FnOnce(&mut Model)) {
    change(&mut model().lock().unwrap_or_else(|e| e.into_inner()));
    #[cfg(windows)]
    crate::island_view::wake();
}

pub fn setup(app: &AppHandle) {
    #[cfg(windows)]
    crate::island_view::start(app.clone());
    #[cfg(not(windows))]
    let _ = app;
}

/// Sinkronkan setelan overlay Jarvis dari `Settings`.
pub fn apply_settings(s: &crate::settings::Settings, mic_muted: bool) {
    update(|m| {
        m.jarvis_enabled = s.jarvis_enabled;
        m.language = if s.ui_language == "en" { "en" } else { "id" };
        m.jarvis_mic_muted = mic_muted;
        m.mascot_fps = s.mascot_fps;
        m.reduce_motion = s.reduce_motion;
        m.mascot_expressive = s.mascot_expressive;
    });
}

pub fn set_jarvis_status(enabled: bool, mic_muted: bool) {
    update(|m| {
        m.jarvis_enabled = enabled;
        m.jarvis_mic_muted = mic_muted;
    });
}

/// Dipanggil modul alarm setiap alarm terdekat berubah (atau habis).
pub fn set_timer(timer: Option<IslandTimer>) {
    let same = model().lock().unwrap_or_else(|e| e.into_inner()).timer == timer;
    if !same {
        update(|m| m.timer = timer);
    }
}

/// Perbarui status alarm yang sedang berbunyi di overlay Jarvis.
pub fn set_alarm_ringing(alarm: Option<AlarmRinging>) {
    let same = model()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .alarm_ringing
        == alarm;
    if !same {
        update(|m| m.alarm_ringing = alarm);
    }
}

/// Hentikan alarm yang sedang berbunyi berdasarkan ID sesi bunyi.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn stop_alarm_ringing(id: crate::alarm::RingSessionId) {
    crate::alarm::stop_ringing_id(id);
}

pub fn set_download(notice: Option<DownloadNotice>) {
    let same = model().lock().unwrap_or_else(|e| e.into_inner()).download == notice;
    if !same {
        update(|m| m.download = notice);
    }
}

pub fn current_download() -> Option<DownloadNotice> {
    model()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .download
        .clone()
}

pub fn show_voice_invite(mic_muted: bool) {
    let until = Instant::now() + Duration::from_secs(6);
    update(|m| m.voice_invite = Some(VoiceInvite { mic_muted, until }));
}

pub fn dismiss_voice_invite() {
    let has = model()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .voice_invite
        .is_some();
    if has {
        update(|m| m.voice_invite = None);
    }
}

/// Dipanggil overlay setelah ajakan suara atau sapaan habis.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn clear_expired_voice_invite(now: Instant) {
    let expired = model()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .voice_invite
        .as_ref()
        .is_some_and(|v| v.until <= now);
    if expired {
        update(|m| {
            if m.voice_invite.as_ref().is_some_and(|v| v.until <= now) {
                m.voice_invite = None;
            }
        });
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn greet(text: &str) {
    let text = text.to_string();
    update(|m| {
        m.greeting = Some(Greeting {
            text,
            until: Instant::now() + Duration::from_millis(1800),
        });
    });
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn clear_expired_greeting(now: Instant) {
    let expired = model()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .greeting
        .as_ref()
        .is_some_and(|g| g.until <= now);
    if expired {
        update(|m| {
            if m.greeting.as_ref().is_some_and(|g| g.until <= now) {
                m.greeting = None;
            }
        });
    }
}

/// Jarvis aktif: tampilkan overlay di layar utama Windows.
pub fn show(_app: &AppHandle) {
    update(|m| m.active = true);
}

/// Jarvis selesai: sembunyikan overlay (kecuali ada timer/alarm/unduhan aktif).
pub fn rest(_app: &AppHandle) {
    update(|m| m.active = false);
}

/// Status asisten terbaru (transkrip, balasan, aksi).
pub fn state(p: &StatePayload) {
    let p = p.clone();
    update(|m| m.assistant = p);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accessible_summary_tracks_alarm_and_action() {
        let mut m = Model::default();
        assert_eq!(m.accessible_summary(), "Jarvis");
        m.assistant.action = Some("Kalkulator · 4".into());
        assert_eq!(m.accessible_summary(), "Jarvis, Kalkulator · 4");
        m.alarm_ringing = Some(AlarmRinging {
            id: crate::alarm::RingSessionId(1),
            title: "Bangun".into(),
            body: String::new(),
            en: false,
            attempt: 1,
            total: 3,
        });
        assert_eq!(m.accessible_summary(), "Jarvis, Alarm: Bangun");
    }
}
