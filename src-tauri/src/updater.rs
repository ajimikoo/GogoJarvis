//! Pembaruan otomatis dari GitHub Releases (`latest.json` yang diterbitkan CI).
//!
//! - Saat Jarvis mulai (dan setiap 3 jam), cek versi terbaru.
//! - Kalau "Perbarui otomatis" aktif dan Jarvis sedang diam, unduh lalu pasang tanpa bertanya.
//!   Installer berjalan dalam mode pasif lalu Jarvis dibuka lagi.
//! - Kalau tidak, tab Umum menampilkan tombol "Pasang versi X".
//!
//! Installer ditandatangani di CI. Kunci publiknya disisipkan CI saat build, jadi build lokal
//! tanpa kunci tetap jalan, hanya fitur pembaruannya yang mati.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::UpdaterExt;

use crate::settings::SettingsStore;

pub const EVENT: &str = "update://status";
const FIRST_CHECK: Duration = Duration::from_secs(20);
const EVERY: Duration = Duration::from_secs(3 * 60 * 60);

static AVAILABLE_VERSION: OnceLock<Mutex<Option<String>>> = OnceLock::new();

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

/// Cek versi terbaru tanpa memasang.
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
            return Ok(());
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
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(FIRST_CHECK).await;
        loop {
            let st = check(&app).await;
            if let Some(v) = &st.available {
                let mut auto = app.state::<SettingsStore>().snapshot().auto_update;
                if auto && !is_idle(&app) {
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
                }
            } else if let Some(e) = &st.error {
                log::warn!("cek pembaruan: {e}");
            }
            tokio::time::sleep(EVERY).await;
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
