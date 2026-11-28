//! Putar musik/video tanpa "melihat" layar.
//!
//! - Spotify (dan aplikasi lain): lewat Windows Media Session (yang dipakai panel media
//!   di taskbar). Jarvis menunggu sampai sesi aplikasinya muncul lalu mengirim Play khusus
//!   ke aplikasi itu, di latar belakang, jadi jawaban dan overlay tidak ikut menunggu.
//! - YouTube: ambil ID video pertama dari halaman hasil pencarian, lalu buka
//!   `youtube.com/watch?v=…` yang langsung memutar sendiri.

use std::time::Duration;

use super::system::{self, Key};

#[cfg(windows)]
const POLL: Duration = Duration::from_millis(300);

/// Putar aplikasi `app` (mis. "spotify") begitu sesi medianya siap, di thread latar.
/// Kalau sesinya tidak muncul dalam `timeout`, kirim tombol media biasa sebagai cadangan.
pub fn play_when_ready(app: &str, timeout: Duration) {
    let app = app.to_lowercase();
    std::thread::spawn(move || {
        if !play_session(&app, timeout) {
            log::info!("sesi media “{app}” tidak ditemukan, pakai tombol media");
            system::press(Key::PlayPause, 1);
        }
    });
}

/// Setelah membuka `spotify:track:…`: tunggu sampai sesi `app` menampilkan judul `title`,
/// lalu pastikan berputar. Kalau judul lain yang tampil, Play tidak dikirim supaya
/// tidak malah melanjutkan lagu lama.
pub fn play_title_when_ready(app: &str, title: &str, timeout: Duration) {
    let (app, title) = (app.to_lowercase(), title.to_lowercase());
    std::thread::spawn(move || {
        if !play_title(&app, &title, timeout) {
            log::warn!("“{title}” tidak muncul di sesi media “{app}”");
        }
    });
}

#[cfg(windows)]
fn play_title(app: &str, title: &str, timeout: Duration) -> bool {
    let until = std::time::Instant::now() + timeout;
    while std::time::Instant::now() < until {
        if let Some(session) = imp::find(app) {
            let now = imp::title(&session).unwrap_or_default().to_lowercase();
            if !now.is_empty() && (now.contains(title) || title.contains(&now)) {
                if imp::is_playing(&session) {
                    log::info!("memutar “{title}” di “{app}”");
                    return true;
                }
                imp::play(&session);
            }
        }
        std::thread::sleep(POLL);
    }
    false
}

#[cfg(not(windows))]
fn play_title(_app: &str, _title: &str, _timeout: Duration) -> bool {
    false
}

/// Ada sesi media milik `app` saat ini? (mis. Spotify sudah berjalan)
pub fn has_session(app: &str) -> bool {
    imp::find(&app.to_lowercase()).is_some()
}

#[cfg(windows)]
fn play_session(app: &str, timeout: Duration) -> bool {
    let until = std::time::Instant::now() + timeout;
    loop {
        if let Some(session) = imp::find(app) {
            // Sesi baru muncul belum tentu langsung menerima perintah: coba beberapa kali.
            for _ in 0..10 {
                if imp::is_playing(&session) || imp::play(&session) {
                    // Pastikan benar-benar berputar (Spotify kadang mengabaikan Play pertama).
                    std::thread::sleep(Duration::from_millis(700));
                    if imp::is_playing(&session) {
                        log::info!("memutar sesi media “{app}”");
                        return true;
                    }
                }
                if std::time::Instant::now() >= until {
                    return false;
                }
                std::thread::sleep(POLL);
            }
        }
        if std::time::Instant::now() >= until {
            return false;
        }
        std::thread::sleep(POLL);
    }
}

#[cfg(not(windows))]
fn play_session(_app: &str, _timeout: Duration) -> bool {
    false
}

#[cfg(windows)]
mod imp {
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    };

    pub fn find(app: &str) -> Option<Session> {
        let manager = Manager::RequestAsync().ok()?.join().ok()?;
        let sessions = manager.GetSessions().ok()?;
        sessions.into_iter().find(|s| {
            s.SourceAppUserModelId()
                .map(|id| id.to_string_lossy().to_lowercase().contains(app))
                .unwrap_or(false)
        })
    }

    pub fn is_playing(s: &Session) -> bool {
        s.GetPlaybackInfo()
            .and_then(|i| i.PlaybackStatus())
            .map(|st| st == Status::Playing)
            .unwrap_or(false)
    }

    pub fn title(s: &Session) -> Option<String> {
        let props = s.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
        Some(props.Title().ok()?.to_string_lossy())
    }

    pub fn play(s: &Session) -> bool {
        s.TryPlayAsync().and_then(|op| op.join()).unwrap_or(false)
    }
}

#[cfg(not(windows))]
mod imp {
    pub struct Session;
    pub fn find(_app: &str) -> Option<Session> {
        None
    }
}

/// Cari video YouTube pertama untuk `query` dan kembalikan URL tontonnya.
/// Gagal (offline, format halaman berubah) → `None`, pemanggil membuka halaman pencarian.
pub fn youtube_first_video(query: &str) -> Option<String> {
    let url = youtube_search_url(query);
    let html = tauri::async_runtime::block_on(async {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(6))
            .user_agent(
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
                 (KHTML, like Gecko) Chrome/130.0 Safari/537.36",
            )
            .build()
            .ok()?;
        client
            .get(&url)
            .header("Accept-Language", "id-ID,id;q=0.9,en;q=0.8")
            .send()
            .await
            .ok()?
            .text()
            .await
            .ok()
    })?;
    first_video_id(&html).map(|id| format!("https://www.youtube.com/watch?v={id}"))
}

pub fn youtube_search_url(query: &str) -> String {
    format!(
        "https://www.youtube.com/results?search_query={}",
        super::url_encode(query)
    )
}

/// ID video pertama di halaman hasil pencarian (lewati iklan/Shorts yang tidak punya
/// `videoRenderer`, kalau penanda itu ada).
fn first_video_id(html: &str) -> Option<String> {
    let start = html.find("\"videoRenderer\"").unwrap_or(0);
    let rest = &html[start..];
    let key = "\"videoId\":\"";
    let at = rest.find(key)? + key.len();
    let id: String = rest[at..]
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .collect();
    (id.len() == 11).then_some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn video_id_from_results_page() {
        let html = r#"{"adSlot":{"videoId":"AAAAAAAAAAA"}},{"videoRenderer":{"videoId":"dQw4w9WgXcQ","thumbnail":{}}}"#;
        assert_eq!(first_video_id(html).as_deref(), Some("dQw4w9WgXcQ"));
        let plain = r#"..."videoId":"abcdefghijk"..."#;
        assert_eq!(first_video_id(plain).as_deref(), Some("abcdefghijk"));
        assert_eq!(first_video_id("tidak ada"), None);
    }
}
