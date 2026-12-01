//! Ikon dan menu klik-kanan native Windows di system tray. Klik kiri sengaja diabaikan.

use tauri::{
    image::Image,
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::TrayIconBuilder,
    AppHandle, Manager, Wry,
};

use std::sync::{
    atomic::{AtomicBool, AtomicU8, Ordering},
    Mutex,
};

use crate::{assistant, assistant::AssistantState, mic_mute, windows};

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
    mute: MenuItem<Wry>,
    update: MenuItem<Wry>,
    update_visible: Mutex<bool>,
}

fn mute_label(muted: bool) -> &'static str {
    if muted {
        "Aktifkan mikrofon"
    } else {
        "Bisukan mikrofon"
    }
}

fn format_update_label(version: &str) -> String {
    let clean = version.trim().trim_start_matches(['v', 'V']);
    if clean.is_empty() {
        "Perbarui".to_string()
    } else {
        format!("Perbarui ke v{clean}")
    }
}

fn sync_menu_now(app: &AppHandle) {
    let Some(state) = app.try_state::<TrayMenu>() else {
        return;
    };
    let muted = app.state::<assistant::Assistant>().is_muted();
    let _ = state.mute.set_text(mute_label(muted));

    let version = crate::updater::available_version();
    let mut visible = state
        .update_visible
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    match version {
        Some(v) => {
            let _ = state.update.set_text(format_update_label(&v));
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
    let muted = app.state::<assistant::Assistant>().is_muted();
    let update_version = crate::updater::available_version();

    let mute_item = MenuItem::with_id(app, MENU_MUTE, mute_label(muted), true, None::<&str>)?;
    let update_label = update_version
        .as_deref()
        .map(format_update_label)
        .unwrap_or_else(|| "Perbarui".to_string());
    let update_item = MenuItem::with_id(app, MENU_UPDATE, update_label, true, None::<&str>)?;
    let settings_item = MenuItem::with_id(app, MENU_SETTINGS, "Pengaturan", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let exit_item = MenuItem::with_id(app, MENU_EXIT, "Keluar", true, None::<&str>)?;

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
        update: update_item,
        update_visible: Mutex::new(update_version.is_some()),
    });

    let icon = if muted { Icon::Muted } else { Icon::Idle };
    CURRENT.store(icon as u8, Ordering::Relaxed);
    let light = light_taskbar();
    LIGHT.store(light, Ordering::Relaxed);

    TrayIconBuilder::with_id(TRAY_ID)
        .icon(Image::from_bytes(icon.bytes(light))?)
        .tooltip(format_tooltip(muted, false, update_version.as_deref()))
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
    let assistant = app.state::<assistant::Assistant>();
    let muted = !assistant.is_muted();
    if muted {
        assistant.set_muted(true);
        assistant::cancel(app);
    }
    let saved = mic_mute::save(&crate::data_dir().join(mic_mute::FILE_NAME), muted);
    if !muted {
        saved.as_ref().map_err(|e| {
            let message = format!("Gagal mengaktifkan mikrofon: {e}");
            log::warn!("{message}");
            message
        })?;
        assistant.set_muted(false);
    }
    let tooltip = match saved {
        Ok(()) => format_tooltip(muted, false, crate::updater::available_version().as_deref()),
        Err(e) => {
            log::warn!("Status bisu mikrofon gagal disimpan: {e}");
            "GogoJarvis · mikrofon dibisukan sementara (gagal menyimpan)".to_string()
        }
    };
    set_icon(app, if muted { Icon::Muted } else { Icon::Idle }, &tooltip);
    sync_menu(app);
    Ok(())
}

fn format_tooltip(muted: bool, active: bool, update_version: Option<&str>) -> String {
    if muted {
        "GogoJarvis · mikrofon dibisukan".to_string()
    } else if active {
        "GogoJarvis · aktif".to_string()
    } else if let Some(v) = update_version {
        format!("GogoJarvis · update v{v} tersedia")
    } else {
        "GogoJarvis · siaga".to_string()
    }
}

/// Perbarui tooltip dan menu tray saat ketersediaan update berubah.
pub fn reflect_update(app: &AppHandle, version: Option<&str>) {
    let muted = app.state::<assistant::Assistant>().is_muted();
    let tip = format_tooltip(muted, false, version);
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
    if app.state::<assistant::Assistant>().is_muted() {
        return;
    }
    let active = !matches!(state, AssistantState::Idle);
    let icon = if active { Icon::Listening } else { Icon::Idle };
    let tip = format_tooltip(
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
        assert_eq!(mute_label(false), "Bisukan mikrofon");
        assert_eq!(mute_label(true), "Aktifkan mikrofon");
        assert_eq!(format_update_label("v0.7.0"), "Perbarui ke v0.7.0");
        assert_eq!(format_update_label(" 0.7.0 "), "Perbarui ke v0.7.0");
        assert_eq!(format_update_label("  "), "Perbarui");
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
}
