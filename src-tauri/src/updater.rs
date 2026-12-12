//! Pembaruan otomatis dari GitHub Releases (`latest.json` yang diterbitkan CI).
//!
//! - Saat Jarvis mulai (dan setiap 3 jam), cek versi terbaru.
//! - Kalau "Perbarui otomatis" aktif dan Jarvis sedang diam, unduh lalu pasang tanpa bertanya.
//!   Installer berjalan dalam mode pasif lalu Jarvis dibuka lagi.
//! - Kalau tidak, tab Umum menampilkan tombol "Pasang versi X".
//!
//! - Kalau "Notif update di pulau" aktif, Dynamic Island ikut mengabari: kartu "Update
//!   tersedia" (Pasang / Nanti) saat pemasangan otomatis mati, baris "Mengunduh..." dan
//!   "Memasang..." saat dipasang, lalu "Diperbarui ke vX" sekali setelah Jarvis terbuka lagi.
//!
//! Installer ditandatangani di CI. Kunci publiknya disisipkan CI saat build, jadi build lokal
//! tanpa kunci tetap jalan, hanya fitur pembaruannya yang mati.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::UpdaterExt;

use crate::overlay::{self, UpdateNotice};
use crate::settings::SettingsStore;

pub const EVENT: &str = "update://status";
const FIRST_CHECK: Duration = Duration::from_secs(20);
const EVERY: Duration = Duration::from_secs(3 * 60 * 60);
/// Kartu "Update tersedia" hilang sendiri setelah ini (ditawarkan lagi di cek berikutnya).
const CARD_FOR: Duration = Duration::from_secs(8);
/// Lama baris "Diperbarui ke vX" dan "Update gagal".
const LINE_FOR: Duration = Duration::from_secs(4);
/// Baris "Memasang..." tampil sebentar sebelum installer menutup Jarvis.
const INSTALLING_FOR: Duration = Duration::from_millis(1500);

static APP: OnceLock<AppHandle> = OnceLock::new();
static OFFERED_VERSION: OnceLock<Mutex<Option<String>>> = OnceLock::new();
static AVAILABLE_VERSION: OnceLock<Mutex<Option<String>>> = OnceLock::new();

fn offered_slot() -> &'static Mutex<Option<String>> {
    OFFERED_VERSION.get_or_init(|| Mutex::new(None))
}

fn available_slot() -> &'static Mutex<Option<String>> {
    AVAILABLE_VERSION.get_or_init(|| Mutex::new(None))
}

/// Versi terbaru yang siap dipasang (jika cek terakhir menemukan update).
pub fn available_version() -> Option<String> {
    available_slot()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone()
}

fn set_available(app: &AppHandle, version: Option<&str>) {
    *available_slot().lock().unwrap_or_else(|e| e.into_inner()) = version.map(ToOwned::to_owned);
    crate::tray::reflect_update(app, version);
}

#[derive(Default)]
pub struct Updater {
    busy: AtomicBool,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Status {
    pub current: String,
    /// Versi baru yang tersedia, kalau ada.
    pub available: Option<String>,
    pub notes: Option<String>,
    /// Sedang mengunduh/memasang.
    pub installing: bool,
    /// 0..=100 saat mengunduh.
    pub percent: Option<u8>,
    pub error: Option<String>,
    /// `false` kalau build ini tidak punya kunci publik (build lokal).
    pub enabled: bool,
}

/// Build dari CI menyisipkan kunci publik; build lokal tidak.
pub fn enabled(app: &AppHandle) -> bool {
    app.config()
        .plugins
        .0
        .get("updater")
        .and_then(|u| u.get("pubkey"))
        .and_then(|k| k.as_str())
        .is_some_and(|k| !k.trim().is_empty())
}

fn base(app: &AppHandle) -> Status {
    Status {
        current: env!("CARGO_PKG_VERSION").into(),
        enabled: enabled(app),
        ..Default::default()
    }
}

/// Cek versi terbaru tanpa memasang. Jika pembaruan otomatis mati, tawarkan versi baru
/// di Dynamic Island sekali per siklus (termasuk saat dicek manual dari Pengaturan).
pub async fn check(app: &AppHandle) -> Status {
    let mut st = base(app);
    if !st.enabled {
        return st;
    }
    match fetch(app).await {
        Ok(Some(u)) => {
            set_available(app, Some(&u.version));
            st.available = Some(u.version.clone());
            st.notes = u.body.clone();
            if !app.state::<SettingsStore>().snapshot().auto_update {
                offer(app, u.version, st.current.clone());
            }
        }
        Ok(None) => set_available(app, None),
        Err(e) => st.error = Some(e),
    }
    let _ = app.emit(EVENT, &st);
    st
}

async fn fetch(app: &AppHandle) -> Result<Option<tauri_plugin_updater::Update>, String> {
    let updater = app.updater().map_err(|e| e.to_string())?;
    updater.check().await.map_err(|e| e.to_string())
}

/// Unduh dan pasang versi terbaru. Di Windows, installer menutup Jarvis lalu membukanya lagi.
pub async fn install(app: &AppHandle) -> Result<(), String> {
    install_with_mode(app, false).await
}

async fn install_with_mode(app: &AppHandle, automatic: bool) -> Result<(), String> {
    let state = app.state::<Updater>();
    if state.busy.swap(true, Ordering::SeqCst) {
        return Err("Pembaruan sedang berjalan".into());
    }
    let result = install_inner(app, automatic).await;
    app.state::<Updater>().busy.store(false, Ordering::SeqCst);
    if let Err(e) = &result {
        let mut st = base(app);
        st.error = Some(e.clone());
        let _ = app.emit(EVENT, &st);
        flash(app, UpdateNotice::Failed);
    }
    result
}

async fn install_inner(app: &AppHandle, automatic: bool) -> Result<(), String> {
    let Some(update) = fetch(app).await? else {
        // Jika cek ulang menyatakan sudah versi terbaru, bersihkan state update tanpa error banner.
        set_available(app, None);
        let _ = app.emit(EVENT, base(app));
        return Ok(());
    };
    log::info!("memasang pembaruan {}", update.version);
    let mut st = base(app);
    st.available = Some(update.version.clone());
    st.installing = true;
    let _ = app.emit(EVENT, &st);
    let version = update.version.clone();
    show(
        app,
        UpdateNotice::Downloading {
            version: version.clone(),
            percent: None,
        },
    );

    let mut got: u64 = 0;
    let mut last = None;
    let emitter = app.clone();
    let bytes = update
        .download(
            |chunk, total| {
                got += chunk as u64;
                let pct = total.map(|t| ((got * 100) / t.max(1)).min(100) as u8);
                if pct != last {
                    last = pct;
                    st.percent = pct;
                    let _ = emitter.emit(EVENT, &st);
                    show(
                        &emitter,
                        UpdateNotice::Downloading {
                            version: version.clone(),
                            percent: pct,
                        },
                    );
                }
            },
            || {},
        )
        .await
        .map_err(|e| e.to_string())?;
    if automatic {
        while app.state::<SettingsStore>().snapshot().auto_update && !is_idle(app) {
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
        if !app.state::<SettingsStore>().snapshot().auto_update {
            st.installing = false;
            st.percent = None;
            let _ = app.emit(EVENT, &st);
            clear_if(|n| matches!(n, UpdateNotice::Downloading { .. }));
            return Ok(());
        }
    }
    if island_enabled(app) {
        overlay::set_update(Some(UpdateNotice::Installing {
            version: update.version.clone(),
        }));
        tokio::time::sleep(INSTALLING_FOR).await;
        if automatic {
            // Selama jeda kabar, pengguna bisa mematikan pembaruan otomatis atau mulai bicara.
            while app.state::<SettingsStore>().snapshot().auto_update && !is_idle(app) {
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            if !app.state::<SettingsStore>().snapshot().auto_update {
                st.installing = false;
                st.percent = None;
                let _ = app.emit(EVENT, &st);
                clear_if(|n| matches!(n, UpdateNotice::Installing { .. }));
                return Ok(());
            }
        }
    }
    update.install(bytes).map_err(|e| e.to_string())?;
    // Di Windows `install` sudah keluar dari proses; ini untuk OS lain.
    app.restart();
}

/// Cek berkala di latar belakang; pasang otomatis kalau diizinkan dan Jarvis sedang diam.
pub fn start(app: &AppHandle) {
    if !enabled(app) {
        log::info!("pembaruan otomatis mati: build tanpa kunci publik");
        return;
    }
    let _ = APP.set(app.clone());
    tauri::async_runtime::spawn(announce_new_version(app.clone()));
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_CHECK).await;
        loop {
            let st = check(&app).await;
            if let Some(v) = &st.available {
                let mut auto = app.state::<SettingsStore>().snapshot().auto_update;
                if auto && !is_idle(&app) {
                    // Jika pada cek awal Jarvis sedang sibuk (mis. mengunduh model), tunggu hingga
                    // diam alih-alih melewatkan pembaruan otomatis selama 3 jam.
                    let _ = wait_until_idle(&app, 900).await;
                    auto = app.state::<SettingsStore>().snapshot().auto_update;
                }
                if auto && is_idle(&app) {
                    log::info!("versi {v} tersedia, memasang otomatis");
                    if let Err(e) = install_with_mode(&app, true).await {
                        log::warn!("pembaruan gagal: {e}");
                    }
                } else {
                    log::info!("versi {v} tersedia");
                    if !auto {
                        offer(&app, v.clone(), st.current.clone());
                    }
                }
            } else if let Some(e) = &st.error {
                log::warn!("cek pembaruan: {e}");
            }
            tokio::time::sleep(EVERY).await;
            *offered_slot().lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
    });
}

/// Jangan memotong Jarvis yang sedang mendengar, bicara, atau mengunduh model.
fn is_idle(app: &AppHandle) -> bool {
    !crate::setup::is_running(app)
        && !app.state::<crate::voice::Voice>().is_playing()
        && !app.state::<crate::assistant::Assistant>().is_busy()
}

async fn wait_until_idle(app: &AppHandle, max_steps: u32) -> bool {
    for _ in 0..max_steps {
        if is_idle(app) {
            return true;
        }
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
    is_idle(app)
}

// ---- Kabar di Dynamic Island ----

fn island_enabled(app: &AppHandle) -> bool {
    app.state::<SettingsStore>().snapshot().island_update_notif
}

/// Tampilkan kabar di pulau kalau opsinya aktif.
fn show(app: &AppHandle, notice: UpdateNotice) {
    if island_enabled(app) {
        overlay::set_update(Some(notice));
    }
}

/// Hapus kabar yang tampil hanya bila masih cocok (kabar baru tidak ikut terhapus).
fn clear_if(still: impl Fn(&UpdateNotice) -> bool) {
    overlay::clear_update_if(still);
}

/// Hitung durasi tampil hanya saat kartu/baris pembaruan benar-benar terlihat di pulau,
/// supaya tidak hangus ketika tertahan notifikasi Windows atau layar penuh.
async fn wait_notice_visible(notice: &UpdateNotice, visible_for: Duration) {
    let mut shown = Duration::ZERO;
    let mut waited = Duration::ZERO;
    let step = Duration::from_millis(200);
    let max_wait = visible_for.saturating_mul(10).max(Duration::from_secs(60));
    while waited < max_wait {
        if overlay::current_update().as_ref() != Some(notice) {
            return;
        }
        if overlay::is_update_visible() {
            shown += step;
            if shown >= visible_for {
                return;
            }
        }
        tokio::time::sleep(step).await;
        waited += step;
    }
}

/// Tampilkan kabar singkat lalu hilangkan setelah `LINE_FOR` detik terlihat.
fn flash(app: &AppHandle, notice: UpdateNotice) {
    if !island_enabled(app) {
        return;
    }
    overlay::set_update(Some(notice.clone()));
    tauri::async_runtime::spawn(async move {
        wait_notice_visible(&notice, LINE_FOR).await;
        clear_if(|n| *n == notice);
    });
}

/// Tawarkan versi baru lewat kartu di pulau, sekali per siklus kecuali ditekan Nanti.
/// Menunggu Jarvis diam supaya tidak memotong percakapan.
fn offer(app: &AppHandle, version: String, current: String) {
    if !island_enabled(app) || UpdateState::load(app).skipped == version {
        return;
    }
    {
        let mut guard = offered_slot().lock().unwrap_or_else(|e| e.into_inner());
        if guard.as_deref() == Some(version.as_str()) {
            return;
        }
        *guard = Some(version.clone());
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let _ = wait_until_idle(&app, 900).await;
        if !island_enabled(&app)
            || app.state::<SettingsStore>().snapshot().auto_update
            || app.state::<Updater>().busy.load(Ordering::SeqCst)
        {
            return;
        }
        let notice = UpdateNotice::Available { version, current };
        overlay::set_update(Some(notice.clone()));
        wait_notice_visible(&notice, CARD_FOR).await;
        clear_if(|n| *n == notice);
    });
}

/// Tombol di kartu "Update tersedia": "install", "later", atau "close" (klik di luar tombol).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn island_action(action: &str) {
    let Some(app) = APP.get().cloned() else {
        return;
    };
    let Some(UpdateNotice::Available { version, .. }) = overlay::current_update() else {
        return;
    };
    overlay::set_update(None);
    match action {
        "install" => {
            tauri::async_runtime::spawn(async move {
                if let Err(e) = install(&app).await {
                    log::warn!("pembaruan dari pulau gagal: {e}");
                }
            });
        }
        "later" => {
            let mut state = UpdateState::load(&app);
            state.skipped = version;
            state.save(&app);
        }
        _ => {}
    }
}

/// Sekali setelah Jarvis terbuka dengan versi baru: "Diperbarui ke vX".
async fn announce_new_version(app: AppHandle) {
    let app = &app;
    let current = env!("CARGO_PKG_VERSION").to_string();
    let mut state = UpdateState::load(app);
    let upgraded = !state.last_version.is_empty() && state.last_version != current;
    if state.last_version != current {
        state.last_version = current.clone();
        state.save(app);
    }
    if upgraded {
        // Beri waktu ~4 detik setelah Jarvis mulai agar pulau siap sebelum mengabari.
        tokio::time::sleep(Duration::from_secs(4)).await;
        flash(app, UpdateNotice::Done { version: current });
    }
}

/// Catatan kecil di luar config.toml: versi terakhir yang jalan dan versi yang ditolak.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct UpdateState {
    last_version: String,
    skipped: String,
}

impl UpdateState {
    fn path(app: &AppHandle) -> Option<PathBuf> {
        app.path()
            .app_config_dir()
            .ok()
            .map(|d| d.join("update-state.json"))
    }

    fn load(app: &AppHandle) -> Self {
        Self::path(app)
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    fn save(&self, app: &AppHandle) {
        let Some(path) = Self::path(app) else { return };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        match serde_json::to_string(self) {
            Ok(text) => {
                if let Err(e) = std::fs::write(&path, text) {
                    log::warn!("gagal menyimpan status pembaruan: {e}");
                }
            }
            Err(e) => log::warn!("gagal menyimpan status pembaruan: {e}"),
        }
    }
}
