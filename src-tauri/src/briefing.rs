//! Briefing pagi yang dibacakan: sapaan + tanggal, cuaca (Open-Meteo), jadwal hari ini
//! (alamat iCal .ics), dan 3 berita teratas (Google News RSS). Semuanya tanpa API key;
//! bagian yang gagal dilewati saja.
//!
//! Otomatis (kalau diaktifkan): sekali sehari antara 05.00–10.59, saat Jarvis diam.

use std::time::Duration;

use chrono::{Datelike, Local, NaiveDate, NaiveDateTime, TimeZone, Timelike, Utc};
use serde_json::Value;
use tauri::{AppHandle, Manager};

use crate::settings::{Settings, SettingsStore};

const TIMEOUT: Duration = Duration::from_secs(6);

async fn get(url: &str) -> Option<String> {
    let resp = crate::net::client()
        .get(url)
        .timeout(TIMEOUT)
        .header("User-Agent", "GogoJarvis/1.0 (asisten suara desktop)")
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    resp.text().await.ok()
}

// ---------- Cuaca ----------

/// Kode cuaca WMO (Open-Meteo) → kata yang enak diucapkan.
pub fn weather_text(code: i64, en: bool) -> &'static str {
    let (id, e) = match code {
        0 => ("cerah", "clear"),
        1 | 2 => ("cerah berawan", "partly cloudy"),
        3 => ("berawan", "cloudy"),
        45 | 48 => ("berkabut", "foggy"),
        51..=57 => ("gerimis", "drizzle"),
        61 | 63 | 80 | 81 => ("hujan", "rain"),
        65 | 82 => ("hujan lebat", "heavy rain"),
        66 | 67 => ("hujan dingin", "freezing rain"),
        71..=77 | 85 | 86 => ("bersalju", "snow"),
        95..=99 => ("badai petir", "thunderstorms"),
        _ => ("tidak menentu", "mixed weather"),
    };
    if en {
        e
    } else {
        id
    }
}

async fn weather(city: &str, en: bool) -> Option<String> {
    if city.is_empty() {
        return None;
    }
    let geo = get(&format!(
        "https://geocoding-api.open-meteo.com/v1/search?count=1&language={}&name={}",
        if en { "en" } else { "id" },
        crate::hands::url_encode(city)
    ))
    .await?;
    let geo: Value = serde_json::from_str(&geo).ok()?;
    let place = geo.pointer("/results/0")?;
    let (lat, lon) = (
        place.get("latitude")?.as_f64()?,
        place.get("longitude")?.as_f64()?,
    );
    let name = place.get("name").and_then(Value::as_str).unwrap_or(city);
    let fc = get(&format!(
        "https://api.open-meteo.com/v1/forecast?latitude={lat}&longitude={lon}\
         &current=temperature_2m,weather_code&daily=weather_code,temperature_2m_max,\
         temperature_2m_min,precipitation_probability_max&timezone=auto&forecast_days=1"
    ))
    .await?;
    let fc: Value = serde_json::from_str(&fc).ok()?;
    let now = fc.pointer("/current/temperature_2m")?.as_f64()?;
    let code = fc
        .pointer("/daily/weather_code/0")
        .or_else(|| fc.pointer("/current/weather_code"))?
        .as_i64()?;
    let max = fc
        .pointer("/daily/temperature_2m_max/0")
        .and_then(Value::as_f64);
    let rain = fc
        .pointer("/daily/precipitation_probability_max/0")
        .and_then(Value::as_i64);
    let mut s = if en {
        format!(
            "In {name} it's {:.0} degrees now, {} today",
            now,
            weather_text(code, true)
        )
    } else {
        format!(
            "Di {name} sekarang {:.0} derajat, hari ini {}",
            now,
            weather_text(code, false)
        )
    };
    if let Some(m) = max {
        s.push_str(&if en {
            format!(" with a high of {m:.0}")
        } else {
            format!(" dengan suhu tertinggi {m:.0}")
        });
    }
    s.push('.');
    if let Some(r) = rain.filter(|r| *r >= 40) {
        s.push_str(&if en {
            format!(" {r} percent chance of rain, bring an umbrella.")
        } else {
            format!(" Peluang hujan {r} persen, bawa payung ya.")
        });
    }
    Some(s)
}

// ---------- Jadwal (iCal) ----------

#[derive(Debug, Clone, PartialEq)]
pub struct Event {
    /// `None` = sepanjang hari.
    pub time: Option<(u32, u32)>,
    pub title: String,
}

/// Gabungkan baris lanjutan iCal (diawali spasi/tab) ke baris sebelumnya.
fn unfold(ics: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for line in ics.lines() {
        if let Some(rest) = line.strip_prefix([' ', '\t']) {
            if let Some(last) = out.last_mut() {
                last.push_str(rest);
                continue;
            }
        }
        out.push(line.trim_end_matches('\r').to_string());
    }
    out
}

/// Waktu mulai lokal dari properti DTSTART. `(tanggal, jam?)`.
fn parse_start(params: &str, value: &str) -> Option<(NaiveDate, Option<(u32, u32)>)> {
    let v = value.trim();
    if params.contains("VALUE=DATE") && !params.contains("DATE-TIME") || v.len() == 8 {
        return v
            .get(..8)
            .and_then(|s| NaiveDate::parse_from_str(s, "%Y%m%d").ok())
            .map(|d| (d, None));
    }
    let naive = NaiveDateTime::parse_from_str(v.trim_end_matches('Z'), "%Y%m%dT%H%M%S").ok()?;
    let local = if v.ends_with('Z') {
        Utc.from_utc_datetime(&naive)
            .with_timezone(&Local)
            .naive_local()
    } else {
        // TZID=…: anggap zona waktu kalender sama dengan zona PC (cukup untuk briefing).
        naive
    };
    Some((local.date(), Some((local.hour(), local.minute()))))
}

/// Acara berulang sederhana (DAILY/WEEKLY, INTERVAL, UNTIL, BYDAY) yang jatuh hari ini.
fn recurs_on(rule: &str, start: NaiveDate, day: NaiveDate) -> bool {
    if day < start {
        return false;
    }
    let get = |k: &str| {
        rule.split(';')
            .find_map(|p| p.strip_prefix(&format!("{k}=")))
            .map(str::to_string)
    };
    if let Some(until) = get("UNTIL") {
        if let Ok(u) = NaiveDate::parse_from_str(until.get(..8).unwrap_or(&until), "%Y%m%d") {
            if day > u {
                return false;
            }
        }
    }
    let interval: i64 = get("INTERVAL")
        .and_then(|i| i.parse().ok())
        .unwrap_or(1)
        .max(1);
    let days = (day - start).num_days();
    match get("FREQ").as_deref() {
        Some("DAILY") => days % interval == 0,
        Some("WEEKLY") => {
            // Minggu dihitung dari Senin minggu acara pertama.
            let start_monday =
                start - chrono::Duration::days(start.weekday().num_days_from_monday() as i64);
            let week_index = (day - start_monday).num_days().div_euclid(7);
            if week_index % interval != 0 {
                return false;
            }
            const CODES: [&str; 7] = ["MO", "TU", "WE", "TH", "FR", "SA", "SU"];
            let today = CODES[day.weekday().num_days_from_monday() as usize];
            match get("BYDAY") {
                Some(list) => list.split(',').any(|d| d.trim().ends_with(today)),
                None => day.weekday() == start.weekday(),
            }
        }
        Some("MONTHLY") => day.day() == start.day() && get("BYDAY").is_none(),
        Some("YEARLY") => day.day() == start.day() && day.month() == start.month(),
        _ => false,
    }
}

/// Acara pada `day` dari isi file .ics, urut menurut jam.
pub fn events_on(ics: &str, day: NaiveDate) -> Vec<Event> {
    let mut out = Vec::new();
    let mut in_event = false;
    let (mut start, mut title, mut rule) = (None, String::new(), String::new());
    for line in unfold(ics) {
        match line.as_str() {
            "BEGIN:VEVENT" => {
                in_event = true;
                start = None;
                title.clear();
                rule.clear();
            }
            "END:VEVENT" => {
                in_event = false;
                if let Some((date, time)) = start {
                    let hit = date == day || (!rule.is_empty() && recurs_on(&rule, date, day));
                    if hit && !title.is_empty() {
                        out.push(Event {
                            time,
                            title: title.clone(),
                        });
                    }
                }
            }
            _ if in_event => {
                let Some((name, value)) = line.split_once(':') else {
                    continue;
                };
                let (prop, params) = name.split_once(';').unwrap_or((name, ""));
                match prop {
                    "DTSTART" => start = parse_start(params, value),
                    "SUMMARY" => {
                        title = value
                            .replace("\\,", ",")
                            .replace("\\;", ";")
                            .replace("\\n", " ")
                            .trim()
                            .to_string()
                    }
                    "RRULE" => rule = value.to_string(),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    out.sort_by_key(|e| e.time.unwrap_or((0, 0)));
    out.dedup();
    out
}

async fn schedule(url: &str, en: bool) -> Option<String> {
    if url.is_empty() {
        return None;
    }
    let ics = get(url).await?;
    if !ics.contains("BEGIN:VCALENDAR") {
        return None;
    }
    let events = events_on(&ics, Local::now().date_naive());
    if events.is_empty() {
        return Some(
            if en {
                "No events on your calendar today."
            } else {
                "Tidak ada jadwal di kalender hari ini."
            }
            .into(),
        );
    }
    let items: Vec<String> = events
        .iter()
        .take(4)
        .map(|e| match e.time {
            Some((h, m)) if en => format!("{} at {h}:{m:02}", e.title),
            Some((h, m)) => format!("{} jam {h:02}.{m:02}", e.title),
            None => e.title.clone(),
        })
        .collect();
    let more = events.len().saturating_sub(items.len());
    let mut s = if en {
        format!("Today's schedule: {}.", items.join(", "))
    } else {
        format!("Jadwal hari ini: {}.", items.join(", "))
    };
    if more > 0 {
        s.push_str(&if en {
            format!(" Plus {more} more.")
        } else {
            format!(" Ditambah {more} acara lagi.")
        });
    }
    Some(s)
}

// ---------- Berita ----------

fn decode(text: &str) -> String {
    text.replace("<![CDATA[", "")
        .replace("]]>", "")
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .trim()
        .to_string()
}

/// Judul berita dari RSS, tanpa nama media di belakang (" - Kompas.com").
pub fn headlines(rss: &str, n: usize) -> Vec<String> {
    rss.split("<item>")
        .skip(1)
        .filter_map(|item| {
            let start = item.find("<title>")? + "<title>".len();
            let end = item[start..].find("</title>")? + start;
            let mut t = decode(&item[start..end]);
            if let Some(i) = t.rfind(" - ") {
                t.truncate(i);
            }
            (!t.is_empty()).then_some(t)
        })
        .take(n)
        .collect()
}

async fn news(en: bool) -> Option<String> {
    let url = if en {
        "https://news.google.com/rss?hl=en-US&gl=US&ceid=US:en"
    } else {
        "https://news.google.com/rss?hl=id&gl=ID&ceid=ID:id"
    };
    let list = headlines(&get(url).await?, 3);
    if list.is_empty() {
        return None;
    }
    Some(if en {
        format!("Top news: {}.", list.join(". "))
    } else {
        format!("Berita utama: {}.", list.join(". "))
    })
}

// ---------- Rangkai ----------

fn greeting(en: bool) -> &'static str {
    match (Local::now().hour(), en) {
        (4..=10, false) => "Selamat pagi.",
        (11..=14, false) => "Selamat siang.",
        (15..=17, false) => "Selamat sore.",
        (_, false) => "Selamat malam.",
        (4..=11, true) => "Good morning.",
        (12..=17, true) => "Good afternoon.",
        (_, true) => "Good evening.",
    }
}

/// Ambil prakiraan cuaca saja tanpa briefing penuh (memakai kota ucapan atau Pengaturan).
pub fn weather_only(city: Option<&str>, s: &Settings) -> String {
    let en = s.language == "en";
    let target = city
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .unwrap_or(s.briefing_city.trim());
    if target.is_empty() {
        return if en {
            "Mention a city or set your city in Settings under Morning briefing first.".into()
        } else {
            "Sebutkan nama kotanya, atau isi kota di Pengaturan bagian Briefing pagi dulu.".into()
        };
    }
    match tauri::async_runtime::block_on(weather(target, en)) {
        Some(text) => text,
        None if en => format!("I couldn't fetch the weather for {target} right now."),
        None => format!("Maaf, cuaca untuk {target} belum bisa diambil sekarang."),
    }
}

/// Ambil jadwal kalender hari ini saja tanpa briefing penuh.
pub fn schedule_only(s: &Settings) -> String {
    let en = s.language == "en";
    let url = s.briefing_calendar.trim();
    if url.is_empty() {
        return if en {
            "Set your calendar iCal URL in Settings under Morning briefing first.".into()
        } else {
            "Isi alamat kalender iCal di Pengaturan bagian Briefing pagi dulu.".into()
        };
    }
    match tauri::async_runtime::block_on(schedule(url, en)) {
        Some(text) => text,
        None if en => "I couldn't load your calendar right now.".into(),
        None => "Maaf, kalender belum bisa dibaca sekarang.".into(),
    }
}

/// Susun teks briefing (memanggil jaringan; jalankan di luar thread UI).
pub fn build(s: &Settings) -> String {
    let en = s.language == "en";
    let (w, sch, nw) = tauri::async_runtime::block_on(async {
        tokio::join!(
            weather(&s.briefing_city, en),
            schedule(&s.briefing_calendar, en),
            async {
                if s.briefing_news {
                    news(en).await
                } else {
                    None
                }
            }
        )
    });
    let mut parts = vec![greeting(en).to_string(), crate::hands::date_text(en)];
    parts.extend(w);
    parts.extend(sch);
    parts.extend(nw);
    if parts.len() == 2 && s.briefing_city.is_empty() {
        parts.push(
            if en {
                "Set your city and calendar in Settings to hear the weather and schedule."
            } else {
                "Isi kota dan kalender di Pengaturan supaya cuaca dan jadwal ikut dibacakan."
            }
            .into(),
        );
    }
    parts.join(" ")
}

// ---------- Otomatis sekali sehari ----------

fn stamp_path() -> Option<std::path::PathBuf> {
    crate::crashlog::dir()
        .and_then(|d| d.parent())
        .map(|d| d.join("briefing-terakhir.txt"))
}

fn already_today() -> bool {
    let today = Local::now().date_naive().to_string();
    stamp_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .is_some_and(|t| t.trim() == today)
}

fn mark_today() {
    if let Some(p) = stamp_path() {
        let _ = std::fs::write(p, Local::now().date_naive().to_string());
    }
}

static CAL_WAKE: std::sync::OnceLock<std::sync::Mutex<std::sync::mpsc::Sender<()>>> =
    std::sync::OnceLock::new();

pub fn wake_calendar_watch() {
    if let Some(tx) = CAL_WAKE.get() {
        let _ = tx.lock().unwrap_or_else(|e| e.into_inner()).send(());
    }
}

/// Pilih acara iCal terdekat hari ini yang mulai dalam 1..=15 menit ke depan.
pub fn upcoming_calendar_event(
    events: &[Event],
    now: chrono::DateTime<Local>,
) -> Option<crate::overlay::CalendarEvent> {
    let today = now.date_naive();
    let now_ts = now.timestamp();
    let mut best: Option<(i64, String)> = None;
    for ev in events {
        let Some((h, m)) = ev.time else { continue };
        let Some(naive) = today.and_hms_opt(h, m, 0) else {
            continue;
        };
        let dt = Local
            .from_local_datetime(&naive)
            .earliest()
            .or_else(|| Local.from_local_datetime(&naive).latest())?;
        let ts = dt.timestamp();
        let diff = ts - now_ts;
        if (0..=900).contains(&diff) && best.as_ref().map_or(true, |(bts, _)| ts < *bts) {
            best = Some((ts, ev.title.clone()));
        }
    }
    best.map(|(starts_at_epoch, title)| crate::overlay::CalendarEvent {
        title,
        starts_at_epoch,
    })
}

/// Pantau URL kalender iCal (bila diisi) dan tampilkan pengingat rapat 15 menit sebelumnya.
pub fn start_calendar_watch(app: &AppHandle) {
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let _ = CAL_WAKE.set(std::sync::Mutex::new(tx));
    let app = app.clone();
    std::thread::Builder::new()
        .name("jarvis-calendar".into())
        .spawn(move || {
            let mut cached_url = String::new();
            let mut cached_events: Vec<Event> = Vec::new();
            let mut last_fetch: Option<std::time::Instant> = None;

            loop {
                let s = app.state::<SettingsStore>().get();
                let url = s.briefing_calendar.trim().to_string();
                let active = s.island_enabled && s.island_calendar && !url.is_empty();
                if !active {
                    cached_events.clear();
                    last_fetch = None;
                    crate::overlay::set_calendar(None);
                    if rx.recv().is_err() {
                        return;
                    }
                    while rx.try_recv().is_ok() {}
                    continue;
                }
                let stale = url != cached_url
                    || last_fetch.map_or(true, |t| t.elapsed() >= Duration::from_secs(900));
                if stale {
                    if let Some(ics) = tauri::async_runtime::block_on(get(&url)) {
                        if ics.contains("BEGIN:VCALENDAR") {
                            cached_events = events_on(&ics, Local::now().date_naive());
                            cached_url = url;
                            last_fetch = Some(std::time::Instant::now());
                        }
                    } else {
                        last_fetch = Some(std::time::Instant::now());
                    }
                }
                crate::overlay::set_calendar(upcoming_calendar_event(&cached_events, Local::now()));
                match rx.recv_timeout(Duration::from_secs(30)) {
                    Ok(()) => while rx.try_recv().is_ok() {},
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                }
            }
        })
        .ok();
}

/// Cek tiap 5 menit; bacakan sekali sehari di pagi hari saat Jarvis sedang diam.
pub fn start(app: &AppHandle) {
    start_calendar_watch(app);
    let app = app.clone();
    std::thread::spawn(move || {
        // Beri waktu Windows dan Jarvis selesai menyala.
        std::thread::sleep(Duration::from_secs(60));
        loop {
            let s = app.state::<SettingsStore>().get();
            let hour = Local::now().hour();
            let a = app.state::<crate::assistant::Assistant>();
            if s.jarvis_enabled
                && s.briefing_auto
                && (5..11).contains(&hour)
                && !already_today()
                && !a.is_muted()
                && !a.is_busy()
            {
                mark_today();
                log::info!("briefing pagi otomatis");
                let text = build(&s);
                if !a.is_busy() {
                    crate::assistant::say(&app, &text);
                }
            }
            std::thread::sleep(Duration::from_secs(300));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    const ICS: &str = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nDTSTART;TZID=Asia/Jakarta:20261130T090000\r\nSUMMARY:Rapat\r\n  tim\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nDTSTART;VALUE=DATE:20261130\r\nSUMMARY:Ulang tahun Ibu\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nDTSTART;TZID=Asia/Jakarta:20261102T190000\r\nRRULE:FREQ=WEEKLY;BYDAY=MO,WE\r\nSUMMARY:Futsal\r\nEND:VEVENT\r\nBEGIN:VEVENT\r\nDTSTART:20261201T080000\r\nSUMMARY:Besok\r\nEND:VEVENT\r\nEND:VCALENDAR\r\n";

    #[test]
    fn parses_ics_today() {
        let day = NaiveDate::from_ymd_opt(2026, 11, 30).unwrap(); // Senin
        let ev = events_on(ICS, day);
        let titles: Vec<&str> = ev.iter().map(|e| e.title.as_str()).collect();
        assert_eq!(titles, vec!["Ulang tahun Ibu", "Rapat tim", "Futsal"]);
        assert_eq!(ev[1].time, Some((9, 0)));
        // Selasa: futsal tidak ada (hanya Senin dan Rabu).
        let tue = NaiveDate::from_ymd_opt(2026, 12, 1).unwrap();
        let t: Vec<String> = events_on(ICS, tue).into_iter().map(|e| e.title).collect();
        assert_eq!(t, vec!["Besok"]);
    }

    #[test]
    fn biweekly_interval() {
        let start = NaiveDate::from_ymd_opt(2026, 11, 2).unwrap();
        let rule = "FREQ=WEEKLY;INTERVAL=2;BYDAY=MO";
        assert!(recurs_on(
            rule,
            start,
            NaiveDate::from_ymd_opt(2026, 11, 16).unwrap()
        ));
        assert!(!recurs_on(
            rule,
            start,
            NaiveDate::from_ymd_opt(2026, 11, 9).unwrap()
        ));
    }

    #[test]
    fn parses_rss() {
        let rss = "<rss><channel><title>Google News</title><item><title>Harga beras turun - Kompas.com</title></item><item><title><![CDATA[Timnas menang &amp; lolos]]> - detikSport</title></item></channel></rss>";
        assert_eq!(
            headlines(rss, 3),
            vec!["Harga beras turun", "Timnas menang & lolos"]
        );
    }

    #[test]
    fn weather_words() {
        assert_eq!(weather_text(61, false), "hujan");
        assert_eq!(weather_text(0, true), "clear");
    }

    #[test]
    fn handles_short_and_non_ascii_ics_dates_safely() {
        assert_eq!(parse_start("", "2026"), None);
        assert_eq!(parse_start("", "é"), None);
        let d = NaiveDate::from_ymd_opt(2026, 11, 2).unwrap();
        assert!(recurs_on("FREQ=DAILY;UNTIL=é", d, d));
    }
}
