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
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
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

static RING_GEN: AtomicU64 = AtomicU64::new(0);
static RINGING: AtomicBool = AtomicBool::new(false);
static LAST_STOPPED_AT: OnceLock<Mutex<Option<Instant>>> = OnceLock::new();

fn last_stopped() -> &'static Mutex<Option<Instant>> {
    LAST_STOPPED_AT.get_or_init(|| Mutex::new(None))
}

#[cfg_attr(not(test), allow(dead_code))]
pub fn is_ringing() -> bool {
    RINGING.load(Ordering::SeqCst)
}

/// Hentikan bunyi alarm yang sedang berlangsung (dari barge-in, pintasan, atau perintah suara).
/// Mengembalikan `true` bila saat itu ada alarm yang sedang berbunyi.
pub fn stop_ringing() -> bool {
    RING_GEN.fetch_add(1, Ordering::SeqCst);
    let was_ringing = RINGING.swap(false, Ordering::SeqCst);
    crate::overlay::set_alarm_ringing(None);
    if was_ringing {
        *last_stopped().lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
        log::info!("alarm dihentikan pengguna");
    }
    was_ringing
}

/// Hentikan hanya bila sesi bunyi aktif masih ber-ID `id` (mencegah klik terlambat menutup
/// alarm berikutnya yang kebetulan berbunyi).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn stop_ringing_id(id: u64) -> bool {
    if RINGING.load(Ordering::SeqCst) && RING_GEN.load(Ordering::SeqCst) == id {
        stop_ringing()
    } else {
        false
    }
}

/// True sekali bila pengguna baru saja memotong bunyi alarm (via wake word/pintasan)
/// dan langsung mengucapkan "berhenti" / "matikan alarm".
pub fn take_recently_stopped() -> bool {
    let mut guard = last_stopped().lock().unwrap_or_else(|e| e.into_inner());
    guard
        .take()
        .is_some_and(|at| at.elapsed() < RECENT_STOP_WINDOW)
}

pub fn clear_recently_stopped() {
    *last_stopped().lock().unwrap_or_else(|e| e.into_inner()) = None;
}

fn ring_alive(gen: u64) -> bool {
    RINGING.load(Ordering::SeqCst) && RING_GEN.load(Ordering::SeqCst) == gen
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
    gen: u64,
}

impl Drop for RingGuard {
    fn drop(&mut self) {
        if RING_GEN.load(Ordering::SeqCst) == self.gen {
            RINGING.store(false, Ordering::SeqCst);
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
    // Abaikan alarm lama yang sudah terlewat lebih dari 1 menit saat PC mati.
    let mut alarms: Vec<Alarm> = fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<Vec<Alarm>>(&t).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|a| a.fire_at >= now - 60)
        .collect();
    alarms.sort_by_key(|a| a.fire_at);
    alarms.truncate(MAX);
    let next_id = alarms.iter().map(|a| a.id).max().unwrap_or(0) + 1;
    let mut s = store().lock().unwrap_or_else(|e| e.into_inner());
    s.path = Some(path);
    s.next_id = next_id;
    s.alarms = alarms;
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
            serde_json::to_string_pretty(&s.alarms).unwrap_or_default(),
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
    s.alarms.retain(|a| a.id != id);
    s.paused.remove(&id);
    if s.alarms.len() == prev_alarms.len() {
        return Ok(false);
    }
    if let Err(e) = save(&s) {
        s.alarms = prev_alarms;
        return Err(e);
    }
    notify(&s.alarms, &s.paused);
    Ok(true)
}

/// Jeda atau lanjutkan hitung mundur timer tertentu dari Dynamic Island.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn toggle_pause_id(id: u64) {
    let mut s = store().lock().unwrap_or_else(|e| e.into_inner());
    let now = Local::now().timestamp();
    if let Some(rem) = s.paused.remove(&id) {
        if let Some(a) = s.alarms.iter_mut().find(|a| a.id == id) {
            a.fire_at = now.saturating_add(rem as i64);
        }
        s.alarms.sort_by_key(|a| a.fire_at);
        let _ = save(&s);
    } else if let Some(a) = s.alarms.iter().find(|a| a.id == id) {
        let rem = (a.fire_at - now).max(1) as u64;
        s.paused.insert(id, rem);
    }
    notify(&s.alarms, &s.paused);
}

/// Tambah durasi timer aktif/terjeda (mis. +1 menit dari tombol pulau).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn add_seconds_id(id: u64, extra_secs: u64) {
    let mut s = store().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(rem) = s.paused.get_mut(&id) {
        *rem = rem.saturating_add(extra_secs);
    } else if let Some(a) = s.alarms.iter_mut().find(|a| a.id == id) {
        a.fire_at = a.fire_at.saturating_add(extra_secs as i64);
        s.alarms.sort_by_key(|a| a.fire_at);
        let _ = save(&s);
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

/// Batalkan alarm yang cocok dengan `filter` (atau semua alarm bila `filter` kosong).
pub fn cancel(filter: Option<&str>) -> Result<usize, String> {
    let mut s = store().lock().unwrap_or_else(|e| e.into_inner());
    let prev_alarms = s.alarms.clone();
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

/// Mulai pemantau alarm di latar belakang.
/// Setiap alarm yang jatuh tempo diulang hingga `RING_REPEATS` (5×) atau hingga dihentikan pengguna.
pub fn start(app: &AppHandle) {
    let _ = APP.set(app.clone());
    let app = app.clone();
    // Alarm dari alarms.json yang sudah dekat langsung tampil di pulau.
    {
        let s = store().lock().unwrap_or_else(|e| e.into_inner());
        notify(&s.alarms, &s.paused);
    }
    std::thread::Builder::new()
        .name("jarvis-alarm".into())
        .spawn(move || loop {
            let due = take_due(Local::now().timestamp());
            if due.is_empty() {
                // Alarm jauh baru masuk jendela satu jam: tampilkan di pulau (sekali per menit cukup).
                if Local::now().second() == 0 {
                    // Dipegang kuncinya supaya tidak menimpa hasil batal/tambah yang bersamaan.
                    let s = store().lock().unwrap_or_else(|e| e.into_inner());
                    crate::overlay::set_timer(island_timer_with_paused(
                        &s.alarms,
                        &s.paused,
                        Local::now().timestamp(),
                    ));
                }
                std::thread::sleep(Duration::from_secs(1));
                continue;
            }
            let s = app.state::<SettingsStore>().get();
            let en = s.language == "en";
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
                .into_iter()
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
            let combined = msgs.join(" ");
            log::info!("alarm berbunyi: {combined}");

            let gen = RING_GEN.fetch_add(1, Ordering::SeqCst) + 1;
            RINGING.store(true, Ordering::SeqCst);
            clear_recently_stopped();
            let _guard = RingGuard { gen };

            for attempt in 1..=RING_REPEATS {
                if !ring_alive(gen) {
                    break;
                }
                let s = app.state::<SettingsStore>().get();
                let en = s.language == "en";
                crate::overlay::set_alarm_ringing(Some(crate::overlay::AlarmRinging {
                    id: gen,
                    title: title.clone(),
                    body: combined.clone(),
                    en,
                    attempt: attempt as u8,
                    total: RING_REPEATS as u8,
                }));
                crate::voice::play_alarm_ringtone_until(
                    &app,
                    &s.alarm_ringtone,
                    &s.alarm_custom_tones,
                    6,
                    false,
                    || ring_alive(gen),
                );
                if !ring_alive(gen) {
                    break;
                }
                if let Err(e) = crate::voice::speak(&app, &combined, || ring_alive(gen)) {
                    log::warn!("alarm suara: {e}");
                }
                if !ring_alive(gen) {
                    break;
                }
                if attempt < RING_REPEATS && !sleep_while_alive(RING_PAUSE, &|| ring_alive(gen)) {
                    break;
                }
            }
        })
        .ok();
}

#[cfg(test)]
mod tests {
    use super::*;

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
        clear_recently_stopped();

        let gen = RING_GEN.fetch_add(1, Ordering::SeqCst) + 1;
        RINGING.store(true, Ordering::SeqCst);
        assert!(ring_alive(gen));
        assert!(is_ringing());

        // ID sesi lama tidak boleh menghentikan alarm baru.
        assert!(!stop_ringing_id(gen.saturating_sub(1)));
        assert!(is_ringing());

        assert!(stop_ringing_id(gen));
        assert!(!is_ringing());
        assert!(!ring_alive(gen));
        assert!(take_recently_stopped());
        assert!(!take_recently_stopped());

        // `sleep_while_alive` langsung keluar saat kondisi mati.
        assert!(!sleep_while_alive(Duration::from_secs(5), &|| false));
        assert!(sleep_while_alive(Duration::from_millis(1), &|| true));
    }
}
