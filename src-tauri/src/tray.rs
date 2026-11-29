//! Ikon dan menu system tray.

use tauri::{
    image::Image,
    menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, Window, WindowEvent,
};

use std::sync::{
    atomic::{AtomicBool, AtomicU8, Ordering},
    Mutex,
};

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

const PANEL: &str = "tray-panel";
const PANEL_WIDTH: f64 = 218.0;
const PANEL_HEIGHT: f64 = 144.0;

struct MuteItem(CheckMenuItem<tauri::Wry>);

pub fn setup(app: &AppHandle) -> tauri::Result<()> {
    let mute = CheckMenuItem::with_id(app, "mute", "Bisukan mikrofon", true, false, None::<&str>)?;
    let open = MenuItem::with_id(app, "open", "Pengaturan", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Keluar", true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;
    let menu = Menu::with_items(app, &[&mute, &open, &separator, &quit])?;
    app.manage(MuteItem(mute.clone()));

    let light = light_taskbar();
    LIGHT.store(light, Ordering::Relaxed);
    TrayIconBuilder::with_id(TRAY_ID)
        .icon(Image::from_bytes(Icon::Idle.bytes(light))?)
        .tooltip("Jarvis · siaga")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(move |app, event| match event.id.as_ref() {
            "mute" => set_muted(app, mute.is_checked().unwrap_or(false)),
            "open" => windows::show_settings(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                position,
                ..
            } = event
            {
                let app = tray.app_handle().clone();
                tauri::async_runtime::spawn_blocking(move || {
                    if let Err(e) = toggle_panel(&app, position) {
                        log::warn!("panel tray: {e}");
                    }
                });
            }
        })
        .build(app)?;
    watch_theme(app.clone());
    Ok(())
}

fn toggle_panel(app: &AppHandle, anchor: PhysicalPosition<f64>) -> tauri::Result<()> {
    static OPENING: Mutex<()> = Mutex::new(());
    let Ok(_guard) = OPENING.try_lock() else {
        return Ok(());
    };
    let panel = if let Some(panel) = app.get_webview_window(PANEL) {
        if panel.is_visible()? {
            return panel.hide();
        }
        panel
    } else {
        WebviewWindowBuilder::new(app, PANEL, WebviewUrl::App("tray/index.html".into()))
            .title("Menu Jarvis")
            .decorations(false)
            .resizable(false)
            .skip_taskbar(true)
            .always_on_top(true)
            .visible(false)
            .inner_size(PANEL_WIDTH, PANEL_HEIGHT)
            .build()?
    };

    if let Some(monitor) = app.monitor_from_point(anchor.x, anchor.y)? {
        let scale = monitor.scale_factor();
        let size = PhysicalSize::new(
            (PANEL_WIDTH * scale).round() as u32,
            (PANEL_HEIGHT * scale).round() as u32,
        );
        let area = monitor.work_area();
        let gap = (8.0 * scale).round() as i32;
        let min = area.position;
        let right = min.x + area.size.width.saturating_sub(size.width) as i32;
        let bottom = min.y + area.size.height.saturating_sub(size.height) as i32;
        let x = (anchor.x.round() as i32 - size.width as i32 / 2).clamp(min.x, right);
        let above = anchor.y.round() as i32 - size.height as i32 - gap;
        let y = if above >= min.y {
            above
        } else {
            anchor.y.round() as i32 + gap
        }
        .clamp(min.y, bottom);
        panel.set_position(PhysicalPosition::new(x, y))?;
        panel.set_size(size)?;
    }
    panel.show()?;
    panel.set_focus()
}

pub fn on_window_event(window: &Window, event: &WindowEvent) {
    if window.label() == PANEL && matches!(event, WindowEvent::Focused(false)) {
        let _ = window.hide();
    }
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    State,
    ToggleMute,
    Settings,
    Exit,
    Dismiss,
}

#[tauri::command]
pub fn tray_action(window: WebviewWindow, action: Action) -> Result<bool, String> {
    if window.label() != PANEL {
        return Err("Aksi ini hanya tersedia di panel tray".into());
    }
    let app = window.app_handle();
    match action {
        Action::State => {}
        Action::ToggleMute => set_muted(app, !app.state::<assistant::Assistant>().is_muted()),
        Action::Settings => {
            window.hide().map_err(|e| e.to_string())?;
            windows::show_settings(app);
        }
        Action::Exit => app.exit(0),
        Action::Dismiss => window.hide().map_err(|e| e.to_string())?,
    }
    Ok(app.state::<assistant::Assistant>().is_muted())
}

fn set_muted(app: &AppHandle, muted: bool) {
    app.state::<assistant::Assistant>().set_muted(muted);
    if muted {
        assistant::cancel(app);
    }
    let _ = app.state::<MuteItem>().0.set_checked(muted);
    set_icon(
        app,
        if muted { Icon::Muted } else { Icon::Idle },
        muted_tooltip(muted),
    );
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
