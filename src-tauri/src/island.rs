//! Pemutar mini di pulau: lagu yang sedang diputar dari Windows Media Session (panel media
//! di taskbar), jadi Spotify, YouTube di browser, dan pemutar lain terbaca tanpa API.
//!
//! Windows memberi tahu saat lagu berganti, diputar/dijeda, digeser, atau aplikasinya
//! berganti. Selama ada media, baca ulang sesi berkala untuk menjaga status jika event
//! terlambat. Tanpa media, thread tidur sampai dibangunkan.

use serde::Serialize;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

use crate::overlay;
use crate::settings::SettingsStore;

const MEDIA_CHECK: Duration = Duration::from_secs(2);
/// Musik dijeda lebih lama dari ini → pemutar mini disembunyikan.
const PAUSE_KEEP: Duration = Duration::from_secs(10);

/// Alasan thread pemutar dibangunkan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Wake {
    /// Lagu, status putar, atau posisi berubah.
    Media,
    /// Metadata berubah, termasuk kemungkinan sampul baru.
    #[cfg_attr(not(windows), allow(dead_code))]
    Artwork,
    /// Aplikasi yang memegang sesi media berganti: pasang ulang pendengar event.
    #[cfg_attr(not(windows), allow(dead_code))]
    Session,
    /// Pengaturan berubah (mode pulau / pemutar dinyalakan atau dimatikan).
    Settings,
}

static WAKE: OnceLock<Mutex<Sender<Wake>>> = OnceLock::new();

/// Bangunkan thread pemutar (dipanggil event Windows dan saat pengaturan disimpan).
pub fn wake(why: Wake) {
    if let Some(tx) = WAKE.get() {
        let _ = tx.lock().unwrap_or_else(|e| e.into_inner()).send(why);
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Artwork {
    pub side: u32,
    /// BGRA premultiplied, siap diunggah ke Direct2D.
    pub pixels: Vec<u8>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq, Default)]
pub struct NowPlaying {
    /// Nama sumber yang mudah dikenali, mis. "Spotify", "Chrome".
    pub source: String,
    /// Sumbernya Spotify (warna indikator di pulau).
    pub spotify: bool,
    /// Warna aksen adaptif dari sampul album (RGB 24-bit, kontras aman di hitam).
    pub accent: u32,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    /// Posisi dan durasi lagu (ms) saat dibaca; 0 = tidak diketahui.
    pub position_ms: u64,
    pub duration_ms: u64,
    pub can_seek: bool,
    #[serde(skip)]
    pub artwork: Option<Arc<Artwork>>,
}

/// Ekstrak warna aksen dominan yang cerah dan kontras dari piksel sampul album BGRA.
pub fn dominant_accent(artwork: Option<&Artwork>, spotify: bool) -> u32 {
    let fallback = if spotify { 0x30D158 } else { 0x6298EA };
    let Some(art) = artwork else {
        return fallback;
    };
    if art.pixels.len() < 4 {
        return fallback;
    }
    let mut buckets = [(0.0f32, 0.0f32, 0.0f32, 0.0f32); 12];
    let step = (art.pixels.len() / 4 / 256).max(1) * 4;
    for px in art.pixels.chunks_exact(step) {
        let a = px[3];
        if a < 64 {
            continue;
        }
        let af = f32::from(a) / 255.0;
        let r = (f32::from(px[2]) / af).min(255.0);
        let g = (f32::from(px[1]) / af).min(255.0);
        let b = (f32::from(px[0]) / af).min(255.0);
        let max_c = r.max(g).max(b);
        let min_c = r.min(g).min(b);
        let chroma = max_c - min_c;
        if max_c < 32.0 || chroma < 18.0 {
            continue;
        }
        let mut hue = if (max_c - r).abs() < f32::EPSILON {
            ((g - b) / chroma).rem_euclid(6.0)
        } else if (max_c - g).abs() < f32::EPSILON {
            (b - r) / chroma + 2.0
        } else {
            (r - g) / chroma + 4.0
        };
        if hue < 0.0 {
            hue += 6.0;
        }
        let idx = ((hue * 2.0).floor() as usize).min(11);
        let sat = chroma / max_c.max(1.0);
        let weight = chroma * (0.35 + sat);
        let bkt = &mut buckets[idx];
        bkt.0 += weight;
        bkt.1 += r * weight;
        bkt.2 += g * weight;
        bkt.3 += b * weight;
    }
    let Some(&(best_w, sr, sg, sb)) = buckets
        .iter()
        .filter(|b| b.0 > 0.0)
        .max_by(|a, b| a.0.total_cmp(&b.0))
    else {
        return fallback;
    };
    let mut r = sr / best_w;
    let mut g = sg / best_w;
    let mut b = sb / best_w;
    // Tingkatkan kecerahan agar tetap terbaca jelas di atas latar #000000.
    let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    if luma < 120.0 {
        let boost = (138.0 / luma.max(24.0)).min(3.5);
        r = (r * boost + 24.0).clamp(0.0, 255.0);
        g = (g * boost + 24.0).clamp(0.0, 255.0);
        b = (b * boost + 24.0).clamp(0.0, 255.0);
    }
    (u32::from(r.round() as u8) << 16)
        | (u32::from(g.round() as u8) << 8)
        | u32::from(b.round() as u8)
}

impl NowPlaying {
    /// Sama secara tampilan (posisi lagu diabaikan, overlay menghitungnya sendiri).
    fn same_view(&self, other: &Self) -> bool {
        self.source == other.source
            && self.accent == other.accent
            && self.title == other.title
            && self.artist == other.artist
            && self.playing == other.playing
            && self.duration_ms == other.duration_ms
            && self.can_seek == other.can_seek
            && self.artwork == other.artwork
    }
}

pub fn start(app: &AppHandle) {
    let (tx, rx) = mpsc::channel();
    let _ = WAKE.set(Mutex::new(tx.clone()));
    let app = app.clone();
    std::thread::spawn(move || {
        let mut reader = imp::Reader::new(tx);
        let mut last: Option<(NowPlaying, Instant)> = None;
        let mut paused_since: Option<Instant> = None;
        let mut why = Wake::Settings;
        loop {
            let s = app.state::<SettingsStore>().snapshot();
            let enabled = s.island_enabled && s.island_media;
            if !enabled {
                reader.stop();
            } else if matches!(why, Wake::Session | Wake::Settings) {
                reader.listen();
            }
            let now = if enabled {
                reader.read(why >= Wake::Artwork)
            } else {
                None
            };

            // Dijeda: tetap tampil sebentar, lalu hilang. `until` = kapan perlu bangun lagi.
            let mut until: Option<Duration> = None;
            let visible = now.filter(|np| {
                if np.playing {
                    paused_since = None;
                    return true;
                }
                let since = paused_since.get_or_insert_with(Instant::now).elapsed();
                until = PAUSE_KEEP.checked_sub(since);
                until.is_some()
            });
            let has_media = visible.is_some();
            let lyrics_enabled = enabled && s.island_lyrics;
            let media_changed = changed(last.as_ref(), visible.as_ref());
            if media_changed {
                last = visible.clone().map(|np| (np, Instant::now()));
                overlay::set_media(&app, visible.clone());
            }
            if media_changed || why == Wake::Settings {
                crate::lyrics::on_track(visible.as_ref(), lyrics_enabled);
            }

            let timeout = match (has_media, until) {
                (true, Some(u)) => Some(u.min(MEDIA_CHECK)),
                (true, None) => Some(MEDIA_CHECK),
                (false, _) => None,
            };
            let next = match timeout {
                Some(t) => match rx.recv_timeout(t) {
                    Ok(w) => Some(w),
                    Err(RecvTimeoutError::Timeout) => Some(Wake::Media),
                    Err(RecvTimeoutError::Disconnected) => None,
                },
                None => rx.recv().ok(),
            };
            let Some(mut w) = next else { return };
            // Event sering datang beruntun (judul, artis, sampul): kumpulkan dulu sebentar.
            std::thread::sleep(Duration::from_millis(120));
            while let Ok(more) = rx.try_recv() {
                w = w.max(more);
            }
            why = w;
        }
    });
}

/// Perlu kirim ulang ke overlay? Ya kalau tampilannya berubah, atau posisinya melompat
/// (lagu digeser / SMTC drift) lebih dari 450 ms dari perkiraan overlay.
fn changed(last: Option<&(NowPlaying, Instant)>, now: Option<&NowPlaying>) -> bool {
    match (last, now) {
        (None, None) => false,
        (Some((a, at)), Some(b)) => {
            if !a.same_view(b) {
                return true;
            }
            if b.duration_ms == 0 {
                return false;
            }
            if !b.playing {
                return a.position_ms != b.position_ms;
            }
            let expected = a.position_ms + at.elapsed().as_millis() as u64;
            expected.abs_diff(b.position_ms) > 450
        }
        _ => true,
    }
}

/// Tombol di pemutar mini: "prev", "toggle", atau "next".
#[tauri::command]
pub fn media_control(action: String) -> Result<(), String> {
    imp::control(&action)
}

/// Jeda pemutar media Windows sekali saja kalau sedang berstatus Playing.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn pause_if_playing() {
    imp::pause_if_playing();
}

#[cfg(windows)]
pub fn fullscreen_busy() -> bool {
    imp::fullscreen_busy()
}

#[cfg(windows)]
pub fn seek(position_ms: u64) -> Result<(), String> {
    imp::seek(position_ms)
}

/// Nama sumber dari AppUserModelId sesi media, mis. "Spotify.exe" → "Spotify",
/// "Chrome" → "Chrome", "Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic" → "Media Player".
#[cfg_attr(not(windows), allow(dead_code))]
pub fn source_label(app_id: &str, subtitle: &str) -> (String, bool) {
    let id = app_id.to_lowercase();
    let known: &[(&str, &str)] = &[
        ("spotify", "Spotify"),
        ("youtubemusic", "YouTube Music"),
        ("youtube", "YouTube"),
        ("msedge", "Edge"),
        ("chrome", "Chrome"),
        ("firefox", "Firefox"),
        ("brave", "Brave"),
        ("opera", "Opera"),
        ("zunemusic", "Media Player"),
        ("zunevideo", "Film & TV"),
        ("vlc", "VLC"),
    ];
    if let Some((_, name)) = known.iter().find(|(k, _)| id.contains(k)) {
        if matches!(*name, "Edge" | "Chrome" | "Firefox" | "Brave" | "Opera") {
            let site = match subtitle.trim().to_ascii_lowercase().as_str() {
                "youtube music" | "music.youtube.com" => Some("YouTube Music"),
                "youtube" | "youtube.com" | "www.youtube.com" => Some("YouTube"),
                _ => None,
            };
            if let Some(site) = site {
                return (site.into(), false);
            }
        }
        return (name.to_string(), *name == "Spotify");
    }
    let last = app_id
        .rsplit(['!', '\\', '/'])
        .next()
        .unwrap_or(app_id)
        .trim_end_matches(".exe")
        .trim_end_matches(".EXE");
    let mut chars = last.chars();
    let name = match chars.next() {
        Some(c) => c.to_uppercase().chain(chars).collect(),
        None => "Media".to_string(),
    };
    (name, false)
}

/// Mendekode byte gambar (PNG/ICO/BMP/JPG) menjadi `Artwork` BGRA premultiplied berukuran maksimal `max_size`.
#[cfg(windows)]
pub(crate) fn decode_artwork_bytes(bytes: &[u8], max_size: u32) -> Option<Artwork> {
    imp::decode_artwork_bytes(bytes, max_size)
}

#[cfg(windows)]
mod imp {
    use super::{source_label, Artwork, NowPlaying};
    use std::sync::Arc;
    use windows::Graphics::Imaging::{
        BitmapAlphaMode, BitmapDecoder, BitmapPixelFormat, BitmapTransform, ColorManagementMode,
        ExifOrientationMode,
    };
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session,
        GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionMediaProperties as MediaProperties,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    };

    use super::{wake, Wake};
    use std::sync::mpsc::Sender;
    use windows::Foundation::TypedEventHandler;

    /// Pendengar event yang hanya membangunkan thread pemutar.
    fn ping<S, A>(event: Wake) -> TypedEventHandler<S, A>
    where
        S: windows::core::RuntimeType + 'static,
        A: windows::core::RuntimeType + 'static,
    {
        TypedEventHandler::new(move |_, _| {
            wake(event);
            Ok(())
        })
    }

    /// Pembaca sesi media yang mendengarkan event Windows, bukan mengecek berkala.
    type TrackKey = (String, String, String);

    pub struct Reader {
        tx: Sender<Wake>,
        manager: Option<(Manager, i64)>,
        /// Sesi yang sedang didengarkan + token event-nya (untuk dilepas saat berganti).
        session: Option<(Session, [i64; 3])>,
        track: Option<TrackKey>,
        artwork: Option<Arc<Artwork>>,
    }

    impl Reader {
        pub fn new(tx: Sender<Wake>) -> Self {
            Self {
                tx,
                manager: None,
                session: None,
                track: None,
                artwork: None,
            }
        }

        /// Pasang pendengar: sesi aktif berganti (manager) dan perubahan di sesi aktif.
        pub fn listen(&mut self) {
            if self.manager.is_none() {
                let Some(m) = Manager::RequestAsync().ok().and_then(|op| op.join().ok()) else {
                    return;
                };
                let tx = self.tx.clone();
                let handler = TypedEventHandler::new(move |_, _| {
                    let _ = tx.send(Wake::Session);
                    Ok(())
                });
                match m.CurrentSessionChanged(&handler) {
                    Ok(token) => self.manager = Some((m, token)),
                    Err(e) => log::warn!("pulau: event sesi media gagal dipasang: {e}"),
                }
            }
            self.drop_session();
            let Some((m, _)) = &self.manager else { return };
            let Ok(s) = m.GetCurrentSession() else { return };
            let on = |s: &Session| -> windows::core::Result<[i64; 3]> {
                Ok([
                    s.MediaPropertiesChanged(&ping(Wake::Artwork))?,
                    s.PlaybackInfoChanged(&ping(Wake::Media))?,
                    s.TimelinePropertiesChanged(&ping(Wake::Media))?,
                ])
            };
            match on(&s) {
                Ok(tokens) => self.session = Some((s, tokens)),
                Err(e) => log::warn!("pulau: event lagu gagal dipasang: {e}"),
            }
        }

        fn drop_session(&mut self) {
            self.track = None;
            self.artwork = None;
            if let Some((s, [a, b, c])) = self.session.take() {
                let _ = s.RemoveMediaPropertiesChanged(a);
                let _ = s.RemovePlaybackInfoChanged(b);
                let _ = s.RemoveTimelinePropertiesChanged(c);
            }
        }

        /// Mode pemutar dimatikan: lepas semua pendengar.
        pub fn stop(&mut self) {
            self.drop_session();
            if let Some((m, token)) = self.manager.take() {
                let _ = m.RemoveCurrentSessionChanged(token);
            }
        }

        pub fn read(&mut self, refresh_artwork: bool) -> Option<NowPlaying> {
            let s = &self.session.as_ref()?.0;
            let props = s.TryGetMediaPropertiesAsync().ok()?.join().ok()?;
            let title = props.Title().ok()?.to_string_lossy().trim().to_string();
            if title.is_empty() {
                return None;
            }
            let artist = props
                .Artist()
                .map(|a| a.to_string_lossy().trim().to_string())
                .unwrap_or_default();
            let id = s
                .SourceAppUserModelId()
                .map(|i| i.to_string_lossy())
                .unwrap_or_default();
            let subtitle = props
                .Subtitle()
                .map(|s| s.to_string_lossy())
                .unwrap_or_default();
            let (source, spotify) = source_label(&id, &subtitle);
            let info = s.GetPlaybackInfo().ok();
            let playing =
                info.as_ref().and_then(|i| i.PlaybackStatus().ok()) == Some(Status::Playing);
            let can_seek = info
                .and_then(|i| i.Controls().ok())
                .and_then(|c| c.IsPlaybackPositionEnabled().ok())
                .unwrap_or(false);
            let track = (id, title.clone(), artist.clone());
            if refresh_artwork || self.track.as_ref() != Some(&track) {
                let artwork = thumbnail(&props).map(Arc::new);
                if self.artwork != artwork {
                    self.artwork = artwork;
                }
                self.track = Some(track);
            }
            let accent = super::dominant_accent(self.artwork.as_deref(), spotify);
            let (position_ms, duration_ms) = timeline(s, playing);
            Some(NowPlaying {
                source,
                spotify,
                accent,
                title,
                artist,
                playing,
                position_ms,
                duration_ms,
                can_seek,
                artwork: self.artwork.clone(),
            })
        }
    }

    fn thumbnail(props: &MediaProperties) -> Option<Artwork> {
        let stream = props.Thumbnail().ok()?.OpenReadAsync().ok()?.join().ok()?;
        if !(1..=4 * 1024 * 1024).contains(&stream.Size().ok()?) {
            return None;
        }
        let decoder = BitmapDecoder::CreateAsync(&stream).ok()?.join().ok()?;
        decode_artwork(&decoder)
    }

    pub(super) fn decode_artwork_bytes(bytes: &[u8], max_limit: u32) -> Option<Artwork> {
        use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};

        if bytes.is_empty() || bytes.len() > 8 * 1024 * 1024 {
            return None;
        }
        let stream = InMemoryRandomAccessStream::new().ok()?;
        let output = stream.GetOutputStreamAt(0).ok()?;
        let writer = DataWriter::CreateDataWriter(&output).ok()?;
        writer.WriteBytes(bytes).ok()?;
        writer.StoreAsync().ok()?.join().ok()?;
        writer.DetachStream().ok()?;
        let decoder = BitmapDecoder::CreateAsync(&stream).ok()?.join().ok()?;
        decode_artwork_with_max(&decoder, max_limit)
    }

    fn decode_artwork(decoder: &BitmapDecoder) -> Option<Artwork> {
        decode_artwork_with_max(decoder, 128)
    }

    fn decode_artwork_with_max(decoder: &BitmapDecoder, max_limit: u32) -> Option<Artwork> {
        let (width, height) = (decoder.PixelWidth().ok()?, decoder.PixelHeight().ok()?);
        if !(1..=4096).contains(&width) || !(1..=4096).contains(&height) {
            return None;
        }
        let longest = width.max(height);
        let max_size = longest.min(max_limit.max(1));
        let w = (width * max_size / longest).max(1);
        let h = (height * max_size / longest).max(1);
        let transform = BitmapTransform::new().ok()?;
        transform.SetScaledWidth(w).ok()?;
        transform.SetScaledHeight(h).ok()?;
        let pixels = decoder
            .GetPixelDataTransformedAsync(
                BitmapPixelFormat::Bgra8,
                BitmapAlphaMode::Premultiplied,
                &transform,
                ExifOrientationMode::IgnoreExifOrientation,
                ColorManagementMode::DoNotColorManage,
            )
            .ok()?
            .join()
            .ok()?
            .DetachPixelData()
            .ok()?;
        if pixels.len() != (w * h * 4) as usize {
            return None;
        }
        let side = w.min(h);
        let x = ((w - side) / 2 * 4) as usize;
        let y = ((h - side) / 2) as usize;
        let pixels = pixels
            .chunks_exact((w * 4) as usize)
            .skip(y)
            .take(side as usize)
            .flat_map(|row| &row[x..x + (side * 4) as usize])
            .copied()
            .collect();
        Some(Artwork { side, pixels })
    }

    #[cfg(test)]
    #[test]
    fn decodes_png_from_windows_media_stream() {
        use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};

        let stream = InMemoryRandomAccessStream::new().unwrap();
        let output = stream.GetOutputStreamAt(0).unwrap();
        let writer = DataWriter::CreateDataWriter(&output).unwrap();
        writer
            .WriteBytes(include_bytes!("../icons/32x32.png"))
            .unwrap();
        writer.StoreAsync().unwrap().join().unwrap();
        writer.DetachStream().unwrap();
        let decoder = BitmapDecoder::CreateAsync(&stream).unwrap().join().unwrap();
        let artwork = decode_artwork(&decoder).unwrap();
        assert_eq!(artwork.side, 32);
        assert_eq!(artwork.pixels.len(), 32 * 32 * 4);
    }

    /// Posisi saat ini (ditambah waktu sejak aplikasi terakhir melapor, kalau sedang
    /// berputar) dan durasi lagu, dalam milidetik.
    fn timeline(s: &Session, playing: bool) -> (u64, u64) {
        let Ok(t) = s.GetTimelineProperties() else {
            return (0, 0);
        };
        let ticks_ms = |d: i64| (d.max(0) / 10_000) as u64;
        let end = t.EndTime().map(|d| ticks_ms(d.Duration)).unwrap_or(0);
        let mut pos = t.Position().map(|d| ticks_ms(d.Duration)).unwrap_or(0);
        if playing {
            if let Ok(updated) = t.LastUpdatedTime() {
                // DateTime = 100 ns sejak 1601-01-01 UTC.
                let now = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_millis() as i64 + 11_644_473_600_000)
                    .unwrap_or(0);
                let since = now - updated.UniversalTime / 10_000;
                if (0..6 * 3_600_000).contains(&since) {
                    pos += since as u64;
                }
            }
        }
        if end > 0 {
            pos = pos.min(end);
        }
        (pos, end)
    }

    pub fn control(action: &str) -> Result<(), String> {
        let manager = Manager::RequestAsync()
            .and_then(|op| op.join())
            .map_err(|e| e.to_string())?;
        let s = manager
            .GetCurrentSession()
            .map_err(|_| crate::i18n::tr("media_none"))?;
        let op = match action {
            "prev" => s.TrySkipPreviousAsync(),
            "next" => s.TrySkipNextAsync(),
            _ => s.TryTogglePlayPauseAsync(),
        };
        if op.and_then(|o| o.join()).map_err(|e| e.to_string())? {
            Ok(())
        } else {
            Err("Pemutar tidak menerima perintah media.".into())
        }
    }

    pub fn pause_if_playing() {
        let Ok(op) = Manager::RequestAsync() else {
            return;
        };
        let Ok(manager) = op.join() else {
            return;
        };
        let Ok(s) = manager.GetCurrentSession() else {
            return;
        };
        let playing = s
            .GetPlaybackInfo()
            .ok()
            .and_then(|i| i.PlaybackStatus().ok())
            == Some(Status::Playing);
        if playing {
            if let Ok(op) = s.TryPauseAsync() {
                let _ = op.join();
            }
        }
    }

    pub fn seek(position_ms: u64) -> Result<(), String> {
        let manager = Manager::RequestAsync()
            .and_then(|op| op.join())
            .map_err(|e| e.to_string())?;
        let session = manager.GetCurrentSession().map_err(|e| e.to_string())?;
        let ticks = position_ms.saturating_mul(10_000).min(i64::MAX as u64) as i64;
        if !session
            .TryChangePlaybackPositionAsync(ticks)
            .and_then(|op| op.join())
            .map_err(|e| e.to_string())?
        {
            return Err("Pemutar tidak menerima perubahan posisi.".into());
        }
        Ok(())
    }

    /// Ada aplikasi layar penuh (game, video, presentasi) di depan?
    pub fn fullscreen_busy() -> bool {
        use windows_sys::Win32::UI::Shell::{
            SHQueryUserNotificationState, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
        };
        let mut state = 0;
        // SAFETY: menulis satu nilai enum ke variabel lokal.
        let hr = unsafe { SHQueryUserNotificationState(&mut state) };
        // Hindari `QUNS_BUSY`: Windows sering mengembalikannya saat Focus Assist / DND aktif
        // atau video/app lain di monitor lain bukan layar penuh sesungguhnya di monitor pulau.
        hr == 0 && matches!(state, QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE)
    }
}

#[cfg(not(windows))]
mod imp {
    use super::NowPlaying;

    pub struct Reader;

    impl Reader {
        pub fn new(_tx: std::sync::mpsc::Sender<super::Wake>) -> Self {
            Self
        }
        pub fn listen(&mut self) {}
        pub fn stop(&mut self) {}
        pub fn read(&mut self, _refresh_artwork: bool) -> Option<NowPlaying> {
            None
        }
    }

    pub fn control(_action: &str) -> Result<(), String> {
        Err("Kontrol media hanya tersedia di Windows.".into())
    }

    pub fn pause_if_playing() {}

    pub fn fullscreen_busy() -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_sources() {
        assert_eq!(source_label("Spotify.exe", ""), ("Spotify".into(), true));
        assert_eq!(source_label("Chrome", ""), ("Chrome".into(), false));
        assert_eq!(source_label("MSEdge", ""), ("Edge".into(), false));
        assert_eq!(source_label("YouTube.exe", ""), ("YouTube".into(), false));
        assert_eq!(
            source_label("Chrome", " www.youtube.com "),
            ("YouTube".into(), false)
        );
        assert_eq!(
            source_label("MSEdge", "music.youtube.com"),
            ("YouTube Music".into(), false)
        );
        assert_eq!(source_label("Chrome", "Vimeo"), ("Chrome".into(), false));
        assert_eq!(
            source_label("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic", "").0,
            "Media Player"
        );
        assert_eq!(source_label("C:\\Apps\\foobar2000.exe", "").0, "Foobar2000");
    }

    #[test]
    fn resends_when_artwork_arrives_for_same_track() {
        let a = NowPlaying {
            title: "Lagu".into(),
            ..Default::default()
        };
        let b = NowPlaying {
            artwork: Some(Arc::new(Artwork {
                side: 1,
                pixels: vec![0, 0, 0, 255],
            })),
            ..a.clone()
        };
        assert!(changed(Some(&(a, Instant::now())), Some(&b)));
    }

    #[test]
    fn paused_player_publishes_small_seeks() {
        let paused = NowPlaying {
            position_ms: 10_000,
            duration_ms: 30_000,
            ..Default::default()
        };
        let last = (paused.clone(), Instant::now());
        assert!(!changed(Some(&last), Some(&paused)));
        let seeked = NowPlaying {
            position_ms: 11_000,
            ..paused
        };
        assert!(changed(Some(&last), Some(&seeked)));
    }

    #[test]
    fn resends_only_on_change_or_seek() {
        let a = NowPlaying {
            title: "Evaluasi".into(),
            playing: false,
            position_ms: 10_000,
            duration_ms: 240_000,
            ..Default::default()
        };
        let last = (a.clone(), Instant::now());
        assert!(!changed(Some(&last), Some(&a)));
        let seeked = NowPlaying {
            position_ms: 60_000,
            ..a.clone()
        };
        assert!(changed(Some(&last), Some(&seeked)));
        let next = NowPlaying {
            title: "Secukupnya".into(),
            ..a.clone()
        };
        assert!(changed(Some(&last), Some(&next)));
        assert!(changed(Some(&last), None));
        assert!(!changed(None, None));
    }

    #[test]
    fn resends_playing_track_when_drift_exceeds_450ms() {
        let a = NowPlaying {
            title: "Evaluasi".into(),
            playing: true,
            position_ms: 10_000,
            duration_ms: 240_000,
            ..Default::default()
        };
        let last = (a.clone(), Instant::now());
        let minor_jitter = NowPlaying {
            position_ms: 10_200,
            ..a.clone()
        };
        assert!(!changed(Some(&last), Some(&minor_jitter)));
        let small_seek = NowPlaying {
            position_ms: 11_000,
            ..a
        };
        assert!(changed(Some(&last), Some(&small_seek)));
    }

    #[test]
    fn extracts_bright_dominant_accent_or_fallback() {
        assert_eq!(dominant_accent(None, true), 0x30D158);
        assert_eq!(dominant_accent(None, false), 0x6298EA);
        let red_dark = Artwork {
            side: 2,
            pixels: vec![
                10, 12, 90, 255, 10, 12, 90, 255, 10, 12, 90, 255, 10, 12, 90, 255,
            ],
        };
        let accent = dominant_accent(Some(&red_dark), false);
        assert_ne!(accent, 0x6298EA);
        assert!(((accent >> 16) & 0xff) > 150);

        // 1 piksel noise hijau tidak boleh mengalahkan mayoritas piksel biru.
        let mut blue_with_noise = Vec::with_capacity(16 * 4);
        for _ in 0..15 {
            blue_with_noise.extend_from_slice(&[220, 110, 30, 255]);
        }
        blue_with_noise.extend_from_slice(&[20, 250, 20, 255]);
        let mixed = Artwork {
            side: 4,
            pixels: blue_with_noise,
        };
        let mixed_accent = dominant_accent(Some(&mixed), false);
        let mr = (mixed_accent >> 16) & 0xff;
        let mb = mixed_accent & 0xff;
        assert!(
            mb > mr,
            "expected blue dominant accent, got {mixed_accent:#08x}"
        );
    }
}
