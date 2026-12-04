//! Alarm dan timer lokal Jarvis, disimpan di `%LOCALAPPDATA%\id.gogojarvis.app\alarms.json`.
//!
//! Thread latar memeriksa tiap detik: begitu waktunya tiba, Jarvis membunyikan nada
//! pemberitahuan lalu mengucapkan pengingat di pulau overlay.
//!
//! Alarm yang tinggal kurang dari satu jam ditampilkan sebagai hitung mundur di pulau
//! (saat Jarvis diam dan tidak ada lagu), dan daftar ini juga bisa diatur dari
//! Pengaturan > Timer & alarm.

use std::fs;
use std::path::PathBuf;
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use chrono::{DateTime, Local, TimeZone, Timelike};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

use crate::settings::SettingsStore;

pub const MAX: usize = 20;
/// Jumlah pengulangan bunyi & pengingat suara tiap kali alarm berbunyi.
pub const RING_REPEATS: usize = 5;
const RING_PAUSE: Duration = Duration::from_millis(1200);
const RECENT_STOP_WINDOW: Duration = Duration::from_secs(12);

/// ID unik sesi bunyi alarm aktif agar tak tertukar dengan ID jadwal `Alarm::id`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RingSessionId(pub u64);

#[derive(Default)]
struct RingState {
    gen: u64,
    active: bool,
    pending_due: Vec<Alarm>,
    /// Batch yang sudah diambil worker, namun pemutaran percobaan ke-1 belum dimulai.
    unstarted_due: Option<(u64, Vec<Alarm>)>,
    last_stopped: Option<Instant>,
}

#[derive(Default)]
struct RingCtrl {
    mu: Mutex<RingState>,
    cv: Condvar,
}

impl RingCtrl {
    #[cfg_attr(not(test), allow(dead_code))]
    fn is_active(&self) -> bool {
        self.mu.lock().unwrap_or_else(|e| e.into_inner()).active
    }

    fn alive(&self, id: RingSessionId) -> bool {
        let guard = self.mu.lock().unwrap_or_else(|e| e.into_inner());
        guard.active && guard.gen == id.0
    }

    fn publish_if_alive(&self, id: RingSessionId, publish: impl FnOnce()) -> bool {
        let guard = self.mu.lock().unwrap_or_else(|e| e.into_inner());
        if !guard.active || guard.gen != id.0 {
            return false;
        }
        publish();
        true
    }

    /// Konfirmasi sesi masih aktif lalu tandai batch sudah mulai diputar (audio/TTS).
    fn claim_playback_alive(&self, id: RingSessionId) -> bool {
        let mut guard = self.mu.lock().unwrap_or_else(|e| e.into_inner());
        if !guard.active || guard.gen != id.0 {
            return false;
        }
        guard.unstarted_due = None;
        true
    }

    fn enqueue_due(&self, due: Vec<Alarm>) -> RingSessionId {
        let mut guard = self.mu.lock().unwrap_or_else(|e| e.into_inner());
        guard.gen = guard.gen.saturating_add(1);
        let id = RingSessionId(guard.gen);
        guard.active = true;
        guard.last_stopped = None;
        let mut merged = guard
            .unstarted_due
            .take()
            .map(|(_, prev)| prev)
            .unwrap_or_default();
        merged.append(&mut guard.pending_due);
        merged.extend(due);
        guard.pending_due = merged;
        self.cv.notify_all();
        id
    }

    fn take_pending_due(&self) -> Option<(RingSessionId, Vec<Alarm>)> {
        let mut guard = self.mu.lock().unwrap_or_else(|e| e.into_inner());
        while guard.pending_due.is_empty() {
            guard = self.cv.wait(guard).unwrap_or_else(|e| e.into_inner());
        }
        let due = std::mem::take(&mut guard.pending_due);
        guard.unstarted_due = Some((guard.gen, due.clone()));
        Some((RingSessionId(guard.gen), due))
    }

    fn stop_if(&self, expected_id: Option<RingSessionId>, on_clear: impl FnOnce()) -> bool {
        let mut guard = self.mu.lock().unwrap_or_else(|e| e.into_inner());
        if expected_id.is_some_and(|id| !guard.active || guard.gen != id.0) {
            return false;
        }
        guard.gen = guard.gen.saturating_add(1);
        let was_ringing = guard.active;
        guard.active = false;
        guard.pending_due.clear();
        guard.unstarted_due = None;
        if was_ringing {
            guard.last_stopped = Some(Instant::now());
        }
        on_clear();
        self.cv.notify_all();
        drop(guard);
        if was_ringing {
            log::info!("alarm dihentikan pengguna");
        }
        was_ringing
    }

    /// Hentikan sesi aktif atau klaim tanda baru-dihentikan dalam satu penguncian atomik.
    fn stop_or_ack_recent(&self, on_clear: impl FnOnce()) -> bool {
        let mut guard = self.mu.lock().unwrap_or_else(|e| e.into_inner());
        if guard.active {
            guard.gen = guard.gen.saturating_add(1);
            guard.active = false;
            guard.pending_due.clear();
            guard.unstarted_due = None;
            guard.last_stopped = None;
            on_clear();
            self.cv.notify_all();
            drop(guard);
            log::info!("alarm dihentikan pengguna");
            return true;
        }
        guard
            .last_stopped
            .take()
            .is_some_and(|at| at.elapsed() < RECENT_STOP_WINDOW)
    }

    fn recent_stop_token(&self) -> Option<u64> {
        let mut guard = self.mu.lock().unwrap_or_else(|e| e.into_inner());
        if guard
            .last_stopped
            .as_ref()
            .is_some_and(|at| at.elapsed() < RECENT_STOP_WINDOW)
        {
            Some(guard.gen)
        } else {
            guard.last_stopped = None;
            None
        }
    }

    fn clear_recently_stopped_if(&self, token: Option<u64>) {
        let Some(tok) = token else {
            return;
        };
        let mut guard = self.mu.lock().unwrap_or_else(|e| e.into_inner());
        if guard.gen == tok {
            guard.last_stopped = None;
        }
    }
}

static RING_CTRL: OnceLock<RingCtrl> = OnceLock::new();

fn ring_ctrl() -> &'static RingCtrl {
    RING_CTRL.get_or_init(RingCtrl::default)
}

#[allow(dead_code)]
pub fn is_ringing() -> bool {
    ring_ctrl().is_active()
}

/// Hentikan bunyi alarm yang sedang berlangsung (dari barge-in atau pintasan).
/// Mengembalikan `true` bila saat itu ada alarm yang sedang berbunyi.
pub fn stop_ringing() -> bool {
    ring_ctrl().stop_if(None, || crate::overlay::set_alarm_ringing(None))
}

/// Hentikan hanya bila sesi bunyi aktif masih ber-ID `id` (mencegah klik terlambat menutup
/// alarm berikutnya yang kebetulan berbunyi).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn stop_ringing_id(id: RingSessionId) -> bool {
    ring_ctrl().stop_if(Some(id), || crate::overlay::set_alarm_ringing(None))
}

/// Hentikan bunyi aktif atau klaim tanda baru-dihentikan via wake word secara atomik.
pub fn stop_or_ack_recent_ringing() -> bool {
    ring_ctrl().stop_or_ack_recent(|| crate::overlay::set_alarm_ringing(None))
}

/// Ambil token tanda baru-dihentikan agar perintah lama yang batal tidak menghapus tanda interaksi baru.
pub fn recent_stop_token() -> Option<u64> {
    ring_ctrl().recent_stop_token()
}

/// Hapus tanda baru-dihentikan hanya jika masih berasal dari token yang sama.
pub fn clear_recently_stopped_if(token: Option<u64>) {
    ring_ctrl().clear_recently_stopped_if(token);
}

fn ring_alive(id: RingSessionId) -> bool {
    ring_ctrl().alive(id)
}

fn ring_playback_alive(id: RingSessionId) -> bool {
    ring_ctrl().claim_playback_alive(id)
}

fn enqueue_due_alarms(due: Vec<Alarm>) -> RingSessionId {
    ring_ctrl().enqueue_due(due)
}

fn publish_ringing_card(id: RingSessionId, title: &str, body: &str, en: bool, attempt: u8) -> bool {
    ring_ctrl().publish_if_alive(id, || {
        crate::overlay::set_alarm_ringing(Some(crate::overlay::AlarmRinging {
            id,
            title: title.to_string(),
            body: body.to_string(),
            en,
            attempt,
            total: RING_REPEATS as u8,
        }));
    })
}

fn sleep_while_alive(dur: Duration, alive: &impl Fn() -> bool) -> bool {
    let deadline = Instant::now() + dur;
    while alive() {
        let now = Instant::now();
        if now >= deadline {
            return true;
        }
        std::thread::sleep((deadline - now).min(Duration::from_millis(50)));
    }
    false
}

struct RingGuard {
    id: RingSessionId,
}

impl Drop for RingGuard {
    fn drop(&mut self) {
        let mut guard = ring_ctrl().mu.lock().unwrap_or_else(|e| e.into_inner());
        if guard
            .unstarted_due
            .as_ref()
            .is_some_and(|(g, _)| *g == self.id.0)
        {
            guard.unstarted_due = None;
        }
        if guard.active && guard.gen == self.id.0 {
            guard.active = false;
            crate::overlay::set_alarm_ringing(None);
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Alarm {
    pub id: u64,
    /// Waktu bunyi dalam epoch detik UTC.
    pub fire_at: i64,
    /// Keterangan opsional (mis. "bangun", "rapat").
    #[serde(default)]
    pub label: String,
    /// Kapan dipasang (epoch detik), untuk lingkar hitung mundur di pulau.
    #[serde(default)]
    pub created_at: i64,
}

pub const CHANGED_EVENT: &str = "alarms://changed";
/// Alarm baru tampil di pulau mulai sekian detik sebelum berbunyi.
const ISLAND_WITHIN: i64 = 3600;

static APP: OnceLock<AppHandle> = OnceLock::new();

/// Kabari Pengaturan dan pulau bahwa daftar alarm berubah.
fn notify(alarms: &[Alarm], paused: &std::collections::HashMap<u64, u64>) {
    if let Some(app) = APP.get() {
        use tauri::Emitter;
        let _ = app.emit(CHANGED_EVENT, ());
    }
    crate::overlay::set_timer(island_timer_with_paused(
        alarms,
        paused,
        Local::now().timestamp(),
    ));
}

/// Hitung mundur untuk pulau: alarm terdekat yang tinggal kurang dari satu jam (atau dijeda).
pub fn island_timer_with_paused(
    alarms: &[Alarm],
    paused: &std::collections::HashMap<u64, u64>,
    now: i64,
) -> Option<crate::overlay::IslandTimer> {
    let mut best: Option<(&Alarm, u64, bool)> = None;
    for a in alarms {
        if let Some(&rem) = paused.get(&a.id) {
            if rem <= ISLAND_WITHIN as u64
                && best.as_ref().map_or(true, |(_, b_rem, _)| rem < *b_rem)
            {
                best = Some((a, rem, true));
            }
        } else {
            let diff = a.fire_at - now;
            if diff <= ISLAND_WITHIN {
                let rem = diff.max(0) as u64;
                if best.as_ref().map_or(true, |(_, b_rem, _)| rem < *b_rem) {
                    best = Some((a, rem, false));
                }
            }
        }
    }
    let (a, left, is_paused) = best?;
    let total = if a.created_at > 0 && a.created_at < a.fire_at {
        (a.fire_at - a.created_at) as u64
    } else {
        ISLAND_WITHIN as u64
    };
    let rem_dur = Duration::from_secs(left);
    Some(crate::overlay::IslandTimer {
        id: Some(a.id),
        label: if a.label.is_empty() {
            format!("Alarm {}", format_clock(a.fire_at, false))
        } else {
            a.label.clone()
        },
        due: std::time::Instant::now() + rem_dur,
        paused_left: is_paused.then_some(rem_dur),
        total: Duration::from_secs(total.max(left)),
    })
}

/// Hitung mundur untuk pulau: alarm terdekat yang tinggal kurang dari satu jam.
#[cfg_attr(not(test), allow(dead_code))]
pub fn island_timer(alarms: &[Alarm], now: i64) -> Option<crate::overlay::IslandTimer> {
    island_timer_with_paused(alarms, &std::collections::HashMap::new(), now)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AlarmSpec {
    At {
        hour: u32,
        minute: u32,
        label: String,
    },
    In {
        seconds: u64,
        label: String,
    },
}

struct Store {
    path: Option<PathBuf>,
    next_id: u64,
    alarms: Vec<Alarm>,
    paused: std::collections::HashMap<u64, u64>,
}

#[derive(Serialize, Deserialize)]
struct SavedAlarm {
    #[serde(flatten)]
    alarm: Alarm,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    paused_left: Option<u64>,
}

fn store() -> &'static Mutex<Store> {
    static S: OnceLock<Mutex<Store>> = OnceLock::new();
    S.get_or_init(|| {
        Mutex::new(Store {
            path: None,
            next_id: 1,
            alarms: Vec::new(),
            paused: std::collections::HashMap::new(),
        })
    })
}

/// Muat `alarms.json` dari folder data Jarvis. Dipanggil sekali saat mulai.
pub fn init(dir: PathBuf) {
    let path = dir.join("alarms.json");
    let now = Local::now().timestamp();
    *store().lock().unwrap_or_else(|e| e.into_inner()) = load(path, now);
}

fn load(path: PathBuf, now: i64) -> Store {
    // Abaikan alarm lama yang sudah terlewat lebih dari 1 menit saat PC mati.
    let saved: Vec<SavedAlarm> = fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    let mut saved: Vec<SavedAlarm> = saved
        .into_iter()
        .filter(|a| a.paused_left.is_some() || a.alarm.fire_at >= now - 60)
        .collect();
    saved.sort_by_key(|a| a.alarm.fire_at);
    saved.truncate(MAX);
    let paused = saved
        .iter()
        .filter_map(|a| a.paused_left.map(|left| (a.alarm.id, left)))
        .collect();
    let alarms: Vec<Alarm> = saved.into_iter().map(|a| a.alarm).collect();
    let next_id = alarms.iter().map(|a| a.id).max().unwrap_or(0) + 1;
    Store {
        path: Some(path),
        next_id,
        alarms,
        paused,
    }
}

fn save(s: &Store) -> Result<(), String> {
    let Some(path) = &s.path else {
        return Ok(());
    };
    let result = (|| -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        fs::write(
            &tmp,
            serde_json::to_string_pretty(
                &s.alarms
                    .iter()
                    .map(|a| SavedAlarm {
                        alarm: a.clone(),
                        paused_left: s.paused.get(&a.id).copied(),
                    })
                    .collect::<Vec<_>>(),
            )
            .map_err(std::io::Error::other)?,
        )?;
        fs::rename(&tmp, path)
    })();
    result.map_err(|e| {
        log::warn!("alarm: gagal menyimpan alarms.json: {e}");
        format!("Alarm gagal disimpan: {e}")
    })
}

/// Hitung epoch detik untuk alarm relatif (`In`) atau jam tertentu (`At`, besok bila sudah lewat).
pub fn resolve_fire_at(spec: &AlarmSpec, now: DateTime<Local>) -> Option<i64> {
    match spec {
        AlarmSpec::In { seconds, .. } => {
            if *seconds == 0 {
                return None;
            }
            Some(now.timestamp().saturating_add(*seconds as i64))
        }
        AlarmSpec::At { hour, minute, .. } => {
            if *hour >= 24 || *minute >= 60 {
                return None;
            }
            let today = now.date_naive().and_hms_opt(*hour, *minute, 0)?;
            let candidate = Local
                .from_local_datetime(&today)
                .earliest()
                .or_else(|| Local.from_local_datetime(&today).latest())?;
            if candidate.timestamp() > now.timestamp() {
                Some(candidate.timestamp())
            } else {
                let tomorrow = (now.date_naive() + chrono::Duration::days(1))
                    .and_hms_opt(*hour, *minute, 0)?;
                let next = Local
                    .from_local_datetime(&tomorrow)
                    .earliest()
                    .or_else(|| Local.from_local_datetime(&tomorrow).latest())?;
                Some(next.timestamp())
            }
        }
    }
}

/// Tambah alarm baru dan simpan ke disk. Menolak bila sudah penuh (`MAX`) atau gagal menyimpan.
pub fn add(fire_at: i64, label: String) -> Result<Alarm, String> {
    let mut s = store().lock().unwrap_or_else(|e| e.into_inner());
    if s.alarms.len() >= MAX {
        return Err(format!(
            "Daftar alarm sudah penuh (maksimal {MAX}). Hapus alarm lama terlebih dahulu."
        ));
    }
    let prev_alarms = s.alarms.clone();
    let prev_id = s.next_id;
    let alarm = Alarm {
        id: s.next_id,
        fire_at,
        label: label.trim().to_string(),
        created_at: Local::now().timestamp(),
    };
    s.next_id += 1;
    s.alarms.push(alarm.clone());
    s.alarms.sort_by_key(|a| a.fire_at);
    if let Err(e) = save(&s) {
        s.alarms = prev_alarms;
        s.next_id = prev_id;
        return Err(e);
    }
    notify(&s.alarms, &s.paused);
    Ok(alarm)
}

/// Batalkan satu alarm (tombol × di Pengaturan). True kalau ada.
pub fn cancel_id(id: u64) -> Result<bool, String> {
    let mut s = store().lock().unwrap_or_else(|e| e.into_inner());
    let prev_alarms = s.alarms.clone();
    let prev_paused = s.paused.clone();
    s.alarms.retain(|a| a.id != id);
    s.paused.remove(&id);
    if s.alarms.len() == prev_alarms.len() {
        return Ok(false);
    }
    if let Err(e) = save(&s) {
        s.alarms = prev_alarms;
        s.paused = prev_paused;
        return Err(e);
    }
    notify(&s.alarms, &s.paused);
    Ok(true)
}

/// Jeda atau lanjutkan hitung mundur timer tertentu dari Dynamic Island.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn toggle_pause_id(id: u64) {
    let mut s = store().lock().unwrap_or_else(|e| e.into_inner());
    let previous = (s.alarms.clone(), s.paused.clone());
    let now = Local::now().timestamp();
    if let Some(rem) = s.paused.remove(&id) {
        if let Some(a) = s.alarms.iter_mut().find(|a| a.id == id) {
            a.fire_at = now.saturating_add(rem as i64);
        }
        s.alarms.sort_by_key(|a| a.fire_at);
    } else if let Some(a) = s.alarms.iter().find(|a| a.id == id) {
        let rem = (a.fire_at - now).max(1) as u64;
        s.paused.insert(id, rem);
    }
    if save(&s).is_err() {
        (s.alarms, s.paused) = previous;
    }
    notify(&s.alarms, &s.paused);
}

/// Tambah durasi timer aktif/terjeda (mis. +1 menit dari tombol pulau).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn add_seconds_id(id: u64, extra_secs: u64) {
    let mut s = store().lock().unwrap_or_else(|e| e.into_inner());
    let previous = (s.alarms.clone(), s.paused.clone());
    if let Some(rem) = s.paused.get_mut(&id) {
        *rem = rem.saturating_add(extra_secs);
    } else if let Some(a) = s.alarms.iter_mut().find(|a| a.id == id) {
        a.fire_at = a.fire_at.saturating_add(extra_secs as i64);
        s.alarms.sort_by_key(|a| a.fire_at);
    }
    if save(&s).is_err() {
        (s.alarms, s.paused) = previous;
    }
    notify(&s.alarms, &s.paused);
}

/// Jadwalkan timer cepat relatif (detik) dari Dynamic Island dan simpan seperti timer biasa.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn start_quick_timer(seconds: u64, label: &str) -> Result<Alarm, String> {
    let fire_at = resolve_fire_at(
        &AlarmSpec::In {
            seconds,
            label: label.to_string(),
        },
        Local::now(),
    )
    .ok_or_else(|| "Durasi timer tidak valid.".to_string())?;
    add(fire_at, label.to_string())
}

/// Daftar alarm yang sedang aktif, diurutkan dari yang paling dekat.
pub fn list() -> Vec<Alarm> {
    let s = store().lock().unwrap_or_else(|e| e.into_inner());
    s.alarms.clone()
}

pub fn list_with_paused() -> Vec<(Alarm, Option<u64>)> {
    let s = store().lock().unwrap_or_else(|e| e.into_inner());
    s.alarms
        .iter()
        .map(|a| (a.clone(), s.paused.get(&a.id).copied()))
        .collect()
}

/// Batalkan alarm yang cocok dengan `filter` (atau semua alarm bila `filter` kosong).
pub fn cancel(filter: Option<&str>) -> Result<usize, String> {
    let mut s = store().lock().unwrap_or_else(|e| e.into_inner());
    let prev_alarms = s.alarms.clone();
    let prev_paused = s.paused.clone();
    let before = s.alarms.len();
    match filter.map(str::trim).filter(|q| !q.is_empty()) {
        None => {
            s.alarms.clear();
            s.paused.clear();
        }
        Some(q) => {
            let needle = q.to_lowercase();
            let s_ref = &mut *s;
            let paused = &mut s_ref.paused;
            s_ref.alarms.retain(|a| {
                let time_id = format_clock(a.fire_at, false);
                let time_colon = time_id.replace('.', ":");
                let label = a.label.to_lowercase();
                let keep = !label.contains(&needle)
                    && !time_id.contains(&needle)
                    && !time_colon.contains(&needle);
                if !keep {
                    paused.remove(&a.id);
                }
                keep
            });
        }
    }
    let removed = before - s.alarms.len();
    if removed == 0 {
        return Ok(0);
    }
    if let Err(e) = save(&s) {
        s.alarms = prev_alarms;
        s.paused = prev_paused;
        return Err(e);
    }
    notify(&s.alarms, &s.paused);
    Ok(removed)
}

/// Format jam lokal dari epoch detik (`"07.30"` untuk ID, `"7:30 AM"` untuk EN).
pub fn format_clock(fire_at: i64, en: bool) -> String {
    let Some(dt) = Local.timestamp_opt(fire_at, 0).single() else {
        return String::new();
    };
    if en {
        let (pm, h) = dt.hour12();
        format!("{h}:{:02} {}", dt.minute(), if pm { "PM" } else { "AM" })
    } else {
        format!("{:02}.{:02}", dt.hour(), dt.minute())
    }
}

/// Ambil semua alarm yang waktunya sudah tiba dan hapus dari penyimpanan.
fn take_due(now: i64) -> Vec<Alarm> {
    let mut s = store().lock().unwrap_or_else(|e| e.into_inner());
    let s_ref = &mut *s;
    let paused = &s_ref.paused;
    let (due, keep): (Vec<Alarm>, Vec<Alarm>) = s_ref
        .alarms
        .drain(..)
        .partition(|a| !paused.contains_key(&a.id) && a.fire_at <= now);
    s.alarms = keep;
    if !due.is_empty() {
        let _ = save(&s);
        notify(&s.alarms, &s.paused);
    }
    due
}

fn format_due_batch(due: &[Alarm], en: bool) -> (String, String) {
    let first_clock = format_clock(due[0].fire_at, en);
    let title = if due.len() == 1 {
        let lbl = due[0].label.trim();
        if lbl.is_empty() {
            format!("Alarm {first_clock}")
        } else {
            format!("Alarm {first_clock} · {lbl}")
        }
    } else if en {
        format!("{} Alarms · {first_clock}", due.len())
    } else {
        format!("{} Alarm · {first_clock}", due.len())
    };
    let msgs: Vec<String> = due
        .iter()
        .map(|a| {
            let clock = format_clock(a.fire_at, en);
            if a.label.is_empty() {
                if en {
                    format!("Alarm for {clock}!")
                } else {
                    format!("Alarm jam {clock} berbunyi!")
                }
            } else if en {
                format!("Alarm for {clock}: {}!", a.label)
            } else {
                format!("Alarm jam {clock}: {}!", a.label)
            }
        })
        .collect();
    (title, msgs.join(" "))
}

/// Mulai pemantau alarm di latar belakang.
/// Pemantauan jadwal dipisahkan dari pemutaran ulang 5× agar alarm berikutnya tidak tertunda.
pub fn start(app: &AppHandle) {
    let _ = APP.set(app.clone());
    // Alarm dari alarms.json yang sudah dekat langsung tampil di pulau.
    {
        let s = store().lock().unwrap_or_else(|e| e.into_inner());
        notify(&s.alarms, &s.paused);
    }

    let ring_app = app.clone();
    if let Err(e) = std::thread::Builder::new()
        .name("jarvis-alarm-ring".into())
        .spawn(move || loop {
            let Some((id, due)) = ring_ctrl().take_pending_due() else {
                continue;
            };
            let _guard = RingGuard { id };
            let en = ring_app.state::<SettingsStore>().get().language == "en";
            let (title, combined) = format_due_batch(&due, en);
            log::info!("alarm berbunyi: {combined}");
            for attempt in 1..=RING_REPEATS {
                if !ring_alive(id) {
                    break;
                }
                let s = ring_app.state::<SettingsStore>().get();
                let en = s.language == "en";
                if !publish_ringing_card(id, &title, &combined, en, attempt as u8) {
                    break;
                }
                crate::voice::play_alarm_ringtone_until(
                    &ring_app,
                    &s.alarm_ringtone,
                    &s.alarm_custom_tones,
                    6,
                    false,
                    || ring_playback_alive(id),
                );
                if !ring_alive(id) {
                    break;
                }
                if let Err(e) =
                    crate::voice::speak(&ring_app, &combined, || ring_playback_alive(id))
                {
                    log::warn!("alarm suara: {e}");
                }
                if !ring_alive(id) {
                    break;
                }
                if attempt < RING_REPEATS && !sleep_while_alive(RING_PAUSE, &|| ring_alive(id)) {
                    break;
                }
            }
        })
    {
        log::error!("gagal memulai thread pemutar alarm: {e}");
        return;
    }

    if let Err(e) = std::thread::Builder::new()
        .name("jarvis-alarm".into())
        .spawn(move || loop {
            let due = take_due(Local::now().timestamp());
            if !due.is_empty() {
                enqueue_due_alarms(due);
            } else if Local::now().second() == 0 {
                // Alarm jauh baru masuk jendela satu jam: tampilkan di pulau (sekali per menit cukup).
                // Dipegang kuncinya supaya tidak menimpa hasil batal/tambah yang bersamaan.
                let s = store().lock().unwrap_or_else(|e| e.into_inner());
                crate::overlay::set_timer(island_timer_with_paused(
                    &s.alarms,
                    &s.paused,
                    Local::now().timestamp(),
                ));
            }
            std::thread::sleep(Duration::from_secs(1));
        })
    {
        log::error!("gagal memulai thread penjadwal alarm: {e}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paused_timer_survives_reload_and_legacy_alarm_still_loads() {
        let path = std::env::temp_dir().join(format!(
            "gogojarvis-alarm-reload-{}.json",
            std::process::id()
        ));
        fs::write(
            &path,
            r#"[{"id":1,"fire_at":200},{"id":2,"fire_at":200},{"id":3,"fire_at":600}]"#,
        )
        .unwrap();
        let mut running = load(path.clone(), 100);
        assert_eq!(running.alarms.len(), 3);
        running.paused.insert(1, 85);
        save(&running).unwrap();

        let reloaded = load(path.clone(), 500);
        fs::remove_file(path).unwrap();
        assert_eq!(
            reloaded
                .alarms
                .iter()
                .map(|alarm| alarm.id)
                .collect::<Vec<_>>(),
            [1, 3]
        );
        assert_eq!(reloaded.paused.get(&1), Some(&85));
        assert_eq!(reloaded.next_id, 4);
    }

    #[test]
    fn island_shows_nearest_alarm_within_an_hour() {
        let now = 1_000_000;
        let a = |id, mins: i64, label: &str| Alarm {
            id,
            fire_at: now + mins * 60,
            label: label.into(),
            created_at: now - 60,
        };
        assert!(island_timer(&[a(1, 120, "jauh")], now).is_none());
        let t = island_timer(&[a(1, 120, "jauh"), a(2, 9, "teh")], now).unwrap();
        assert_eq!(t.label, "teh");
        assert_eq!(t.total.as_secs(), 600);
        // Tanpa label: jam alarmnya.
        assert!(island_timer(&[a(3, 5, "")], now)
            .unwrap()
            .label
            .starts_with("Alarm "));
    }

    #[test]
    fn resolves_relative_and_clock_alarms() {
        let now = Local.with_ymd_and_hms(2026, 11, 29, 10, 0, 0).unwrap();
        let rel = resolve_fire_at(
            &AlarmSpec::In {
                seconds: 600,
                label: "teh".into(),
            },
            now,
        );
        assert_eq!(rel, Some(now.timestamp() + 600));

        // 15:30 hari yang sama
        let later = resolve_fire_at(
            &AlarmSpec::At {
                hour: 15,
                minute: 30,
                label: String::new(),
            },
            now,
        )
        .unwrap();
        assert_eq!(later, now.timestamp() + (5 * 3600 + 30 * 60));

        // 07:00 sudah lewat → dijadwalkan besok
        let next_day = resolve_fire_at(
            &AlarmSpec::At {
                hour: 7,
                minute: 0,
                label: String::new(),
            },
            now,
        )
        .unwrap();
        assert_eq!(next_day, now.timestamp() + 21 * 3600);

        // Jam/menit tidak valid ditolak
        assert_eq!(
            resolve_fire_at(
                &AlarmSpec::At {
                    hour: 25,
                    minute: 0,
                    label: String::new(),
                },
                now,
            ),
            None
        );
    }

    #[test]
    fn repeat_and_stop_controls_work() {
        assert_eq!(RING_REPEATS, 5);
        // Gunakan controller terisolasi per test agar aman dijalankan paralel.
        let ctrl = RingCtrl::default();
        let alarm_b = Alarm {
            id: 1,
            fire_at: 1000,
            label: "B".into(),
            created_at: 900,
        };
        let alarm_c = Alarm {
            id: 2,
            fire_at: 1060,
            label: "C".into(),
            created_at: 900,
        };

        // Alarm yang sudah diambil worker tapi audio belum dimulai (termasuk sesudah publish kartu)
        // tetap terbawa ke batch pengganti bila alarm lain masuk sebelum audio mulai.
        let taken_early = ctrl.enqueue_due(vec![alarm_b.clone()]);
        let (early_id, early_batch) = ctrl.take_pending_due().unwrap();
        assert_eq!(early_id, taken_early);
        assert_eq!(early_batch.len(), 1);
        assert!(ctrl.publish_if_alive(early_id, || {}));
        let gen = ctrl.enqueue_due(vec![alarm_c.clone()]);
        assert!(!ctrl.claim_playback_alive(early_id));
        let (taken_id, batch) = ctrl.take_pending_due().unwrap();
        assert_eq!(taken_id, gen);
        assert_eq!(batch.len(), 2);
        assert_eq!(batch[0].label, "B");
        assert_eq!(batch[1].label, "C");

        assert!(ctrl.alive(gen));
        assert!(ctrl.is_active());
        assert!(ctrl.publish_if_alive(gen, || {}));
        assert!(ctrl.claim_playback_alive(gen));

        // ID sesi lama tidak boleh menghentikan alarm aktif.
        assert!(!ctrl.stop_if(Some(RingSessionId(gen.0.saturating_sub(1))), || {}));
        assert!(ctrl.is_active());

        // Alarm baru setelah pemutaran dimulai menggantikan sesi lama tanpa membawa alarm yang sudah diputar.
        let gen2 = ctrl.enqueue_due(vec![alarm_c]);
        assert_ne!(gen, gen2);
        assert!(!ctrl.alive(gen));
        assert!(!ctrl.publish_if_alive(gen, || {}));
        assert!(!ctrl.claim_playback_alive(gen));
        assert!(!ctrl.stop_if(Some(gen), || {}));
        assert!(ctrl.alive(gen2));
        let (taken2, batch2) = ctrl.take_pending_due().unwrap();
        assert_eq!(taken2, gen2);
        assert_eq!(batch2.len(), 1);

        // Wake word memotong lalu suara menyusul dalam satu penguncian atomik.
        assert!(ctrl.stop_if(Some(gen2), || {}));
        assert!(!ctrl.is_active());
        assert!(!ctrl.alive(gen2));
        assert!(!ctrl.publish_if_alive(gen2, || {}));
        assert!(ctrl.stop_or_ack_recent(|| {}));
        assert!(!ctrl.stop_or_ack_recent(|| {}));

        // `clear_recently_stopped_if` dengan token lama tidak menghapus tanda sesi baru.
        let g3 = ctrl.enqueue_due(vec![alarm_b]);
        assert!(ctrl.stop_if(Some(g3), || {}));
        let tok3 = ctrl.recent_stop_token();
        assert!(tok3.is_some());
        ctrl.clear_recently_stopped_if(Some(g3.0));
        assert!(ctrl.recent_stop_token().is_some());
        ctrl.clear_recently_stopped_if(tok3);
        assert_eq!(ctrl.recent_stop_token(), None);

        // `sleep_while_alive` langsung keluar saat kondisi mati.
        assert!(!sleep_while_alive(Duration::from_secs(5), &|| false));
        assert!(sleep_while_alive(Duration::from_millis(1), &|| true));
    }
}
