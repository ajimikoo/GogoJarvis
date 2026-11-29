//! Overlay "pulau": menyatu dengan tepi atas layar dan melebar sesuai status Jarvis
//! (mendengarkan, memproses, bicara, menunggu jawaban), lalu jadi pemutar mini saat ada
//! lagu diputar.
//!
//! Digambar langsung oleh kartu grafis (Direct2D + DirectComposition di `island_view`),
//! tanpa webview. Saat siaga, maskot menunggu di antara kedipan dan merespons posisi kursor.
//!
//! Modul ini hanya menyimpan "apa yang harus tampil" (model) lalu membangunkan thread
//! penggambar. Di luar Windows semuanya tidak melakukan apa-apa.

use std::sync::{Mutex, OnceLock};
use tauri::AppHandle;

use crate::assistant::StatePayload;
use crate::island::NowPlaying;

/// Notifikasi banner Windows yang ditampilkan sementara di Dynamic Island.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationBanner {
    pub id: u64,
    pub app: String,
    pub title: String,
    pub body: String,
    /// Warna aksen RGB 24-bit untuk badge notifikasi.
    pub accent: u32,
}

/// Apa yang harus digambar pulau.
#[derive(Debug, Clone, Default)]
pub struct Model {
    /// Jarvis sedang mendengar, berpikir, atau bicara (overlay tembus klik).
    pub active: bool,
    pub assistant: StatePayload,
    /// Lagu untuk pemutar mini, kecuali sudah dijeda terlalu lama.
    pub media: Option<NowPlaying>,
    /// Notifikasi Windows aktif yang sedang ditampilkan di pulau.
    pub notification: Option<NotificationBanner>,
    /// Tampilkan jam lokal (HH:MM) di pulau saat siaga & pemutar mini.
    pub clock: bool,
    /// Tampilkan ikon baterai melingkar (dengan petir saat terhubung ke daya) di pulau.
    pub battery: bool,
    pub fullscreen_line: bool,
    /// Alarm/timer terdekat untuk hitung mundur di pulau (saat diam dan tanpa lagu).
    pub timer: Option<IslandTimer>,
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

fn model() -> &'static Mutex<Model> {
    MODEL.get_or_init(|| Mutex::new(Model::default()))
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

pub fn setup(fullscreen_line: bool, clock: bool, battery: bool) {
    update(|m| {
        m.fullscreen_line = fullscreen_line;
        m.clock = clock;
        m.battery = battery;
    });
    #[cfg(windows)]
    crate::island_view::start();
}

pub fn set_fullscreen_line(enabled: bool) {
    update(|m| m.fullscreen_line = enabled);
}

pub fn set_clock(enabled: bool) {
    update(|m| m.clock = enabled);
}

pub fn set_battery(enabled: bool) {
    update(|m| m.battery = enabled);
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

/// Tombol pemutar mini ditekan: ganti ikon langsung, lagu sebenarnya menyusul dari event.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn toggled_locally() {
    update(|m| {
        if let Some(np) = m.media.as_mut() {
            np.playing = !np.playing;
        }
    });
}
