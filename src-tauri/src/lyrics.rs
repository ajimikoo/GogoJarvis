//! Lirik sinkron opsional (opt-in) untuk Dynamic Island lewat API terbuka LRCLIB.
//!
//! - Hanya aktif bila pengguna menyalakan opsi `island_lyrics` di Pengaturan > Umum.
//! - Cache lokal di `%LOCALAPPDATA%\id.gogojarvis.app\lyrics\` (maks 200 file, TTL 30 hari),
//!   termasuk cache negatif agar video non-lagu (podcast/YouTube biasa) tidak diulang.
//! - Pemilihan baris aktif menggunakan binary search terhadap `position_ms` (tanpa thread baru).

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::island::NowPlaying;

const CACHE_TTL_SECS: u64 = 30 * 24 * 3600;
const MAX_CACHE_FILES: usize = 200;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(4);
const USER_AGENT: &str = "GogoJarvis/1.0 (https://github.com/ajimikoo/GogoJarvis)";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricLine {
    pub time_ms: u64,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncedLyrics {
    pub key: String,
    pub lines: Arc<Vec<LyricLine>>,
}

#[derive(Debug, Serialize, Deserialize)]
struct CacheEntry {
    fetched_at: u64,
    synced: Option<String>,
}

static CACHE_DIR: OnceLock<PathBuf> = OnceLock::new();
static CURRENT_KEY: OnceLock<Mutex<Option<String>>> = OnceLock::new();

fn current_key() -> &'static Mutex<Option<String>> {
    CURRENT_KEY.get_or_init(|| Mutex::new(None))
}

/// Daftarkan folder cache lirik (`%LOCALAPPDATA%\id.gogojarvis.app\lyrics`).
pub fn init(data_dir: PathBuf) {
    let _ = CACHE_DIR.set(data_dir.join("lyrics"));
}

/// Dipanggil saat media berubah atau opsi `island_lyrics` diubah.
pub fn on_track(media: Option<&NowPlaying>, enabled: bool) {
    if !enabled {
        let mut guard = current_key().lock().unwrap_or_else(|e| e.into_inner());
        if guard.take().is_some() {
            crate::overlay::set_lyrics(None);
        }
        return;
    }

    let Some(np) = media.filter(|m| !m.title.trim().is_empty()) else {
        let mut guard = current_key().lock().unwrap_or_else(|e| e.into_inner());
        if guard.take().is_some() {
            crate::overlay::set_lyrics(None);
        }
        return;
    };

    let (artist, title) = split_track_query(&np.title, &np.artist);
    if title.is_empty() {
        *current_key().lock().unwrap_or_else(|e| e.into_inner()) = None;
        crate::overlay::set_lyrics(None);
        return;
    }
    let duration_secs = (np.duration_ms / 1000) as u32;
    let key = format!(
        "{}|{}|{}",
        artist.to_lowercase(),
        title.to_lowercase(),
        duration_secs
    );

    {
        let mut guard = current_key().lock().unwrap_or_else(|e| e.into_inner());
        if guard.as_deref() == Some(key.as_str()) {
            return;
        }
        *guard = Some(key.clone());
    }
    // Kosongkan lirik lagu lama segera saat lagu berganti.
    crate::overlay::set_lyrics(None);

    let key_task = key.clone();
    tauri::async_runtime::spawn(async move {
        let result = fetch_or_cached(&key_task, &artist, &title, duration_secs).await;
        let parsed = result.map(|lrc| {
            lrc.as_deref()
                .map(parse_lrc)
                .filter(|lines| lines.iter().any(|l| !l.text.is_empty()))
        });
        let mut guard = current_key().lock().unwrap_or_else(|e| e.into_inner());
        if guard.as_deref() != Some(key_task.as_str()) {
            return;
        }
        match parsed {
            Some(lines) => {
                crate::overlay::set_lyrics(lines.map(|lines| SyncedLyrics {
                    key: key_task,
                    lines: Arc::new(lines),
                }));
            }
            None => {
                // Gagal jaringan sementara: kosongkan kunci agar pemanggilan berikutnya bisa mengulang.
                *guard = None;
            }
        }
    });
}

/// Jendela lirik aktif terindeks: `(indeks_aktif, sebelumnya, aktif, berikutnya_berindeks)`.
pub type IndexedLyricWindow<'a> = (usize, Option<&'a str>, &'a str, Option<(usize, &'a str)>);

/// Pilih `(indeks_aktif, sebelumnya, aktif, berikutnya_berindeks)` untuk posisi lagu `pos_ms`.
pub fn active_window_indexed(lines: &[LyricLine], pos_ms: u64) -> Option<IndexedLyricWindow<'_>> {
    let idx = lines.partition_point(|l| l.time_ms <= pos_ms);
    if idx == 0 {
        return None;
    }
    let cur_idx = idx - 1;
    let current = lines[cur_idx].text.as_str();
    if current.is_empty() {
        return None;
    }
    let prev = lines[..cur_idx]
        .iter()
        .rev()
        .find(|l| !l.text.is_empty())
        .map(|l| l.text.as_str());
    let next = lines[cur_idx + 1..]
        .iter()
        .enumerate()
        .find(|(_, l)| !l.text.is_empty())
        .map(|(off, l)| (cur_idx + 1 + off, l.text.as_str()));
    Some((cur_idx, prev, current, next))
}

/// Pilih baris lirik (sebelumnya, aktif, berikutnya) untuk posisi lagu `pos_ms`.
pub fn active_window(
    lines: &[LyricLine],
    pos_ms: u64,
) -> Option<(Option<&str>, &str, Option<&str>)> {
    active_window_indexed(lines, pos_ms)
        .map(|(_, prev, cur, next)| (prev, cur, next.map(|(_, t)| t)))
}

/// Bersihkan judul lagu dari tag umum YouTube/platform lain.
pub fn clean_title(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    // Potong setelah pemisah kanal seperti " | Official Video" atau " // ...".
    for sep in [" | ", " // ", " — "] {
        if let Some((head, _)) = s.split_once(sep) {
            if !head.trim().is_empty() {
                s = head.trim().to_string();
            }
        }
    }
    // Hapus bracket/kurung yang hanya berisi label video/audio/lirik.
    let mut out = String::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let open = chars[i];
        let close = match open {
            '(' => Some(')'),
            '[' => Some(']'),
            '【' => Some('】'),
            _ => None,
        };
        if let Some(end_ch) = close {
            if let Some(rel) = chars[i + 1..].iter().position(|&c| c == end_ch) {
                let inner: String = chars[i + 1..i + 1 + rel].iter().collect();
                if is_noise_tag(&inner) {
                    i += rel + 2;
                    continue;
                }
            }
        }
        out.push(open);
        i += 1;
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_noise_tag(inner: &str) -> bool {
    let low = inner.to_lowercase();
    const NOISE: &[&str] = &[
        "official",
        "video",
        "audio",
        "lyric",
        "lirik",
        "mv",
        "m/v",
        "hd",
        "4k",
        "visualizer",
        "live",
        "remaster",
        "explicit",
        "clean",
        "full",
        "hq",
    ];
    NOISE.iter().any(|k| low.contains(k))
}

/// Ekstrak `(artis, judul)` bersih; judul YouTube `"Artis - Lagu"` dipecah bila artis kosong/kanal.
pub fn split_track_query(raw_title: &str, raw_artist: &str) -> (String, String) {
    let title_clean = clean_title(raw_title);
    let mut artist = raw_artist
        .trim()
        .trim_end_matches(" - Topic")
        .trim_end_matches(" VEVO")
        .trim()
        .to_string();
    if let Some((left, right)) = title_clean.split_once(" - ") {
        let left = left.trim();
        let right = right.trim();
        if !left.is_empty()
            && !right.is_empty()
            && (artist.is_empty()
                || artist.eq_ignore_ascii_case("youtube")
                || artist.to_lowercase().contains("vevo")
                || artist.to_lowercase().contains("official"))
        {
            artist = left.to_string();
            return (artist, clean_title(right));
        }
    }
    (artist, title_clean)
}

/// Urai format LRC (`[mm:ss.xx]teks`) menjadi daftar baris terurut menurut waktu.
pub fn parse_lrc(lrc: &str) -> Vec<LyricLine> {
    let mut out = Vec::new();
    for raw_line in lrc.lines() {
        let mut rest = raw_line.trim();
        let mut times = Vec::new();
        while let Some(after_open) = rest.strip_prefix('[') {
            let Some((tag, tail)) = after_open.split_once(']') else {
                break;
            };
            if let Some(ms) = parse_timestamp(tag) {
                times.push(ms);
                rest = tail;
            } else {
                // Tag metadata seperti [ar:...], [ti:...]: lewati baris.
                rest = tail;
                if times.is_empty() {
                    break;
                }
            }
        }
        if times.is_empty() {
            continue;
        }
        let text = rest.trim().to_string();
        for time_ms in times {
            out.push(LyricLine {
                time_ms,
                text: text.clone(),
            });
        }
    }
    out.sort_by_key(|l| l.time_ms);
    out
}

fn parse_timestamp(tag: &str) -> Option<u64> {
    let (mins, secs_part) = tag.trim().split_once(':')?;
    let m: u64 = mins.parse().ok()?;
    let (secs, frac) = match secs_part
        .split_once('.')
        .or_else(|| secs_part.split_once(':'))
    {
        Some((s, f)) => (s, f),
        None => (secs_part, "0"),
    };
    let s: u64 = secs.parse().ok()?;
    if s >= 60 {
        return None;
    }
    let ms = match frac.len() {
        0 => 0,
        1 => frac.parse::<u64>().ok()? * 100,
        2 => frac.parse::<u64>().ok()? * 10,
        _ => frac.get(..3)?.parse::<u64>().ok()?,
    };
    Some(m * 60_000 + s * 1000 + ms)
}

fn fnv1a64(s: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for b in s.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn cache_path(key: &str) -> Option<PathBuf> {
    CACHE_DIR
        .get()
        .map(|dir| dir.join(format!("{:016x}.json", fnv1a64(key))))
}

fn read_cache(key: &str) -> Option<Option<String>> {
    let path = cache_path(key)?;
    let raw = fs::read_to_string(path).ok()?;
    let entry: CacheEntry = serde_json::from_str(&raw).ok()?;
    if now_secs().saturating_sub(entry.fetched_at) > CACHE_TTL_SECS {
        return None;
    }
    Some(entry.synced)
}

fn write_cache(key: &str, synced: Option<&str>) {
    let Some(dir) = CACHE_DIR.get() else {
        return;
    };
    if fs::create_dir_all(dir).is_err() {
        return;
    }
    let Some(path) = cache_path(key) else {
        return;
    };
    let entry = CacheEntry {
        fetched_at: now_secs(),
        synced: synced.map(str::to_string),
    };
    if let Ok(json) = serde_json::to_string(&entry) {
        let _ = fs::write(path, json);
    }
    prune_cache(dir);
}

fn prune_cache(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(PathBuf, SystemTime)> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            let modified = meta.modified().unwrap_or(UNIX_EPOCH);
            Some((e.path(), modified))
        })
        .collect();
    if files.len() <= MAX_CACHE_FILES {
        return;
    }
    files.sort_by_key(|(_, t)| *t);
    let remove = files.len() - MAX_CACHE_FILES;
    for (p, _) in files.into_iter().take(remove) {
        let _ = fs::remove_file(p);
    }
}

async fn fetch_or_cached(
    key: &str,
    artist: &str,
    title: &str,
    duration_secs: u32,
) -> Option<Option<String>> {
    if let Some(cached) = read_cache(key) {
        return Some(cached);
    }
    let found = fetch_lrclib(artist, title, duration_secs).await?;
    // Hanya cache bila request selesai (termasuk hasil tidak ditemukan agar tidak spam).
    write_cache(key, found.as_deref());
    Some(found)
}

/// `Some(Some(lrc))` = ditemukan, `Some(None)` = tidak ada lirik (boleh di-cache negatif),
/// `None` = gagal jaringan (jangan di-cache).
async fn fetch_lrclib(artist: &str, title: &str, duration_secs: u32) -> Option<Option<String>> {
    if !artist.is_empty() {
        let mut url = format!(
            "https://lrclib.net/api/get?track_name={}&artist_name={}",
            crate::hands::url_encode(title),
            crate::hands::url_encode(artist),
        );
        if duration_secs > 0 {
            url.push_str(&format!("&duration={duration_secs}"));
        }
        let resp = crate::net::client()
            .get(&url)
            .timeout(REQUEST_TIMEOUT)
            .header("User-Agent", USER_AGENT)
            .send()
            .await
            .ok()?;
        if resp.status().is_success() {
            let v: Value = resp.json().await.ok()?;
            if let Some(s) = v
                .get("syncedLyrics")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                return Some(Some(s.to_string()));
            }
        } else if resp.status().as_u16() != 404 {
            return None;
        }
    }

    // Cadangan pencarian bebas (berguna untuk judul YouTube atau artis kosong).
    let query = if artist.is_empty() {
        title.to_string()
    } else {
        format!("{artist} {title}")
    };
    let search_url = format!(
        "https://lrclib.net/api/search?q={}",
        crate::hands::url_encode(&query)
    );
    let resp = crate::net::client()
        .get(&search_url)
        .timeout(REQUEST_TIMEOUT)
        .header("User-Agent", USER_AGENT)
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let list: Value = resp.json().await.ok()?;
    let best = pick_best_search_lyric(list.as_array()?, duration_secs);
    Some(best)
}

fn pick_best_search_lyric(items: &[Value], duration_secs: u32) -> Option<String> {
    items
        .iter()
        .enumerate()
        .filter_map(|(idx, item)| {
            let diff = if duration_secs > 0 {
                match item.get("duration").and_then(Value::as_f64) {
                    Some(d) => {
                        let delta = (d.round() as i64 - i64::from(duration_secs)).abs();
                        if delta > 8 {
                            return None;
                        }
                        delta
                    }
                    None => 9,
                }
            } else {
                0
            };
            let synced = item
                .get("syncedLyrics")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())?
                .to_string();
            Some((diff, idx, synced))
        })
        .min_by_key(|(diff, idx, _)| (*diff, *idx))
        .map(|(_, _, synced)| synced)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lrc_and_picks_active_window() {
        let sample = "\
[ar:Hindia]
[00:05.00]Baris satu
[00:10.50][00:25.00]Baris ulang
[00:15.250]Baris dua
[00:20.00]
";
        let lines = parse_lrc(sample);
        assert_eq!(lines.len(), 5);
        assert_eq!(active_window(&lines, 4_000), None);
        assert_eq!(
            active_window(&lines, 5_000),
            Some((None, "Baris satu", Some("Baris ulang")))
        );
        assert_eq!(
            active_window(&lines, 11_000),
            Some((Some("Baris satu"), "Baris ulang", Some("Baris dua")))
        );
        assert_eq!(
            active_window(&lines, 16_000),
            Some((Some("Baris ulang"), "Baris dua", Some("Baris ulang")))
        );
        // Baris kosong menandakan jeda instrumental.
        assert_eq!(active_window(&lines, 21_000), None);
        assert_eq!(
            active_window(&lines, 26_000),
            Some((Some("Baris dua"), "Baris ulang", None))
        );
        // Baris teks yang sama pada waktu berbeda tetap memiliki indeks berbeda.
        assert_eq!(
            active_window_indexed(&lines, 11_000),
            Some((1, Some("Baris satu"), "Baris ulang", Some((2, "Baris dua"))))
        );
        assert_eq!(
            active_window_indexed(&lines, 26_000),
            Some((4, Some("Baris dua"), "Baris ulang", None))
        );
    }

    #[test]
    fn cleans_youtube_titles() {
        assert_eq!(
            clean_title("Hindia - Evaluasi (Official Music Video) [HD]"),
            "Hindia - Evaluasi"
        );
        assert_eq!(
            split_track_query("Hindia - Evaluasi (Official Video)", "YouTube"),
            ("Hindia".into(), "Evaluasi".into())
        );
        assert_eq!(
            split_track_query("Secukupnya (Live)", "Hindia - Topic"),
            ("Hindia".into(), "Secukupnya".into())
        );
    }

    #[test]
    fn handles_non_ascii_timestamp_fraction_without_panic() {
        assert!(parse_lrc("[00:00.💖]uji\n").is_empty());
    }

    #[test]
    fn prefers_closest_duration_in_search_results() {
        let items = vec![
            serde_json::json!({"duration": 187.0, "syncedLyrics": "[00:01.00]versi jauh"}),
            serde_json::json!({"duration": 180.0, "syncedLyrics": "[00:01.00]versi pas"}),
            serde_json::json!({"duration": 200.0, "syncedLyrics": "[00:01.00]terlalu beda"}),
        ];
        assert_eq!(
            pick_best_search_lyric(&items, 180).as_deref(),
            Some("[00:01.00]versi pas")
        );
        assert_eq!(pick_best_search_lyric(&items[2..], 180), None);
    }
}
