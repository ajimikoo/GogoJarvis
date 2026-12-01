//! Overlay "pulau": menyatu dengan tepi atas layar dan melebar sesuai status Jarvis
//! (mendengarkan, memproses, bicara, menunggu jawaban), lalu jadi pemutar mini saat ada
//! lagu diputar.
//!
//! Digambar langsung oleh kartu grafis (Direct2D + DirectComposition di `island_view`),
//! tanpa webview. Saat siaga, maskot menunggu di antara kedipan dan merespons posisi kursor.
//!
//! Modul ini hanya menyimpan "apa yang harus tampil" (model) lalu membangunkan thread
//! penggambar. Di luar Windows semuanya tidak melakukan apa-apa.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use tauri::AppHandle;

use crate::assistant::StatePayload;
use crate::island::NowPlaying;
use crate::lyrics::SyncedLyrics;
use crate::settings::{IslandStyle, IslandVisibility};

/// HUD volume singkat (~1,8 detik) saat volume atau status bisu Windows berubah.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeHud {
    pub percent: u8,
    pub muted: bool,
    pub until: std::time::Instant,
}

/// Notifikasi banner Windows yang ditampilkan sementara di Dynamic Island.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationBanner {
    pub id: u64,
    pub app: String,
    pub title: String,
    pub body: String,
    /// Warna aksen RGB 24-bit untuk badge notifikasi.
    pub accent: u32,
    /// Ikon aplikasi dari Windows; tanpa ini pulau memakai huruf awal nama aplikasi.
    pub icon: Option<std::sync::Arc<crate::island::Artwork>>,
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
#[derive(Debug, Clone, Default)]
pub struct Model {
    /// Jarvis sedang mendengar, berpikir, atau bicara (overlay tembus klik).
    pub active: bool,
    pub assistant: StatePayload,
    /// Lagu untuk pemutar mini, kecuali sudah dijeda terlalu lama.
    pub media: Option<NowPlaying>,
    /// Lirik sinkron (opsional/opt-in via LRCLIB) untuk lagu yang sedang diputar.
    pub lyrics: Option<SyncedLyrics>,
    /// HUD volume singkat saat volume/mute Windows berubah.
    pub volume_hud: Option<VolumeHud>,
    /// Notifikasi Windows aktif yang sedang ditampilkan di pulau.
    pub notification: Option<NotificationBanner>,
    /// Tampilkan jam lokal (HH:MM) di pulau saat siaga & pemutar mini.
    pub clock: bool,
    /// Tampilkan ikon baterai melingkar (dengan petir saat terhubung ke daya) di pulau.
    pub battery: bool,
    pub fullscreen_line: bool,
    /// Perilaku visibilitas Dynamic Island terhadap jendela aplikasi.
    pub visibility: IslandVisibility,
    /// Alarm/timer terdekat untuk hitung mundur di pulau (saat diam dan tanpa lagu).
    pub timer: Option<IslandTimer>,
    /// Kabar pembaruan yang sedang tampil.
    pub update: Option<UpdateNotice>,
    /// Sapaan singkat maskot saat aplikasi dibuka, tampil sampai `until`.
    pub greeting: Option<Greeting>,
    /// Setelan Dynamic Island: fps animasi seluruh UI & maskot (15/30/60) dan mode ekspresif.
    pub mascot_fps: u8,
    pub mascot_expressive: bool,
    /// Bentuk fisik Dynamic Island ("notch" atau "capsule").
    pub style: IslandStyle,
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
    pub label: String,
    /// Kapan berbunyi (jam monoton, tidak terpengaruh perubahan jam sistem).
    pub due: std::time::Instant,
    /// Lama keseluruhan, untuk lingkar sisa waktu.
    pub total: std::time::Duration,
}

/// Dipanggil modul alarm setiap alarm terdekat berubah (atau habis).
pub fn set_timer(timer: Option<IslandTimer>) {
    let same = model().lock().unwrap().timer == timer;
    if !same {
        update(|m| m.timer = timer);
    }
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
    model().lock().unwrap().clone()
}

/// Ubah model lalu bangunkan penggambar.
pub fn update(change: impl FnOnce(&mut Model)) {
    change(&mut model().lock().unwrap());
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
    update(|m| {
        m.visibility = visibility;
        m.fullscreen_line = visibility == IslandVisibility::CollapseOnMaximize;
        m.clock = clock;
        m.battery = battery;
        m.style = style;
    });
    #[cfg(windows)]
    crate::island_view::start(app.clone());
    #[cfg(not(windows))]
    let _ = app;
}

pub fn set_style(style: IslandStyle) {
    update(|m| m.style = style);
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

pub fn set_clock(enabled: bool) {
    update(|m| m.clock = enabled);
}

pub fn set_battery(enabled: bool) {
    update(|m| m.battery = enabled);
}

pub fn set_mascot(fps: u8, expressive: bool) {
    update(|m| {
        m.mascot_fps = fps;
        m.mascot_expressive = expressive;
    });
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
    let same = model().lock().unwrap().update == notice;
    if !same {
        update(|m| m.update = notice);
    }
}

/// Hapus kabar pembaruan hanya bila masih cocok. Pengecekan dan penghapusan berjalan
/// dalam satu kunci, jadi kabar baru yang terbit di sela-selanya tidak ikut terhapus.
/// `still` harus murni: jangan memanggil fungsi `overlay` di dalamnya.
pub fn clear_update_if(still: impl Fn(&UpdateNotice) -> bool) {
    let cleared = {
        let mut m = model().lock().unwrap();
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
    model().lock().unwrap().update.clone()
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
    let same = model().lock().unwrap().lyrics == lyrics;
    if !same {
        update(|m| m.lyrics = lyrics);
    }
}

/// Tampilkan HUD volume singkat (~1,8 detik) di Dynamic Island.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn show_volume_hud(percent: u8, muted: bool) {
    let until = std::time::Instant::now() + std::time::Duration::from_millis(1800);
    update(|m| {
        m.volume_hud = Some(VolumeHud {
            percent,
            muted,
            until,
        });
    });
}

/// Sembunyikan HUD volume segera (mis. saat opsi dimatikan).
pub fn clear_volume_hud() {
    let has = model().lock().unwrap().volume_hud.is_some();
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
