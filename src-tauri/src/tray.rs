//! Ikon dan menu system tray.

use tauri::{
    image::Image,
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager,
};

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use crate::{assistant, assistant::AssistantState, windows};

pub const TRAY_ID: &str = "jarvis";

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

/// Item "Bicara sekarang", supaya label pintasannya bisa diperbarui.
struct TalkItem(MenuItem<tauri::Wry>);

pub fn setup(app: &AppHandle) -> tauri::Result<()> {
    let hotkey = app.state::<crate::settings::SettingsStore>().get().hotkey;
    let talk = MenuItem::with_id(app, "talk", "Bicara sekarang", true, Some(hotkey.as_str()))?;
    let mute = CheckMenuItem::with_id(app, "mute", "Bisukan mikrofon", true, false, None::<&str>)?;
    let open = MenuItem::with_id(app, "open", "Buka Pengaturan", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Keluar dari Jarvis", true, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let menu = Menu::with_items(app, &[&talk, &mute, &sep1, &open, &sep2, &quit])?;
    app.manage(TalkItem(talk.clone()));

    let mute_item = mute.clone();
    let light = light_taskbar();
    LIGHT.store(light, Ordering::Relaxed);
    TrayIconBuilder::with_id(TRAY_ID)
        .icon(Image::from_bytes(Icon::Idle.bytes(light))?)
        .tooltip("Jarvis · siaga")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| match event.id.as_ref() {
            "talk" => assistant::talk_now(app),
            "mute" => {
                let muted = mute_item.is_checked().unwrap_or(false);
                app.state::<assistant::Assistant>().set_muted(muted);
                if muted {
                    assistant::cancel(app);
                }
                set_icon(
                    app,
                    if muted { Icon::Muted } else { Icon::Idle },
                    muted_tooltip(muted),
                );
            }
            "open" => windows::show_settings(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                windows::show_settings(tray.app_handle());
            }
        })
        .build(app)?;
    watch_theme(app.clone());
    Ok(())
}

/// Pintasan diganti di Pengaturan: perbarui label di menu tray.
pub fn set_hotkey_label(app: &AppHandle, hotkey: &str) {
    if let Some(item) = app.try_state::<TalkItem>() {
        if let Err(e) = item.0.set_accelerator(Some(hotkey)) {
            log::warn!("label pintasan tray: {e}");
        }
    }
}

fn muted_tooltip(muted: bool) -> &'static str {
    if muted {
        "Jarvis · mikrofon dibisukan"
    } else {
        "Jarvis · siaga"
    }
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
    match state {
        AssistantState::Idle => set_icon(app, Icon::Idle, "Jarvis · siaga"),
        _ => set_icon(app, Icon::Listening, "Jarvis · aktif"),
    }
}
