//! Timer dan alarm offline: "pasang timer 10 menit", "alarm jam 6 pagi".
//!
//! Disimpan di `%LOCALAPPDATA%\id.gogojarvis.app\timers.json` supaya tetap ada setelah
//! Jarvis atau PC dinyalakan ulang. Satu thread tidur sampai timer terdekat jatuh tempo
//! (atau sampai daftar berubah), jadi tanpa timer tidak ada pengecekan berkala sama sekali.
//! Saat selesai: bunyi tanda, pesan diucapkan, dan hitung mundur tampil di pulau.

use chrono::{Local, Timelike};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};

use crate::settings::SettingsStore;

pub const CHANGED_EVENT: &str = "timers://changed";
/// Timer yang lewat saat Jarvis mati masih dibunyikan kalau terlambat kurang dari ini.
const LATE_GRACE_MS: i64 = 10 * 60 * 1000;
/// Paling banyak timer dan alarm sekaligus.
const MAX_TIMERS: usize = 20;
/// Alarm baru tampil di pulau mulai sekian sebelum waktunya.
const ALARM_ISLAND_MS: i64 = 10 * 60 * 1000;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum TimerKind {
    Timer,
    Alarm,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Timer {
    pub id: u64,
    pub kind: TimerKind,
    /// Untuk ditampilkan, mis. "10 menit" atau "06.00".
    pub label: String,
    /// Waktu jatuh tempo (milidetik Unix).
    pub due_ms: i64,
    /// Lama timer (detik); 0 untuk alarm.
    pub total_secs: u64,
}

#[derive(Default)]
pub struct Timers {
    list: Mutex<Vec<Timer>>,
    changed: Condvar,
}

fn now_ms() -> i64 {
    Local::now().timestamp_millis()
}

fn path(app: &AppHandle) -> PathBuf {
    app.path()
        .app_local_data_dir()
        .unwrap_or_else(|_| std::env::temp_dir().join("gogojarvis"))
        .join("timers.json")
}

/// "10 menit", "1 jam 30 menit", "45 detik" (atau versi English).
pub fn duration_label(secs: u64, en: bool) -> String {
    let (h, m, s) = (secs / 3600, secs / 60 % 60, secs % 60);
    let mut parts = Vec::new();
    let unit = |n: u64, id: &str, en_one: &str, en_many: &str| {
        if en {
            format!("{n} {}", if n == 1 { en_one } else { en_many })
        } else {
            format!("{n} {id}")
        }
    };
    if h > 0 {
        parts.push(unit(h, "jam", "hour", "hours"));
    }
    if m > 0 {
        parts.push(unit(m, "menit", "minute", "minutes"));
    }
    if s > 0 || parts.is_empty() {
        parts.push(unit(s, "detik", "second", "seconds"));
    }
    parts.join(" ")
}

pub fn clock_label(h: u32, m: u32) -> String {
    format!("{h:02}.{m:02}")
}

/// Waktu Unix (ms) untuk jam:menit berikutnya (hari ini, atau besok kalau sudah lewat).
pub fn next_clock_ms(h: u32, m: u32) -> i64 {
    let now = Local::now();
    let today = now
        .with_hour(h)
        .and_then(|t| t.with_minute(m))
        .and_then(|t| t.with_second(0))
        .and_then(|t| t.with_nanosecond(0));
    let mut due = today
        .map(|t| t.timestamp_millis())
        .unwrap_or(now.timestamp_millis());
    if due <= now.timestamp_millis() {
        due += 24 * 3600 * 1000;
    }
    due
}

/// Sisa waktu yang enak diucapkan: "9 menit 41 detik".
pub fn remaining_label(t: &Timer, en: bool) -> String {
    let left = ((t.due_ms - now_ms()).max(0) as u64).div_ceil(1000);
    duration_label(left, en)
}

impl Timers {
    pub fn load(app: &AppHandle) -> Self {
        let mut list: Vec<Timer> = std::fs::read_to_string(path(app))
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        // Yang lewat jauh saat PC mati dibuang; yang baru saja lewat dibunyikan begitu siap.
        let now = now_ms();
        list.retain(|t| {
            let keep = t.due_ms + LATE_GRACE_MS > now;
            if !keep {
                log::info!("timer “{}” terlewat saat Jarvis mati, dibuang", t.label);
            }
            keep
        });
        Self {
            list: Mutex::new(list),
            changed: Condvar::new(),
        }
    }

    pub fn list(&self) -> Vec<Timer> {
        let mut l = self.list.lock().unwrap().clone();
        l.sort_by_key(|t| t.due_ms);
        l
    }

    fn save(&self, app: &AppHandle, list: &[Timer]) {
        let p = path(app);
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let tmp = p.with_extension("json.tmp");
        let ok = serde_json::to_string_pretty(list)
            .map_err(|e| e.to_string())
            .and_then(|t| std::fs::write(&tmp, t).map_err(|e| e.to_string()))
            .and_then(|()| std::fs::rename(&tmp, &p).map_err(|e| e.to_string()));
        if let Err(e) = ok {
            log::warn!("timer tidak bisa disimpan: {e}");
        }
    }

    fn changed(&self, app: &AppHandle, list: &[Timer]) {
        self.save(app, list);
        self.changed.notify_all();
        let mut sorted = list.to_vec();
        sorted.sort_by_key(|t| t.due_ms);
        let _ = app.emit(CHANGED_EVENT, sorted);
    }

    pub fn add(
        &self,
        app: &AppHandle,
        kind: TimerKind,
        due_ms: i64,
        total_secs: u64,
        label: String,
    ) -> Result<Timer, String> {
        let mut list = self.list.lock().unwrap();
        if list.len() >= MAX_TIMERS {
            return Err(format!(
                "Paling banyak {MAX_TIMERS} timer dan alarm sekaligus"
            ));
        }
        let id = list.iter().map(|t| t.id).max().unwrap_or(0) + 1;
        let t = Timer {
            id,
            kind,
            label,
            due_ms,
            total_secs,
        };
        list.push(t.clone());
        log::info!("{:?} “{}” dipasang", kind, t.label);
        self.changed(app, &list);
        Ok(t)
    }

    pub fn add_timer(&self, app: &AppHandle, secs: u64) -> Result<Timer, String> {
        let en = app.state::<SettingsStore>().get().language == "en";
        let secs = secs.clamp(1, 24 * 3600);
        self.add(
            app,
            TimerKind::Timer,
            now_ms() + secs as i64 * 1000,
            secs,
            duration_label(secs, en),
        )
    }

    pub fn add_alarm(&self, app: &AppHandle, h: u32, m: u32) -> Result<Timer, String> {
        if h > 23 || m > 59 {
            return Err("Jam tidak valid".into());
        }
        self.add(
            app,
            TimerKind::Alarm,
            next_clock_ms(h, m),
            0,
            clock_label(h, m),
        )
    }

    /// Hapus satu timer/alarm. True kalau ada.
    pub fn cancel(&self, app: &AppHandle, id: u64) -> bool {
        let mut list = self.list.lock().unwrap();
        let before = list.len();
        list.retain(|t| t.id != id);
        let removed = list.len() != before;
        if removed {
            self.changed(app, &list);
        }
        removed
    }

    /// Hapus semua dari satu jenis (`None` = semuanya). Hasilnya jumlah yang dihapus.
    pub fn cancel_kind(&self, app: &AppHandle, kind: Option<TimerKind>) -> usize {
        let mut list = self.list.lock().unwrap();
        let before = list.len();
        list.retain(|t| kind.is_some_and(|k| t.kind != k));
        let removed = before - list.len();
        if removed > 0 {
            self.changed(app, &list);
        }
        removed
    }
}

/// Model untuk pulau: timer terdekat (atau alarm yang tinggal beberapa menit).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IslandTimer {
    pub label: String,
    pub alarm: bool,
    /// Kapan selesai (jam monoton, supaya hitung mundur tidak terpengaruh jam sistem).
    pub due: Instant,
    pub total: Duration,
}

fn island_timer(list: &[Timer]) -> Option<IslandTimer> {
    let now = now_ms();
    list.iter()
        .filter(|t| t.kind == TimerKind::Timer || t.due_ms - now <= ALARM_ISLAND_MS)
        .min_by_key(|t| t.due_ms)
        .map(|t| {
            let left = Duration::from_millis((t.due_ms - now).max(0) as u64);
            IslandTimer {
                label: t.label.clone(),
                alarm: t.kind == TimerKind::Alarm,
                due: Instant::now() + left,
                total: if t.total_secs > 0 {
                    Duration::from_secs(t.total_secs)
                } else {
                    Duration::from_millis(ALARM_ISLAND_MS as u64)
                },
            }
        })
}

static APP: OnceLock<AppHandle> = OnceLock::new();

/// Untuk perintah suara (`hands`), yang tidak memegang `AppHandle`.
pub fn app() -> Result<&'static AppHandle, String> {
    APP.get().ok_or_else(|| "Timer belum siap".to_string())
}

/// Thread penjadwal: tidur sampai timer terdekat (paling lama 1 menit, supaya alarm
/// tetap muncul di pulau 10 menit sebelumnya), atau sampai daftar berubah.
pub fn start(app: &AppHandle) {
    let _ = APP.set(app.clone());
    let app = app.clone();
    let _ = std::thread::Builder::new()
        .name("jarvis-timers".into())
        .spawn(move || loop {
            let timers = app.state::<Timers>();
            let due: Vec<Timer> = {
                let mut list = timers.list.lock().unwrap();
                let now = now_ms();
                let (due, rest): (Vec<Timer>, Vec<Timer>) =
                    list.drain(..).partition(|t| t.due_ms <= now);
                *list = rest;
                if !due.is_empty() {
                    timers.changed(&app, &list);
                }
                due
            };
            for t in &due {
                ring(&app, t);
            }
            let list = timers.list.lock().unwrap();
            let view = island_timer(&list);
            crate::overlay::set_timer(view);
            let wait = list
                .iter()
                .map(|t| (t.due_ms - now_ms()).max(0) as u64)
                .min()
                .map(|ms| Duration::from_millis(ms).min(Duration::from_secs(60)));
            match wait {
                Some(w) => drop(timers.changed.wait_timeout(list, w).unwrap()),
                None => drop(timers.changed.wait(list).unwrap()),
            }
        });
}

/// Timer selesai: bunyi tanda lalu ucapkan pesannya.
fn ring(app: &AppHandle, t: &Timer) {
    let s = app.state::<SettingsStore>().get();
    let key = match t.kind {
        TimerKind::Timer => "timer_done",
        TimerKind::Alarm => "alarm_done",
    };
    let message = crate::hands::reply(&s, key, &[&t.label]);
    log::info!("{:?} “{}” selesai", t.kind, t.label);
    crate::voice::alert(app);
    crate::assistant::say(app, &message);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        assert_eq!(duration_label(600, false), "10 menit");
        assert_eq!(duration_label(5400, false), "1 jam 30 menit");
        assert_eq!(duration_label(45, false), "45 detik");
        assert_eq!(duration_label(3600, true), "1 hour");
        assert_eq!(duration_label(125, true), "2 minutes 5 seconds");
        assert_eq!(clock_label(6, 5), "06.05");
    }

    #[test]
    fn next_clock_is_in_future_within_a_day() {
        let now = now_ms();
        for (h, m) in [(0, 0), (6, 30), (23, 59)] {
            let due = next_clock_ms(h, m);
            assert!(due > now && due <= now + 24 * 3600 * 1000 + 1000);
        }
    }

    #[test]
    fn island_prefers_nearest_timer_and_hides_far_alarms() {
        let now = now_ms();
        let t = |id, kind, mins: i64| Timer {
            id,
            kind,
            label: format!("{id}"),
            due_ms: now + mins * 60_000,
            total_secs: if kind == TimerKind::Timer { 600 } else { 0 },
        };
        let list = vec![t(1, TimerKind::Alarm, 120), t(2, TimerKind::Timer, 9)];
        assert_eq!(island_timer(&list).unwrap().label, "2");
        let list = vec![t(1, TimerKind::Alarm, 120)];
        assert!(island_timer(&list).is_none());
        let list = vec![t(1, TimerKind::Alarm, 5), t(2, TimerKind::Timer, 9)];
        let v = island_timer(&list).unwrap();
        assert!(v.alarm);
    }
}
