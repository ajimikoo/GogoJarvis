//! Overlay "pulau": menyatu dengan tepi atas layar dan melebar sesuai status Jarvis
//! (mendengarkan, memproses, bicara, menunggu jawaban), lalu jadi pemutar mini saat ada
//! lagu diputar.
//!
//! Digambar langsung oleh kartu grafis (Direct2D + DirectComposition di `island_view`),
//! tanpa webview. Saat siaga, maskot menunggu di antara kedipan dan merespons posisi kursor.
//!
//! Modul ini hanya menyimpan "apa yang harus tampil" (model) lalu membangunkan thread
//! penggambar. Di luar Windows semuanya tidak melakukan apa-apa.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::AppHandle;

use crate::assistant::StatePayload;
use crate::island::NowPlaying;
use crate::lyrics::SyncedLyrics;
use crate::settings::{IslandMonitor, IslandPhysics, IslandStyle, IslandVisibility};

/// Jenis HUD perangkat keras & sistem sementara di Dynamic Island.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HudKind {
    Volume {
        percent: u8,
        muted: bool,
    },
    Brightness {
        percent: u8,
    },
    Charger {
        percent: u8,
    },
    LowBattery {
        percent: u8,
    },
    Bluetooth {
        name: String,
        battery_percent: Option<u8>,
    },
    CapsLock {
        on: bool,
    },
}

/// HUD sementara (~2,1 detik) saat volume, kecerahan, daya, Bluetooth, atau Caps Lock berubah.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeHud {
    pub kind: HudKind,
    pub until: Instant,
}

/// Notifikasi banner Windows yang ditampilkan sementara di Dynamic Island.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationBanner {
    pub id: u64,
    pub primary_id: String,
    pub app: String,
    pub title: String,
    pub body: String,
    /// Warna aksen RGB 24-bit untuk badge notifikasi.
    pub accent: u32,
    /// Ikon aplikasi dari Windows; tanpa ini pulau memakai huruf awal nama aplikasi.
    pub icon: Option<std::sync::Arc<crate::island::Artwork>>,
}

/// Alarm yang sedang berbunyi di Dynamic Island (dapat diklik untuk dihentikan).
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

/// Progress unduhan aktif/gagal (model suara atau Piper) untuk bubble pulau, Hub, Settings, dan tray.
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

/// Ajakan satu kali di pulau setelah model suara pertama kali siap (§5.7 G).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VoiceInvite {
    pub mic_muted: bool,
    pub until: Instant,
}

/// Sesi panggilan aktif untuk Smart Call (§5.3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MeetingState {
    pub app: String,
}

/// Pengingat jadwal kalender iCal yang akan berlangsung dalam waktu dekat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalendarEvent {
    pub title: String,
    pub starts_at_epoch: i64,
}

/// Status akses kamera dan mikrofon oleh aplikasi lain di Windows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PrivacyStatus {
    pub cam_apps: Vec<String>,
    pub mic_apps: Vec<String>,
    /// Tanda tangan kondisi terakhir yang ditutup manual dari Idle Hub.
    pub dismissed_sig: Option<u64>,
}

impl PrivacyStatus {
    pub fn signature(&self) -> u64 {
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for s in self.cam_apps.iter().chain(&self.mic_apps) {
            for b in s.as_bytes() {
                h ^= u64::from(*b);
                h = h.wrapping_mul(0x0100_0000_01b3);
            }
            h ^= 0xff;
        }
        if self.cam_apps.is_empty() && self.mic_apps.is_empty() {
            0
        } else {
            h.max(1)
        }
    }

    pub fn visible_cam(&self) -> bool {
        !self.cam_apps.is_empty() && self.dismissed_sig != Some(self.signature())
    }

    pub fn visible_mic(&self) -> bool {
        !self.mic_apps.is_empty() && self.dismissed_sig != Some(self.signature())
    }

    pub fn any_visible(&self) -> bool {
        self.visible_cam() || self.visible_mic()
    }
}

/// Status Stopwatch bergaya Apple Clock di Dynamic Island.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StopwatchState {
    pub active: bool,
    pub paused: bool,
    pub started_at: Option<Instant>,
    pub accumulated: Duration,
}

impl StopwatchState {
    pub fn elapsed(&self, now: Instant) -> Duration {
        let live = if self.active && !self.paused {
            self.started_at
                .map(|t| now.saturating_duration_since(t))
                .unwrap_or(Duration::ZERO)
        } else {
            Duration::ZERO
        };
        self.accumulated + live
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PomodoroPhase {
    #[default]
    Focus,
    Break,
    LongBreak,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PomodoroPreset {
    Short15_3,
    #[default]
    Classic25_5,
    Deep50_10,
}

impl PomodoroPreset {
    pub fn from_key(key: &str) -> Self {
        match key {
            "15/3" => Self::Short15_3,
            "50/10" => Self::Deep50_10,
            _ => Self::Classic25_5,
        }
    }

    pub fn as_key(self) -> &'static str {
        match self {
            Self::Short15_3 => "15/3",
            Self::Classic25_5 => "25/5",
            Self::Deep50_10 => "50/10",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Short15_3 => Self::Classic25_5,
            Self::Classic25_5 => Self::Deep50_10,
            Self::Deep50_10 => Self::Short15_3,
        }
    }

    /// Durasi (fokus_dtk, istirahat_dtk, istirahat_panjang_dtk, fokus_menit).
    pub const fn durations(self) -> (u64, u64, u64, u32) {
        match self {
            Self::Short15_3 => (900, 180, 600, 15),
            Self::Classic25_5 => (1500, 300, 900, 25),
            Self::Deep50_10 => (3000, 600, 1200, 50),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PomodoroState {
    pub active: bool,
    pub paused: bool,
    pub phase: PomodoroPhase,
    pub session: u8,
    pub preset: PomodoroPreset,
    pub remaining: Duration,
    pub due: Option<Instant>,
    pub total: Duration,
    pub done_today: u32,
    pub focus_mins_today: u32,
    pub stats_date: Option<chrono::NaiveDate>,
    pub dnd: bool,
    pub auto_next: bool,
    pub sound: bool,
}

impl Default for PomodoroState {
    fn default() -> Self {
        let focus = Duration::from_secs(PomodoroPreset::Classic25_5.durations().0);
        Self {
            active: false,
            paused: false,
            phase: PomodoroPhase::Focus,
            session: 1,
            preset: PomodoroPreset::Classic25_5,
            remaining: focus,
            due: None,
            total: focus,
            done_today: 0,
            focus_mins_today: 0,
            stats_date: None,
            dnd: true,
            auto_next: true,
            sound: true,
        }
    }
}

impl PomodoroState {
    pub fn remaining_at(&self, now: Instant) -> Duration {
        if self.active && !self.paused {
            self.due
                .map(|due| due.saturating_duration_since(now))
                .unwrap_or(self.remaining)
        } else {
            self.remaining
        }
    }

    pub fn is_dnd_blocking_at(&self, now: Instant) -> bool {
        self.active
            && !self.paused
            && self.phase == PomodoroPhase::Focus
            && self.dnd
            && !self.remaining_at(now).is_zero()
    }

    #[cfg(test)]
    pub fn is_dnd_blocking(&self) -> bool {
        self.is_dnd_blocking_at(Instant::now())
    }

    pub fn rollover_stats_for(&mut self, today: chrono::NaiveDate) {
        if self.stats_date != Some(today) {
            self.done_today = 0;
            self.focus_mins_today = 0;
            self.stats_date = Some(today);
        }
    }

    fn apply_preset(&mut self, preset: PomodoroPreset) {
        self.preset = preset;
        if !self.active {
            let focus = Duration::from_secs(preset.durations().0);
            self.phase = PomodoroPhase::Focus;
            self.session = 1;
            self.remaining = focus;
            self.total = focus;
            self.due = None;
        }
    }

    fn start_on(&mut self, now: Instant, today: chrono::NaiveDate) {
        self.rollover_stats_for(today);
        let base = if self.remaining.as_secs() >= 60 {
            self.remaining
        } else {
            Duration::from_secs(self.preset.durations().0)
        };
        self.active = true;
        self.paused = false;
        self.phase = PomodoroPhase::Focus;
        self.session = 1;
        self.remaining = base;
        self.total = base;
        self.due = Some(now + base);
    }

    fn toggle_pause(&mut self, now: Instant) {
        if !self.active {
            return;
        }
        if self.paused {
            let left = self.remaining.max(Duration::from_secs(1));
            self.paused = false;
            self.due = Some(now + left);
        } else {
            let left = self.remaining_at(now).max(Duration::from_secs(1));
            self.paused = true;
            self.remaining = left;
            self.due = None;
        }
    }

    fn stop(&mut self) {
        let focus = Duration::from_secs(self.preset.durations().0);
        self.active = false;
        self.paused = false;
        self.phase = PomodoroPhase::Focus;
        self.session = 1;
        self.remaining = focus;
        self.total = focus;
        self.due = None;
    }

    fn adjust_minutes(&mut self, delta_mins: i64, now: Instant) {
        let cur = self.remaining_at(now).as_secs() as i64;
        let next = (cur + delta_mins * 60).clamp(60, 5400) as u64;
        let dur = Duration::from_secs(next);
        self.remaining = dur;
        if self.active && !self.paused {
            self.due = Some(now + dur);
        }
        if !self.active || dur > self.total {
            self.total = dur;
        }
    }

    /// Transisi ke fase berikutnya pada tanggal tertentu dan kembalikan jenis chime yang cocok.
    fn advance_on(
        &mut self,
        from_timer: bool,
        now: Instant,
        today: chrono::NaiveDate,
    ) -> crate::voice::PomodoroChimeKind {
        self.rollover_stats_for(today);
        let (focus_s, brk_s, long_s, mins) = self.preset.durations();
        let was_focus = self.phase == PomodoroPhase::Focus;
        let was_fourth = self.session >= 4;
        if was_focus {
            if from_timer {
                self.done_today += 1;
                self.focus_mins_today += mins;
            }
            self.phase = if was_fourth {
                PomodoroPhase::LongBreak
            } else {
                PomodoroPhase::Break
            };
            self.total = Duration::from_secs(if was_fourth { long_s } else { brk_s });
        } else {
            self.phase = PomodoroPhase::Focus;
            self.session = if was_fourth { 1 } else { self.session + 1 };
            self.total = Duration::from_secs(focus_s);
        }
        self.remaining = self.total;
        self.paused = from_timer && !self.auto_next;
        self.due = (!self.paused).then_some(now + self.total);
        if was_focus {
            if was_fourth {
                crate::voice::PomodoroChimeKind::CycleDone
            } else {
                crate::voice::PomodoroChimeKind::FocusDone
            }
        } else {
            crate::voice::PomodoroChimeKind::BreakDone
        }
    }
}

/// Berkas yang disimpan sementara di Drop Shelf pulau.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShelfItem {
    pub path: PathBuf,
    pub name: String,
    pub size_label: String,
}

/// Kabar pembaruan Jarvis di pulau (opsi "Notif update di pulau").
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpdateNotice {
    /// Versi baru tersedia; kartu dengan tombol Pasang dan Nanti.
    Available { version: String, current: String },
    /// Satu baris saat mengunduh, dengan persen kalau ukurannya diketahui.
    Downloading {
        version: String,
        percent: Option<u8>,
    },
    /// Tepat sebelum installer menutup Jarvis.
    Installing { version: String },
    /// Sekali setelah Jarvis terbuka dengan versi baru.
    Done { version: String },
    /// Unduh atau pasang gagal.
    Failed,
}

impl UpdateNotice {
    /// Kartu yang bisa diklik (bukan baris tembus klik).
    pub fn is_card(&self) -> bool {
        matches!(self, Self::Available { .. })
    }
}

/// Apa yang harus digambar pulau.
#[derive(Debug, Clone)]
pub struct Model {
    /// Pulau aktif ditampilkan (false = sembunyikan total).
    pub enabled: bool,
    /// Status asisten Jarvis dan mikrofonnya (untuk kontrol di Idle Hub).
    pub jarvis_enabled: bool,
    pub language: &'static str,
    pub jarvis_mic_muted: bool,
    /// Jarvis sedang mendengar, berpikir, atau bicara (overlay tembus klik).
    pub active: bool,
    pub assistant: StatePayload,
    /// Lagu untuk pemutar mini, kecuali sudah dijeda terlalu lama.
    pub media: Option<NowPlaying>,
    /// Lirik sinkron (opsional/opt-in via LRCLIB) untuk lagu yang sedang diputar.
    pub lyrics: Option<SyncedLyrics>,
    /// Apakah tampilan lirik di pulau diaktifkan (sinkron dengan `Settings.island_lyrics`).
    pub lyrics_enabled: bool,
    /// HUD sementara saat volume/mute/kecerahan/daya/Bluetooth/Caps Lock berubah.
    pub volume_hud: Option<VolumeHud>,
    /// Notifikasi Windows aktif yang sedang ditampilkan di pulau.
    pub notification: Option<NotificationBanner>,
    /// Alarm aktif yang sedang berbunyi hingga dihentikan atau selesai diulang.
    pub alarm_ringing: Option<AlarmRinging>,
    /// Ring unduhan model / update aktif.
    pub download: Option<DownloadNotice>,
    /// Pengingat jadwal rapat terdekat dari kalender iCal.
    pub calendar: Option<CalendarEvent>,
    /// Stopwatch lokal di pulau.
    pub stopwatch: StopwatchState,
    /// Timer fokus Pomodoro mandiri di pulau.
    pub pomodoro: PomodoroState,
    /// Indikator kamera/mikrofon Windows yang sedang aktif dipakai aplikasi lain.
    pub privacy: PrivacyStatus,
    /// File yang disimpan di Drop Shelf pulau dan status terbuka/tertutup.
    pub shelf: Vec<ShelfItem>,
    pub shelf_open: bool,
    /// Tampilkan jam lokal (HH:MM) di pulau saat siaga & pemutar mini.
    pub clock: bool,
    /// Tampilkan ikon baterai melingkar (dengan petir saat terhubung ke daya) di pulau.
    pub battery: bool,
    pub privacy_enabled: bool,
    pub shelf_enabled: bool,
    pub hw_monitor_enabled: bool,
    pub calendar_enabled: bool,
    pub hardware_hud_enabled: bool,
    pub pomodoro_enabled: bool,
    pub timer_enabled: bool,
    /// Pulau: sembunyikan dari tangkapan layar/rekam layar (`SetWindowDisplayAffinity`).
    pub hide_from_capture: bool,
    pub meeting_enabled: bool,
    pub meeting_auto_dnd_pause: bool,
    pub meeting: Option<MeetingState>,
    pub sys_mic_muted: bool,
    pub fullscreen_line: bool,
    /// Perilaku visibilitas Dynamic Island terhadap jendela aplikasi.
    pub visibility: IslandVisibility,
    /// Alarm/timer terdekat untuk hitung mundur di pulau.
    pub timer: Option<IslandTimer>,
    /// Kabar pembaruan yang sedang tampil.
    pub update: Option<UpdateNotice>,
    /// Sapaan singkat maskot saat aplikasi dibuka, tampil sampai `until`.
    pub greeting: Option<Greeting>,
    /// Ajakan satu kali di pulau setelah unduhan model suara pertama kali siap (§5.7 G).
    pub voice_invite: Option<VoiceInvite>,
    /// Setelan Dynamic Island: fps, ekspresivitas, bentuk, fisika, dan monitor target.
    pub mascot_fps: u8,
    pub reduce_motion: bool,
    pub mascot_expressive: bool,
    pub style: IslandStyle,
    pub physics: IslandPhysics,
    pub monitor: IslandMonitor,
}

impl Model {
    /// Ringkasan teks status pulau untuk pembaca layar. Pulau digambar sendiri,
    /// jadi nama jendela dipakai sebagai satu-satunya teks yang bisa dibaca Narrator.
    pub fn accessible_summary(&self) -> String {
        let id = self.language == "id";
        let clip = |s: &str| s.trim().chars().take(100).collect::<String>();
        let text = if let Some(a) = &self.alarm_ringing {
            format!("Alarm: {}", clip(&a.title))
        } else if let Some(n) = &self.notification {
            format!("{}: {} {}", clip(&n.app), clip(&n.title), clip(&n.body))
        } else if let Some(m) = &self.meeting {
            let head = if id { "Rapat" } else { "Meeting" };
            format!("{head}: {}", clip(&m.app))
        } else if let Some(c) = &self.calendar {
            let head = if id { "Jadwal" } else { "Event" };
            format!("{head}: {}", clip(&c.title))
        } else if let Some(m) = &self.media {
            format!("{} - {}", clip(&m.title), clip(&m.artist))
        } else if let Some(action) = self.assistant.action.as_deref() {
            clip(action)
        } else {
            String::new()
        };
        let text = text.trim();
        if text.is_empty() || text == ":" {
            "Jarvis Dynamic Island".to_string()
        } else {
            format!("Jarvis, {text}")
        }
    }
}
impl Default for Model {
    fn default() -> Self {
        Self {
            enabled: true,
            jarvis_enabled: false,
            language: "en",
            jarvis_mic_muted: true,
            active: false,
            assistant: StatePayload::default(),
            media: None,
            lyrics: None,
            lyrics_enabled: false,
            volume_hud: None,
            notification: None,
            alarm_ringing: None,
            download: None,
            calendar: None,
            stopwatch: StopwatchState::default(),
            pomodoro: PomodoroState::default(),
            privacy: PrivacyStatus::default(),
            shelf: Vec::new(),
            shelf_open: false,
            clock: false,
            battery: false,
            privacy_enabled: true,
            shelf_enabled: true,
            hw_monitor_enabled: true,
            calendar_enabled: true,
            hardware_hud_enabled: true,
            pomodoro_enabled: true,
            timer_enabled: true,
            hide_from_capture: false,
            meeting_enabled: true,
            meeting_auto_dnd_pause: true,
            meeting: None,
            sys_mic_muted: false,
            fullscreen_line: false,
            visibility: IslandVisibility::default(),
            timer: None,
            update: None,
            greeting: None,
            voice_invite: None,
            mascot_fps: 60,
            reduce_motion: false,
            mascot_expressive: false,
            style: IslandStyle::default(),
            physics: IslandPhysics::default(),
            monitor: IslandMonitor::default(),
        }
    }
}

impl Model {
    /// Mode visibilitas efektif; tetap menghormati `fullscreen_line` untuk kompatibilitas tes/config lama.
    pub fn effective_visibility(&self) -> IslandVisibility {
        match self.visibility {
            IslandVisibility::HideOnApp => IslandVisibility::HideOnApp,
            IslandVisibility::CollapseOnMaximize => IslandVisibility::CollapseOnMaximize,
            IslandVisibility::Always => {
                if self.fullscreen_line {
                    IslandVisibility::CollapseOnMaximize
                } else {
                    IslandVisibility::Always
                }
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Greeting {
    pub text: String,
    pub until: std::time::Instant,
}

/// Hitung mundur di pulau.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IslandTimer {
    pub id: Option<u64>,
    pub label: String,
    /// Kapan berbunyi (jam monoton, tidak terpengaruh perubahan jam sistem).
    pub due: std::time::Instant,
    /// Sisa waktu tersimpan bila timer sedang dijeda sementara.
    pub paused_left: Option<Duration>,
    /// Lama keseluruhan, untuk lingkar sisa waktu.
    pub total: std::time::Duration,
}

impl IslandTimer {
    pub fn remaining(&self, now: Instant) -> Duration {
        self.paused_left
            .unwrap_or_else(|| self.due.saturating_duration_since(now))
    }
}

/// Dipanggil modul alarm setiap alarm terdekat berubah (atau habis).
pub fn set_timer(timer: Option<IslandTimer>) {
    let same = model().lock().unwrap_or_else(|e| e.into_inner()).timer == timer;
    if !same {
        update(|m| m.timer = timer);
    }
}

/// Perbarui status alarm yang sedang berbunyi di Dynamic Island.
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

/// Hentikan alarm yang sedang berbunyi berdasarkan ID sesi bunyi (dari tombol Hentikan di pulau).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn stop_alarm_ringing(id: crate::alarm::RingSessionId) {
    crate::alarm::stop_ringing_id(id);
}

static MODEL: OnceLock<Mutex<Model>> = OnceLock::new();
static UPDATE_VISIBLE: AtomicBool = AtomicBool::new(false);

fn model() -> &'static Mutex<Model> {
    MODEL.get_or_init(|| Mutex::new(Model::default()))
}

/// Catat apakah kartu/baris pembaruan benar-benar sedang tampil di pulau.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn set_update_visible(visible: bool) {
    UPDATE_VISIBLE.store(visible, Ordering::Relaxed);
}

/// Apakah kartu/baris pembaruan saat ini sedang terlihat di pulau.
pub fn is_update_visible() -> bool {
    UPDATE_VISIBLE.load(Ordering::Relaxed)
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

pub fn setup(
    app: &AppHandle,
    visibility: IslandVisibility,
    clock: bool,
    battery: bool,
    style: IslandStyle,
) {
    let _ = POMO_APP.set(app.clone());
    update(|m| {
        m.visibility = visibility;
        m.fullscreen_line = visibility == IslandVisibility::CollapseOnMaximize;
        m.clock = clock;
        m.battery = battery;
        m.style = style;
    });
    #[cfg(windows)]
    crate::island_view::start(app.clone());
}

/// Sinkronkan seluruh setelan Dynamic Island dan status Jarvis dari `Settings`.
pub fn apply_settings(s: &crate::settings::Settings, mic_muted: bool) {
    update(|m| {
        m.enabled = s.island_enabled;
        m.jarvis_enabled = s.jarvis_enabled;
        m.language = if s.ui_language == "en" { "en" } else { "id" };
        m.jarvis_mic_muted = mic_muted;
        m.visibility = s.island_visibility;
        m.fullscreen_line = s.island_visibility == IslandVisibility::CollapseOnMaximize;
        m.clock = s.island_clock;
        m.battery = s.island_battery;
        m.style = s.island_style;
        m.physics = s.island_physics;
        m.monitor = s.island_monitor;
        m.mascot_fps = s.mascot_fps;
        m.reduce_motion = s.reduce_motion;
        m.mascot_expressive = s.mascot_expressive;
        m.privacy_enabled = s.island_privacy;
        m.shelf_enabled = s.island_shelf;
        m.hw_monitor_enabled = s.island_hw_monitor;
        m.calendar_enabled = s.island_calendar;
        m.lyrics_enabled = s.island_lyrics;
        if !s.island_lyrics {
            m.lyrics = None;
        }
        m.hardware_hud_enabled = s.island_hardware_hud;
        m.pomodoro_enabled = s.pomodoro_enabled;
        m.timer_enabled = s.island_timer;
        m.hide_from_capture = s.hide_from_capture;
        m.meeting_enabled = s.meeting_mode_enabled;
        m.meeting_auto_dnd_pause = s.meeting_auto_dnd_pause;
        m.pomodoro.dnd = s.pomodoro_dnd;
        m.pomodoro.auto_next = s.pomodoro_auto_next;
        m.pomodoro.sound = s.pomodoro_sound;
        let preset = PomodoroPreset::from_key(&s.pomodoro_preset);
        if preset != m.pomodoro.preset {
            m.pomodoro.apply_preset(preset);
        }
        m.pomodoro
            .rollover_stats_for(chrono::Local::now().date_naive());
        if !s.pomodoro_enabled {
            m.pomodoro.stop();
        }
        if !s.island_timer && m.stopwatch.active && !m.stopwatch.paused {
            if let Some(started) = m.stopwatch.started_at.take() {
                m.stopwatch.accumulated += Instant::now().saturating_duration_since(started);
            }
            m.stopwatch.paused = true;
        }
        if !s.island_enabled || !s.meeting_mode_enabled {
            m.meeting = None;
            m.sys_mic_muted = false;
        }
        if !s.island_shelf {
            m.shelf_open = false;
        }
        if !s.island_calendar {
            m.calendar = None;
        }
    });
}

pub fn set_jarvis_status(enabled: bool, mic_muted: bool) {
    update(|m| {
        m.jarvis_enabled = enabled;
        m.jarvis_mic_muted = mic_muted;
    });
}

pub fn set_visibility(visibility: IslandVisibility) {
    update(|m| {
        m.visibility = visibility;
        m.fullscreen_line = visibility == IslandVisibility::CollapseOnMaximize;
    });
}

#[allow(dead_code)]
pub fn set_fullscreen_line(enabled: bool) {
    set_visibility(if enabled {
        IslandVisibility::CollapseOnMaximize
    } else {
        IslandVisibility::Always
    });
}

pub fn set_privacy_apps(cam_apps: Vec<String>, mic_apps: Vec<String>) {
    update(|m| {
        let mut next = PrivacyStatus {
            cam_apps,
            mic_apps,
            dismissed_sig: m.privacy.dismissed_sig,
        };
        let sig = next.signature();
        if next.dismissed_sig.is_some_and(|old| old != sig) {
            next.dismissed_sig = None;
        }
        m.privacy = next;
    });
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn dismiss_privacy() {
    update(|m| {
        if m.privacy.any_visible() {
            m.privacy.dismissed_sig = Some(m.privacy.signature());
        }
    });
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

pub fn set_calendar(event: Option<CalendarEvent>) {
    let same = model().lock().unwrap_or_else(|e| e.into_inner()).calendar == event;
    if !same {
        update(|m| m.calendar = event);
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn stopwatch_start() {
    let now = Instant::now();
    update(|m| {
        m.stopwatch = StopwatchState {
            active: true,
            paused: false,
            started_at: Some(now),
            accumulated: Duration::ZERO,
        };
    });
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn stopwatch_toggle() {
    let now = Instant::now();
    update(|m| {
        if !m.stopwatch.active {
            m.stopwatch = StopwatchState {
                active: true,
                paused: false,
                started_at: Some(now),
                accumulated: Duration::ZERO,
            };
        } else if m.stopwatch.paused {
            m.stopwatch.paused = false;
            m.stopwatch.started_at = Some(now);
        } else {
            let add = m
                .stopwatch
                .started_at
                .map(|t| now.saturating_duration_since(t))
                .unwrap_or(Duration::ZERO);
            m.stopwatch.accumulated += add;
            m.stopwatch.started_at = None;
            m.stopwatch.paused = true;
        }
    });
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn stopwatch_stop() {
    update(|m| m.stopwatch = StopwatchState::default());
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn add_shelf_items(items: Vec<ShelfItem>) {
    if items.is_empty() {
        return;
    }
    update(|m| {
        for item in items.into_iter().rev() {
            m.shelf.retain(|existing| existing.path != item.path);
            m.shelf.insert(0, item);
        }
        m.shelf.truncate(24);
        m.shelf_open = true;
    });
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn remove_shelf_item(index: usize) {
    update(|m| {
        if index < m.shelf.len() {
            m.shelf.remove(index);
        }
    });
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn clear_shelf() {
    update(|m| {
        m.shelf.clear();
        m.shelf_open = false;
    });
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn set_shelf_open(open: bool) {
    update(|m| m.shelf_open = open);
}

/// Sapaan maskot (~1,8 detik) saat aplikasi dibuka.
pub fn greet(text: &str) {
    let text = text.to_string();
    update(|m| {
        m.greeting = Some(Greeting {
            text,
            until: std::time::Instant::now() + std::time::Duration::from_millis(1800),
        })
    });
}

/// Dipanggil pulau setelah sapaan habis.
pub fn clear_expired_greeting(now: std::time::Instant) {
    update(|m| {
        if m.greeting.as_ref().is_some_and(|g| g.until <= now) {
            m.greeting = None;
        }
    });
}

/// Tampilkan (atau hilangkan bila `None`) kabar pembaruan di pulau.
pub fn set_update(notice: Option<UpdateNotice>) {
    let same = model().lock().unwrap_or_else(|e| e.into_inner()).update == notice;
    if !same {
        update(|m| m.update = notice);
    }
}

/// Hapus kabar pembaruan hanya bila masih cocok. Pengecekan dan penghapusan berjalan
/// dalam satu kunci, jadi kabar baru yang terbit di sela-selanya tidak ikut terhapus.
/// `still` harus murni: jangan memanggil fungsi `overlay` di dalamnya.
pub fn clear_update_if(still: impl Fn(&UpdateNotice) -> bool) {
    let cleared = {
        let mut m = model().lock().unwrap_or_else(|e| e.into_inner());
        if m.update.as_ref().is_some_and(still) {
            m.update = None;
            true
        } else {
            false
        }
    };
    #[cfg(windows)]
    if cleared {
        crate::island_view::wake();
    }
    #[cfg(not(windows))]
    let _ = cleared;
}

/// Kabar pembaruan yang sedang tampil.
pub fn current_update() -> Option<UpdateNotice> {
    model()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .update
        .clone()
}

/// Tampilkan (atau hilangkan bila `None`) banner notifikasi di pulau.
pub fn set_notification(banner: Option<NotificationBanner>) {
    update(|m| m.notification = banner);
}

/// Tutup notifikasi yang sedang tampil berdasarkan ID banner yang diklik.
/// Pembaruan overlay dilakukan oleh antrean notifikasi agar klik terlambat tidak
/// menghapus banner baru yang sudah menggantikannya.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn dismiss_notification(id: u64) {
    crate::notifications::dismiss_current(id);
}

/// Jarvis aktif: tampilkan pulau di layar utama Windows.
pub fn show(_app: &AppHandle) {
    update(|m| m.active = true);
}

/// Jarvis selesai: kembali ke maskot siaga atau pemutar mini kalau ada lagu.
pub fn rest(_app: &AppHandle) {
    update(|m| m.active = false);
}

/// Status asisten terbaru (transkrip, balasan, aksi).
pub fn state(p: &StatePayload) {
    let p = p.clone();
    update(|m| m.assistant = p);
}

/// Dipanggil pembaca media setiap lagu yang tampil berubah (atau hilang).
pub fn set_media(_app: &AppHandle, media: Option<NowPlaying>) {
    update(|m| m.media = media);
}

/// Perbarui lirik sinkron yang tampil pada mode pemutar media.
pub fn set_lyrics(lyrics: Option<SyncedLyrics>) {
    let same = model().lock().unwrap_or_else(|e| e.into_inner()).lyrics == lyrics;
    if !same {
        update(|m| m.lyrics = lyrics);
    }
}

/// Sinkronkan toggle lirik secara instan saat tombol lirik di Player ditekan.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn set_lyrics_enabled(enabled: bool) {
    update(|m| {
        m.lyrics_enabled = enabled;
        if !enabled {
            m.lyrics = None;
        }
    });
}

/// Tampilkan HUD sementara (~2,1 detik) di Dynamic Island.
pub fn show_hud(kind: HudKind) {
    let duration_ms = if matches!(kind, HudKind::Bluetooth { .. }) {
        2800
    } else {
        2100
    };
    let until = Instant::now() + Duration::from_millis(duration_ms);
    update(|m| {
        if m.enabled {
            m.volume_hud = Some(VolumeHud { kind, until });
        }
    });
}

/// Tampilkan HUD volume singkat (~2,1 detik) di Dynamic Island.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn show_volume_hud(percent: u8, muted: bool) {
    show_hud(HudKind::Volume { percent, muted });
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn show_brightness_hud(percent: u8) {
    if model()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .hardware_hud_enabled
    {
        show_hud(HudKind::Brightness {
            percent: percent.min(100),
        });
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn show_charger_hud(percent: u8) {
    if model()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .hardware_hud_enabled
    {
        show_hud(HudKind::Charger {
            percent: percent.min(100),
        });
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn show_low_battery_hud(percent: u8) {
    if model()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .hardware_hud_enabled
    {
        show_hud(HudKind::LowBattery {
            percent: percent.min(100),
        });
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn show_bluetooth_hud(name: String, battery_percent: Option<u8>) {
    if model()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .hardware_hud_enabled
    {
        show_hud(HudKind::Bluetooth {
            name,
            battery_percent: battery_percent.map(|p| p.min(100)),
        });
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn show_capslock_hud(on: bool) {
    if model()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .hardware_hud_enabled
    {
        show_hud(HudKind::CapsLock { on });
    }
}

/// Sembunyikan HUD volume segera (mis. saat opsi dimatikan).
pub fn clear_volume_hud() {
    let has = model()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .volume_hud
        .is_some();
    if has {
        update(|m| m.volume_hud = None);
    }
}

/// Bersihkan HUD volume yang sudah melewati batas waktunya.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn clear_expired_volume_hud(now: std::time::Instant) -> bool {
    let expired = model()
        .lock()
        .unwrap()
        .volume_hud
        .as_ref()
        .is_some_and(|h| h.until <= now);
    if expired {
        update(|m| {
            if m.volume_hud.as_ref().is_some_and(|h| h.until <= now) {
                m.volume_hud = None;
            }
        });
    }
    expired
}

/// Tombol pemutar mini ditekan: ganti ikon langsung, lagu sebenarnya menyusul dari event.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn toggled_locally() {
    update(|m| {
        if let Some(np) = m.media.as_mut() {
            np.playing = !np.playing;
        }
    });
}

static POMO_APP: OnceLock<AppHandle> = OnceLock::new();
static POMO_WAKE: OnceLock<(Mutex<u64>, Condvar)> = OnceLock::new();
static POMO_WATCHER_STARTED: OnceLock<()> = OnceLock::new();

fn pomodoro_signal() -> &'static (Mutex<u64>, Condvar) {
    POMO_WAKE.get_or_init(|| (Mutex::new(0), Condvar::new()))
}

fn wake_pomodoro_watcher(app: Option<&AppHandle>) {
    if let Some(app) = app {
        let _ = POMO_APP.set(app.clone());
    }
    POMO_WATCHER_STARTED.get_or_init(|| {
        let _ = std::thread::Builder::new()
            .name("jarvis-pomodoro".into())
            .spawn(|| {
                let (lock, cvar) = pomodoro_signal();
                loop {
                    let wake_seq = *lock.lock().unwrap_or_else(|e| e.into_inner());
                    let wait_dur = {
                        let guard = model().lock().unwrap_or_else(|e| e.into_inner());
                        if guard.pomodoro.active && !guard.pomodoro.paused {
                            Some(guard.pomodoro.remaining_at(Instant::now()))
                        } else {
                            None
                        }
                    };
                    match wait_dur {
                        Some(d) if d.is_zero() => {
                            let _ = tick_pomodoro(Instant::now(), POMO_APP.get());
                        }
                        Some(d) => {
                            let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                            if *guard == wake_seq {
                                let _ = cvar.wait_timeout(guard, d.max(Duration::from_millis(5)));
                            }
                        }
                        None => {
                            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                            while *guard == wake_seq {
                                guard = cvar.wait(guard).unwrap();
                            }
                        }
                    }
                }
            });
    });
    let (lock, cvar) = pomodoro_signal();
    let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
    *guard = guard.wrapping_add(1);
    cvar.notify_all();
}

/// Benarkah DND pulau aktif (Fokus Pomodoro berjalan atau Smart Call tahan notif)?
pub fn is_island_dnd_active() -> bool {
    let now = Instant::now();
    let m = model().lock().unwrap_or_else(|e| e.into_inner());
    (m.pomodoro_enabled && m.pomodoro.is_dnd_blocking_at(now))
        || (m.meeting_enabled && m.meeting_auto_dnd_pause && m.meeting.is_some())
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn set_meeting(app: Option<String>) {
    let next = app.map(|app| MeetingState { app });
    update(|m| {
        if next.is_none() {
            m.sys_mic_muted = false;
        }
        m.meeting = next;
    });
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn set_sys_mic_muted(muted: bool) {
    update(|m| m.sys_mic_muted = muted);
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn pomodoro_start(app: Option<&AppHandle>) {
    let now = Instant::now();
    let today = chrono::Local::now().date_naive();
    let sound_on = {
        let mut guard = model().lock().unwrap_or_else(|e| e.into_inner());
        if !guard.pomodoro_enabled {
            return;
        }
        guard.pomodoro.start_on(now, today);
        guard.pomodoro.sound
    };
    #[cfg(windows)]
    crate::island_view::wake();
    wake_pomodoro_watcher(app);
    if sound_on {
        if let Some(app) = app {
            crate::voice::pomodoro_chime(app, crate::voice::PomodoroChimeKind::Start);
        }
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn pomodoro_toggle_pause() {
    let now = Instant::now();
    update(|m| m.pomodoro.toggle_pause(now));
    wake_pomodoro_watcher(None);
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn pomodoro_stop() {
    update(|m| m.pomodoro.stop());
    wake_pomodoro_watcher(None);
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn pomodoro_adjust_minutes(delta_mins: i64) {
    let now = Instant::now();
    update(|m| m.pomodoro.adjust_minutes(delta_mins, now));
    wake_pomodoro_watcher(None);
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn pomodoro_select_preset(preset: PomodoroPreset) -> &'static str {
    update(|m| m.pomodoro.apply_preset(preset));
    preset.as_key()
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn pomodoro_toggle_dnd() -> bool {
    let mut enabled = true;
    update(|m| {
        m.pomodoro.dnd = !m.pomodoro.dnd;
        enabled = m.pomodoro.dnd;
    });
    enabled
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn pomodoro_toggle_sound() -> bool {
    let mut enabled = true;
    update(|m| {
        m.pomodoro.sound = !m.pomodoro.sound;
        enabled = m.pomodoro.sound;
    });
    enabled
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn pomodoro_skip(app: Option<&AppHandle>) -> PomodoroPhase {
    let now = Instant::now();
    let today = chrono::Local::now().date_naive();
    let (phase, chime, sound_on) = {
        let mut guard = model().lock().unwrap_or_else(|e| e.into_inner());
        let chime = guard.pomodoro.advance_on(false, now, today);
        (guard.pomodoro.phase, chime, guard.pomodoro.sound)
    };
    #[cfg(windows)]
    crate::island_view::wake();
    wake_pomodoro_watcher(app);
    if sound_on {
        if let Some(app) = app {
            crate::voice::pomodoro_chime(app, chime);
        }
    }
    phase
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn tick_pomodoro(now: Instant, app: Option<&AppHandle>) -> Option<PomodoroPhase> {
    let today = chrono::Local::now().date_naive();
    let outcome = {
        let mut guard = model().lock().unwrap_or_else(|e| e.into_inner());
        if guard.pomodoro.active
            && !guard.pomodoro.paused
            && guard.pomodoro.remaining_at(now).is_zero()
        {
            let chime = guard.pomodoro.advance_on(true, now, today);
            Some((guard.pomodoro.phase, chime, guard.pomodoro.sound))
        } else {
            None
        }
    };
    if let Some((phase, chime, sound_on)) = outcome {
        #[cfg(windows)]
        crate::island_view::wake();
        wake_pomodoro_watcher(app);
        if sound_on {
            if let Some(app) = app {
                crate::voice::pomodoro_chime(app, chime);
            }
        }
        Some(phase)
    } else {
        None
    }
}

#[cfg(test)]
mod pomodoro_tests {
    use super::*;

    #[test]
    fn pomodoro_preset_cycle_adjust_and_dnd_work() {
        let mut p = PomodoroState::default();
        let day1 = chrono::NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let day2 = chrono::NaiveDate::from_ymd_opt(2026, 12, 2).unwrap();
        assert_eq!(p.preset, PomodoroPreset::Classic25_5);
        assert_eq!(p.remaining, Duration::from_secs(1500));
        assert!(!p.is_dnd_blocking());

        p.apply_preset(p.preset.next());
        assert_eq!(p.preset, PomodoroPreset::Deep50_10);
        assert_eq!(p.remaining, Duration::from_secs(3000));

        p.apply_preset(p.preset.next());
        assert_eq!(p.preset, PomodoroPreset::Short15_3);
        assert_eq!(p.remaining, Duration::from_secs(900));

        let t0 = Instant::now();
        p.adjust_minutes(-2, t0);
        assert_eq!(p.remaining, Duration::from_secs(780));
        p.start_on(t0, day1);
        assert!(p.active);
        assert!(p.is_dnd_blocking_at(t0));
        assert!(!p.is_dnd_blocking_at(t0 + Duration::from_secs(780)));

        let chime1 = p.advance_on(true, t0 + Duration::from_secs(780), day1);
        assert_eq!(chime1, crate::voice::PomodoroChimeKind::FocusDone);
        assert_eq!(p.phase, PomodoroPhase::Break);
        assert_eq!(p.done_today, 1);
        assert_eq!(p.focus_mins_today, 15);
        assert!(!p.is_dnd_blocking());

        p.session = 4;
        p.phase = PomodoroPhase::Focus;
        let chime4 = p.advance_on(true, t0 + Duration::from_secs(1200), day1);
        assert_eq!(chime4, crate::voice::PomodoroChimeKind::CycleDone);
        assert_eq!(p.phase, PomodoroPhase::LongBreak);
        assert_eq!(p.done_today, 2);
        assert_eq!(p.focus_mins_today, 30);

        // Lewat tengah malam lokal, counter harian reset bersih sebelum inkremen hari baru.
        p.phase = PomodoroPhase::Focus;
        p.advance_on(true, t0 + Duration::from_secs(2000), day2);
        assert_eq!(p.done_today, 1);
        assert_eq!(p.focus_mins_today, 15);
        assert_eq!(p.stats_date, Some(day2));
    }

    #[test]
    fn apply_settings_keeps_custom_prepared_duration_when_preset_unchanged() {
        let now = Instant::now();
        update(|m| m.pomodoro = PomodoroState::default());
        pomodoro_adjust_minutes(5);
        let s = crate::settings::Settings {
            pomodoro_dnd: false,
            ..Default::default()
        };
        apply_settings(&s, true);
        let snap = snapshot();
        assert_eq!(snap.pomodoro.remaining_at(now), Duration::from_secs(1800));
        assert!(!snap.pomodoro.dnd);
        assert_eq!(snap.pomodoro.preset, PomodoroPreset::Classic25_5);
    }

    #[test]
    fn ringkasan_aksesibel_mengikuti_prioritas() {
        let mut m = Model::default();
        assert_eq!(m.accessible_summary(), "Jarvis Dynamic Island");
        m.calendar = Some(CalendarEvent {
            title: "Standup".into(),
            starts_at_epoch: 0,
        });
        assert_eq!(m.accessible_summary(), "Jarvis, Event: Standup");
        m.language = "id";
        assert_eq!(m.accessible_summary(), "Jarvis, Jadwal: Standup");
        m.meeting = Some(MeetingState { app: "Zoom".into() });
        assert_eq!(m.accessible_summary(), "Jarvis, Rapat: Zoom");
    }
}
