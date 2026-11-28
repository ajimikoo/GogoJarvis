//! Ikon dan menu system tray.

use tauri::{
    image::Image,
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager,
};

use crate::{assistant, assistant::AssistantState, windows};

pub const TRAY_ID: &str = "jarvis";

const ICON_IDLE: &[u8] = include_bytes!("../icons/tray-idle.png");
const ICON_LISTENING: &[u8] = include_bytes!("../icons/tray-listening.png");
const ICON_MUTED: &[u8] = include_bytes!("../icons/tray-muted.png");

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
    TrayIconBuilder::with_id(TRAY_ID)
        .icon(Image::from_bytes(ICON_IDLE)?)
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
                    if muted { ICON_MUTED } else { ICON_IDLE },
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

fn set_icon(app: &AppHandle, bytes: &[u8], tooltip: &str) {
    if let (Some(tray), Ok(img)) = (app.tray_by_id(TRAY_ID), Image::from_bytes(bytes)) {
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
        AssistantState::Idle => set_icon(app, ICON_IDLE, "Jarvis · siaga"),
        _ => set_icon(app, ICON_LISTENING, "Jarvis · aktif"),
    }
}
