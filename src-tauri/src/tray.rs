//! Ikon dan menu klik-kanan native Windows di system tray. Klik kiri sengaja diabaikan.

use tauri::{
    image::Image,
    menu::{IconMenuItem, Menu, MenuItem, PredefinedMenuItem},
    tray::TrayIconBuilder,
    AppHandle, Manager, Wry,
};

use std::sync::{
    atomic::{AtomicBool, AtomicU8, Ordering},
    Mutex,
};
use tauri::Emitter;

use crate::{assistant, assistant::AssistantState, mic_mute, settings::SettingsStore, windows};

pub const MUTE_EVENT: &str = "assistant://mute";

pub const TRAY_ID: &str = "jarvis";

const MENU_MUTE: &str = "tray_mute";
const MENU_UPDATE: &str = "tray_update";
const MENU_SETTINGS: &str = "tray_settings";
const MENU_EXIT: &str = "tray_exit";

/// Ikon tray: logo tanpa latar. Varian `-light` dipakai saat taskbar bertema terang.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum Icon {
    Idle = 0,
    Listening = 1,
    Muted = 2,
}

impl Icon {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Icon::Listening,
            2 => Icon::Muted,
            _ => Icon::Idle,
        }
    }

    fn bytes(self, light: bool) -> &'static [u8] {
        match (self, light) {
            (Icon::Idle, false) => include_bytes!("../icons/tray-idle.png"),
            (Icon::Idle, true) => include_bytes!("../icons/tray-idle-light.png"),
            (Icon::Listening, false) => include_bytes!("../icons/tray-listening.png"),
            (Icon::Listening, true) => include_bytes!("../icons/tray-listening-light.png"),
            (Icon::Muted, false) => include_bytes!("../icons/tray-muted.png"),
            (Icon::Muted, true) => include_bytes!("../icons/tray-muted-light.png"),
        }
    }
}

/// Ikon yang sedang tampil, supaya bisa digambar ulang saat tema taskbar berganti.
static CURRENT: AtomicU8 = AtomicU8::new(Icon::Idle as u8);
static LIGHT: AtomicBool = AtomicBool::new(false);

/// Taskbar Windows bertema terang (Pengaturan > Personalisasi > Warna > mode Windows).
#[cfg(windows)]
fn light_taskbar() -> bool {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let key: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0"
        .encode_utf16()
        .collect();
    let name: Vec<u16> = "SystemUsesLightTheme\0".encode_utf16().collect();
    let mut val: u32 = 0;
    let mut size = std::mem::size_of::<u32>() as u32;
    // SAFETY: string diakhiri nol, buffer DWORD dan ukurannya valid selama panggilan.
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut val as *mut u32).cast(),
            &mut size,
        )
    };
    rc == 0 && val == 1
}

#[cfg(not(windows))]
fn light_taskbar() -> bool {
    false
}

/// Cek tema taskbar tiap beberapa detik; kalau berubah, gambar ulang ikon yang sedang tampil.
fn watch_theme(app: AppHandle) {
    let spawned = std::thread::Builder::new()
        .name("tray-theme".into())
        .spawn(move || loop {
            std::thread::sleep(std::time::Duration::from_secs(3));
            let light = light_taskbar();
            if LIGHT.swap(light, Ordering::Relaxed) != light {
                let icon = Icon::from_u8(CURRENT.load(Ordering::Relaxed));
                if let (Some(tray), Ok(img)) = (
                    app.tray_by_id(TRAY_ID),
                    Image::from_bytes(icon.bytes(light)),
                ) {
                    let _ = tray.set_icon(Some(img));
                }
            }
        });
    if let Err(e) = spawned {
        log::warn!("pemantau tema tray: {e}");
    }
}

struct TrayMenu {
    menu: Menu<Wry>,
    settings: MenuItem<tauri::Wry>,
    exit: MenuItem<tauri::Wry>,
    mute: IconMenuItem<Wry>,
    update: MenuItem<Wry>,
    update_visible: Mutex<bool>,
}

fn seg_dist(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let (vx, vy) = (bx - ax, by - ay);
    let len2 = vx * vx + vy * vy;
    let t = if len2 > 0.0 {
        ((px - ax) * vx + (py - ay) * vy) / len2
    } else {
        0.0
    }
    .clamp(0.0, 1.0);
    let (dx, dy) = (px - (ax + t * vx), py - (ay + t * vy));
    (dx * dx + dy * dy).sqrt()
}

fn cov(sdf: f32) -> f32 {
    (0.6 - sdf).clamp(0.0, 1.0)
}

/// Ikon 16x16 untuk item status mikrofon pada menu klik-kanan tray.
fn mic_menu_icon(muted: bool) -> Image<'static> {
    const SIZE: u32 = 16;
    let (r, g, b) = if muted { (239, 68, 68) } else { (34, 197, 94) };
    let mut rgba = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let capsule = seg_dist(px, py, 8.0, 3.2, 8.0, 7.8) - 2.05;
            let arc = if py >= 7.3 {
                ((px - 8.0).hypot(py - 7.6) - 3.7).abs() - 0.65
            } else {
                seg_dist(px, py, 4.3, 7.6, 11.7, 7.6).max(1.0)
            };
            let stem = seg_dist(px, py, 8.0, 11.3, 8.0, 13.7) - 0.65;
            let base = seg_dist(px, py, 5.4, 13.8, 10.6, 13.8) - 0.65;
            let mic_alpha = cov(capsule.min(arc).min(stem).min(base));

            let alpha = if muted {
                let slash_d = seg_dist(px, py, 2.3, 2.3, 13.7, 13.7);
                let cut = cov(slash_d - 1.45);
                let slash = cov(slash_d - 0.72);
                (mic_alpha * (1.0 - cut)).max(slash)
            } else {
                mic_alpha
            };
            rgba.extend_from_slice(&[r, g, b, (alpha * 255.0).round() as u8]);
        }
    }
    Image::new_owned(rgba, SIZE, SIZE)
}

fn mute_label(language: &str, muted: bool) -> &'static str {
    if muted {
        crate::i18n::text(language, "tray_unmute")
    } else {
        crate::i18n::text(language, "tray_mute")
    }
}

fn format_update_label(language: &str, version: &str) -> String {
    let clean = version.trim().trim_start_matches(['v', 'V']);
    if clean.is_empty() {
        crate::i18n::text(language, "tray_update").to_string()
    } else {
        crate::i18n::fill(language, "tray_update_version", "{version}", clean)
    }
}

fn sync_menu_now(app: &AppHandle) {
    let Some(state) = app.try_state::<TrayMenu>() else {
        return;
    };
    let settings = app.state::<SettingsStore>().get();
    let language = &settings.ui_language;
    let jarvis_enabled = settings.jarvis_enabled;
    let muted = app.state::<assistant::Assistant>().is_muted();
    let _ = state
        .settings
        .set_text(crate::i18n::text(language, "tray_settings"));
    let _ = state
        .exit
        .set_text(crate::i18n::text(language, "tray_quit"));
    let _ = state.mute.set_enabled(jarvis_enabled);
    let _ = state.mute.set_text(mute_label(language, muted));
    let _ = state
        .mute
        .set_icon(Some(mic_menu_icon(muted || !jarvis_enabled)));

    let version = crate::updater::available_version();
    let mut visible = state
        .update_visible
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    match version {
        Some(v) => {
            let _ = state.update.set_text(format_update_label(language, &v));
            if !*visible && state.menu.insert(&state.update, 1).is_ok() {
                *visible = true;
            }
        }
        None => {
            if *visible && state.menu.remove(&state.update).is_ok() {
                *visible = false;
            }
        }
    }
}

fn sync_menu(app: &AppHandle) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || sync_menu_now(&handle));
}

pub fn setup(app: &AppHandle) -> tauri::Result<()> {
    let settings = app.state::<SettingsStore>().get();
    let language = &settings.ui_language;
    let jarvis_enabled = settings.jarvis_enabled;
    let muted = app.state::<assistant::Assistant>().is_muted();
    let update_version = crate::updater::available_version();

    let mute_item = IconMenuItem::with_id(
        app,
        MENU_MUTE,
        mute_label(language, muted),
        jarvis_enabled,
        Some(mic_menu_icon(muted || !jarvis_enabled)),
        None::<&str>,
    )?;
    let update_label = update_version
        .as_deref()
        .map(|version| format_update_label(language, version))
        .unwrap_or_else(|| "Perbarui".to_string());
    let update_item = MenuItem::with_id(app, MENU_UPDATE, update_label, true, None::<&str>)?;
    let settings_item = MenuItem::with_id(
        app,
        MENU_SETTINGS,
        crate::i18n::text(language, "tray_settings"),
        true,
        None::<&str>,
    )?;
    let sep = PredefinedMenuItem::separator(app)?;
    let exit_item = MenuItem::with_id(
        app,
        MENU_EXIT,
        crate::i18n::text(language, "tray_quit"),
        true,
        None::<&str>,
    )?;

    let menu = if update_version.is_some() {
        Menu::with_items(
            app,
            &[&mute_item, &update_item, &settings_item, &sep, &exit_item],
        )?
    } else {
        Menu::with_items(app, &[&mute_item, &settings_item, &sep, &exit_item])?
    };

    app.manage(TrayMenu {
        menu: menu.clone(),
        mute: mute_item,
        settings: settings_item,
        exit: exit_item,
        update: update_item,
        update_visible: Mutex::new(update_version.is_some()),
    });

    let icon = if !jarvis_enabled || muted {
        Icon::Muted
    } else {
        Icon::Idle
    };
    CURRENT.store(icon as u8, Ordering::Relaxed);
    let light = light_taskbar();
    LIGHT.store(light, Ordering::Relaxed);

    TrayIconBuilder::with_id(TRAY_ID)
        .icon(Image::from_bytes(icon.bytes(light))?)
        .tooltip(format_tooltip_with_jarvis(
            language,
            jarvis_enabled,
            muted,
            false,
            update_version.as_deref(),
        ))
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id().as_ref() {
            MENU_MUTE => {
                if let Err(e) = toggle_mute(app) {
                    log::warn!("aksi bisukan tray gagal: {e}");
                }
            }
            MENU_UPDATE => {
                if crate::updater::available_version().is_some() {
                    let app = app.clone();
                    tauri::async_runtime::spawn(async move {
                        if let Err(e) = crate::updater::install(&app).await {
                            log::warn!("pembaruan dari tray gagal: {e}");
                        }
                    });
                }
            }
            MENU_SETTINGS => windows::show_settings(app),
            MENU_EXIT => app.exit(0),
            _ => {}
        })
        .build(app)?;
    watch_theme(app.clone());
    Ok(())
}

fn toggle_mute(app: &AppHandle) -> Result<(), String> {
    let muted = !app.state::<assistant::Assistant>().is_muted();
    set_muted(app, muted)
}

/// Ubah status bisu mikrofon Jarvis, simpan ke disk, perbarui tray, pulau, dan UI Pengaturan.
pub fn set_muted(app: &AppHandle, muted: bool) -> Result<(), String> {
    let assistant = app.state::<assistant::Assistant>();
    let s = app.state::<SettingsStore>().get();
    if muted {
        assistant.set_muted(true);
        assistant::cancel(app);
    }
    let saved = mic_mute::save(&crate::data_dir().join(mic_mute::FILE_NAME), muted);
    if !muted {
        saved.as_ref().map_err(|e| {
            let message = crate::i18n::trf("tray_mic_enable_failed", &[("detail", &e.to_string())]);
            log::warn!("{message}");
            message
        })?;
        assistant.set_muted(false);
    }
    let tooltip = match saved {
        Ok(()) => format_tooltip_with_jarvis(
            &s.ui_language,
            s.jarvis_enabled,
            muted,
            false,
            crate::updater::available_version().as_deref(),
        ),
        Err(e) => {
            log::warn!("Status bisu mikrofon gagal disimpan: {e}");
            "GogoJarvis · mikrofon dibisukan sementara (gagal menyimpan)".to_string()
        }
    };
    let icon = if !s.jarvis_enabled || muted {
        Icon::Muted
    } else {
        Icon::Idle
    };
    set_icon(app, icon, &tooltip);
    crate::overlay::set_jarvis_status(s.jarvis_enabled, muted);
    let _ = app.emit(MUTE_EVENT, muted);
    sync_menu(app);
    Ok(())
}

/// Sinkronkan tray dan overlay setelah status `jarvis_enabled` berubah.
pub fn reflect_jarvis(app: &AppHandle) {
    let s = app.state::<SettingsStore>().get();
    let muted = app.state::<assistant::Assistant>().is_muted();
    let icon = if !s.jarvis_enabled || muted {
        Icon::Muted
    } else {
        Icon::Idle
    };
    let tip = format_tooltip_with_jarvis(
        &s.ui_language,
        s.jarvis_enabled,
        muted,
        false,
        crate::updater::available_version().as_deref(),
    );
    set_icon(app, icon, &tip);
    crate::overlay::set_jarvis_status(s.jarvis_enabled, muted);
    if s.jarvis_enabled && s.onboarding_done {
        crate::setup::first_run(app);
    }
    sync_menu(app);
}

#[cfg_attr(not(test), allow(dead_code))]
fn format_tooltip(muted: bool, active: bool, update_version: Option<&str>) -> String {
    format_tooltip_with_jarvis("id", true, muted, active, update_version)
}

fn format_tooltip_with_jarvis(
    language: &str,
    jarvis_enabled: bool,
    muted: bool,
    active: bool,
    update_version: Option<&str>,
) -> String {
    if !jarvis_enabled {
        return crate::i18n::text(language, "tray_disabled").to_string();
    }
    if muted {
        crate::i18n::text(language, "tray_muted").to_string()
    } else if active {
        crate::i18n::text(language, "tray_active").to_string()
    } else if let Some(v) = update_version {
        crate::i18n::fill(language, "tray_update_available", "{version}", v)
    } else {
        crate::i18n::text(language, "tray_idle").to_string()
    }
}

fn format_tooltip_with_download(
    s: &crate::settings::Settings,
    muted: bool,
    active: bool,
    update_version: Option<&str>,
) -> String {
    if !s.island_enabled {
        if let Some(dl) = crate::overlay::current_download() {
            if dl.phase == crate::overlay::DownloadPhase::Failed {
                return crate::i18n::text(&s.ui_language, "dl_tray_err").to_string();
            }
            let pct = dl.percent.unwrap_or(0).to_string();
            return crate::i18n::fill(&s.ui_language, "dl_tray_tip", "{p}", &pct);
        }
    }
    format_tooltip_with_jarvis(
        &s.ui_language,
        s.jarvis_enabled,
        muted,
        active,
        update_version,
    )
}

/// Perbarui tooltip tray saat status unduhan berubah (terutama saat Dynamic Island mati).
pub fn reflect_download(app: &AppHandle) {
    let settings = app.state::<SettingsStore>().get();
    let muted = app.state::<assistant::Assistant>().is_muted();
    let tip = format_tooltip_with_download(
        &settings,
        muted,
        false,
        crate::updater::available_version().as_deref(),
    );
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let _ = tray.set_tooltip(Some(tip));
    }
}

/// Perbarui tooltip dan menu tray saat ketersediaan update berubah.
pub fn reflect_update(app: &AppHandle, version: Option<&str>) {
    let settings = app.state::<SettingsStore>().get();
    let muted = app.state::<assistant::Assistant>().is_muted();
    let tip = format_tooltip_with_jarvis(
        &settings.ui_language,
        settings.jarvis_enabled,
        muted,
        false,
        version,
    );
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let _ = tray.set_tooltip(Some(tip));
    }
    sync_menu(app);
}

fn set_icon(app: &AppHandle, icon: Icon, tooltip: &str) {
    CURRENT.store(icon as u8, Ordering::Relaxed);
    let light = light_taskbar();
    LIGHT.store(light, Ordering::Relaxed);
    if let (Some(tray), Ok(img)) = (
        app.tray_by_id(TRAY_ID),
        Image::from_bytes(icon.bytes(light)),
    ) {
        let _ = tray.set_icon(Some(img));
        let _ = tray.set_tooltip(Some(tooltip));
    }
}

/// Warna ikon tray mengikuti status asisten.
pub fn reflect_state(app: &AppHandle, state: AssistantState) {
    if !app.state::<SettingsStore>().get().jarvis_enabled
        || app.state::<assistant::Assistant>().is_muted()
    {
        return;
    }
    let active = !matches!(state, AssistantState::Idle);
    let icon = if active { Icon::Listening } else { Icon::Idle };
    let tip = format_tooltip_with_jarvis(
        &app.state::<SettingsStore>().get().ui_language,
        true,
        false,
        active,
        crate::updater::available_version().as_deref(),
    );
    set_icon(app, icon, &tip);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mute_and_update_menu_labels_match_state() {
        assert_eq!(mute_label("id", false), "Bisukan mikrofon");
        assert_eq!(mute_label("id", true), "Aktifkan mikrofon");
        assert_eq!(format_update_label("id", "v0.7.0"), "Perbarui ke v0.7.0");
        assert_eq!(format_update_label("id", " 0.7.0 "), "Perbarui ke v0.7.0");
        assert_eq!(format_update_label("id", "  "), "Perbarui");
    }

    #[test]
    fn tooltip_preserves_update_when_idle_and_unmuted() {
        assert_eq!(
            format_tooltip(false, false, Some("1.2.0")),
            "GogoJarvis · update v1.2.0 tersedia"
        );
        assert_eq!(
            format_tooltip(true, false, Some("1.2.0")),
            "GogoJarvis · mikrofon dibisukan"
        );
        assert_eq!(
            format_tooltip(false, true, Some("1.2.0")),
            "GogoJarvis · aktif"
        );
        assert_eq!(format_tooltip(false, false, None), "GogoJarvis · siaga");
    }

    #[test]
    fn mic_menu_icons_are_distinct_16x16_rgba() {
        let on = mic_menu_icon(false);
        let off = mic_menu_icon(true);
        assert_eq!((on.width(), on.height()), (16, 16));
        assert_eq!((off.width(), off.height()), (16, 16));
        assert_ne!(on.rgba(), off.rgba());
        assert!(on.rgba().chunks_exact(4).any(|p| p[3] > 200));
        assert!(off.rgba().chunks_exact(4).any(|p| p[3] > 200));
    }
}
