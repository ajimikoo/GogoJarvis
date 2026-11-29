//! Overlay "pulau": menyatu dengan tepi atas layar dan melebar sesuai status Jarvis
//! (mendengarkan, memproses, bicara, menunggu jawaban), lalu jadi pemutar mini saat ada
//! lagu diputar.
//!
//! Digambar langsung oleh kartu grafis (Direct2D + DirectComposition di `island_view`),
//! tanpa webview. Hanya menggambar saat ada yang bergerak; saat diam tidak ada frame sama
//! sekali, dan saat tidak ada yang ditampilkan jendelanya disembunyikan.
//!
//! Modul ini hanya menyimpan "apa yang harus tampil" (model) lalu membangunkan thread
//! penggambar. Di luar Windows semuanya tidak melakukan apa-apa.

use std::sync::{Mutex, OnceLock};
use tauri::AppHandle;

use crate::assistant::StatePayload;
use crate::island::NowPlaying;

/// Apa yang harus digambar pulau.
#[derive(Debug, Clone, Default)]
pub struct Model {
    /// Jarvis sedang mendengar, berpikir, atau bicara (overlay tembus klik).
    pub active: bool,
    pub assistant: StatePayload,
    /// Lagu untuk pemutar mini (sudah disaring: dijeda lama atau layar penuh = None).
    pub media: Option<NowPlaying>,
    /// Timer terdekat untuk hitung mundur di pulau (saat Jarvis diam dan tidak ada lagu).
    pub timer: Option<crate::timers::IslandTimer>,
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

pub fn setup(_app: &AppHandle) {
    #[cfg(windows)]
    crate::island_view::start();
}

/// Jarvis aktif: tampilkan pulau di monitor tempat kursor berada.
pub fn show(_app: &AppHandle) {
    update(|m| m.active = true);
}

/// Jarvis selesai: sembunyikan pulau, atau kembali ke pemutar mini kalau ada lagu.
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

/// Dipanggil penjadwal timer setiap timer terdekat berubah (atau habis).
pub fn set_timer(timer: Option<crate::timers::IslandTimer>) {
    let same = model().lock().unwrap().timer == timer;
    if !same {
        update(|m| m.timer = timer);
    }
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
