//! Ikon dan panel system tray. Panel tindakan cepat muncul lewat klik kanan; klik kiri
//! sengaja tidak melakukan apa pun.

use tauri::{
    image::Image,
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, Window, WindowEvent,
};

use std::sync::{
    atomic::{AtomicBool, AtomicU8, Ordering},
    Mutex,
};
use std::time::{Duration, Instant};

use crate::{assistant, assistant::AssistantState, mic_mute, windows};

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
const PANEL_HEIGHT_UPDATE: f64 = 184.0;
const TRAY_STATUS_EVENT: &str = "tray://status";

#[derive(serde::Serialize, Clone)]
pub struct TrayStatus {
    pub muted: bool,
    pub update_version: Option<String>,
}

fn current_status(app: &AppHandle) -> TrayStatus {
    TrayStatus {
        muted: app.state::<assistant::Assistant>().is_muted(),
        update_version: crate::updater::available_version(),
    }
}

/// Minta WebView2 memangkas penggunaan memori saat panel tray disembunyikan (best effort).
#[cfg(windows)]
fn set_panel_memory_low(panel: &WebviewWindow, low: bool) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{
        ICoreWebView2_19, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW,
        COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL,
    };
    use windows_core::Interface;
    let _ = panel.with_webview(move |webview| unsafe {
        let Ok(core) = webview.controller().CoreWebView2() else {
            return;
        };
        let Ok(core) = core.cast::<ICoreWebView2_19>() else {
            return;
        };
        let level = if low {
            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW
        } else {
            COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_NORMAL
        };
        let _ = core.SetMemoryUsageTargetLevel(level);
    });
}

#[cfg(not(windows))]
fn set_panel_memory_low(_panel: &WebviewWindow, _low: bool) {}

fn hide_panel(panel: &WebviewWindow) -> tauri::Result<()> {
    set_panel_memory_low(panel, true);
    panel.hide()
}

#[derive(Default)]
struct PanelClick {
    dismissed_over_icon: Option<Instant>,
    closes_on_release: bool,
}

impl PanelClick {
    fn take_recent_dismissal(&mut self) -> bool {
        self.dismissed_over_icon
            .take()
            .is_some_and(|at| at.elapsed() < Duration::from_millis(400))
    }

    fn press(&mut self, visible: bool) {
        let dismissed = self.take_recent_dismissal();
        self.closes_on_release = visible || dismissed;
    }

    fn release(&mut self) -> bool {
        let dismissed = self.take_recent_dismissal();
        std::mem::take(&mut self.closes_on_release) || dismissed
    }
}

pub fn setup(app: &AppHandle) -> tauri::Result<()> {
    app.manage(Mutex::new(PanelClick::default()));

    let muted = app.state::<assistant::Assistant>().is_muted();
    let icon = if muted { Icon::Muted } else { Icon::Idle };
    CURRENT.store(icon as u8, Ordering::Relaxed);
    let light = light_taskbar();
    LIGHT.store(light, Ordering::Relaxed);
    TrayIconBuilder::with_id(TRAY_ID)
        .icon(Image::from_bytes(icon.bytes(light))?)
        .tooltip(format_tooltip(muted, false, None))
        .on_tray_icon_event(|tray, event| {
            let app = tray.app_handle();
            let click = app.state::<Mutex<PanelClick>>();
            match event {
                // Hanya klik kanan yang membuka panel; klik kiri dan klik ganda diabaikan.
                TrayIconEvent::Click {
                    button: MouseButton::Right,
                    button_state: MouseButtonState::Down,
                    ..
                } => {
                    let visible = app
                        .get_webview_window(PANEL)
                        .is_some_and(|panel| panel.is_visible().unwrap_or(false));
                    click.lock().unwrap().press(visible);
                }
                TrayIconEvent::Click {
                    button: MouseButton::Right,
                    button_state: MouseButtonState::Up,
                    position,
                    ..
                } => {
                    let close = click.lock().unwrap().release();
                    if let Some(panel) = app
                        .get_webview_window(PANEL)
                        .filter(|panel| panel.is_visible().unwrap_or(false))
                    {
                        let _ = hide_panel(&panel);
                    } else if !close {
                        let app = app.clone();
                        tauri::async_runtime::spawn_blocking(move || {
                            if let Err(e) = show_panel(&app, position) {
                                log::warn!("panel tray: {e}");
                            }
                        });
                    }
                }
                TrayIconEvent::Leave { .. } => *click.lock().unwrap() = PanelClick::default(),
                _ => {}
            }
        })
        .build(app)?;
    watch_theme(app.clone());
    Ok(())
}

fn show_panel(app: &AppHandle, anchor: PhysicalPosition<f64>) -> tauri::Result<()> {
    static OPENING: Mutex<()> = Mutex::new(());
    let Ok(_guard) = OPENING.try_lock() else {
        return Ok(());
    };
    let panel = if let Some(panel) = app.get_webview_window(PANEL) {
        panel
    } else {
        WebviewWindowBuilder::new(app, PANEL, WebviewUrl::App("tray/index.html".into()))
            .title("Menu GogoJarvis")
            .decorations(false)
            .resizable(false)
            .skip_taskbar(true)
            .always_on_top(true)
            .visible(false)
            .inner_size(PANEL_WIDTH, PANEL_HEIGHT)
            .build()?
    };

    let status = current_status(app);
    let target_h = if status.update_version.is_some() {
        PANEL_HEIGHT_UPDATE
    } else {
        PANEL_HEIGHT
    };
    if let Some(monitor) = app.monitor_from_point(anchor.x, anchor.y)? {
        let scale = monitor.scale_factor();
        let size = PhysicalSize::new(
            (PANEL_WIDTH * scale).round() as u32,
            (target_h * scale).round() as u32,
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
    set_panel_memory_low(&panel, false);
    let _ = panel.emit(TRAY_STATUS_EVENT, &status);
    panel.show()?;
    panel.set_focus()
}

pub fn on_window_event(window: &Window, event: &WindowEvent) {
    if window.label() != PANEL
        || !matches!(event, WindowEvent::Focused(false))
        || !window.is_visible().unwrap_or(false)
    {
        return;
    }

    let app = window.app_handle();
    if cursor_over_icon(app) {
        // Explorer can move focus away before it sends the corresponding tray click.
        app.state::<Mutex<PanelClick>>()
            .lock()
            .unwrap()
            .dismissed_over_icon = Some(Instant::now());
    }
    if let Some(panel) = app.get_webview_window(PANEL) {
        let _ = hide_panel(&panel);
    } else {
        let _ = window.hide();
    }
}

fn cursor_over_icon(app: &AppHandle) -> bool {
    let (Ok(cursor), Some(rect)) = (
        app.cursor_position(),
        app.tray_by_id(TRAY_ID)
            .and_then(|tray| tray.rect().ok().flatten()),
    ) else {
        return false;
    };
    // TrayIcon::rect and cursor_position both report physical screen coordinates on Windows.
    let position = rect.position.to_physical::<f64>(1.0);
    let size = rect.size.to_physical::<f64>(1.0);
    (position.x..position.x + size.width).contains(&cursor.x)
        && (position.y..position.y + size.height).contains(&cursor.y)
}

#[derive(serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    State,
    ToggleMute,
    Update,
    Settings,
    Exit,
    Dismiss,
}

#[tauri::command]
pub fn tray_action(window: WebviewWindow, action: Action) -> Result<TrayStatus, String> {
    if window.label() != PANEL {
        return Err("Aksi ini hanya tersedia di panel tray".into());
    }
    let app = window.app_handle();
    match action {
        Action::State => {}
        Action::ToggleMute => toggle_mute(app)?,
        Action::Update => {
            hide_panel(&window).map_err(|e| e.to_string())?;
            if crate::updater::available_version().is_some() {
                let app = app.clone();
                tauri::async_runtime::spawn(async move {
                    if let Err(e) = crate::updater::install(&app).await {
                        log::warn!("pembaruan dari tray gagal: {e}");
                    }
                });
            }
        }
        Action::Settings => {
            hide_panel(&window).map_err(|e| e.to_string())?;
            windows::show_settings(app);
        }
        Action::Exit => app.exit(0),
        Action::Dismiss => hide_panel(&window).map_err(|e| e.to_string())?,
    }
    Ok(current_status(app))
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

/// Perbarui tooltip dan panel tray saat ketersediaan update berubah.
pub fn reflect_update(app: &AppHandle, version: Option<&str>) {
    let muted = app.state::<assistant::Assistant>().is_muted();
    let tip = format_tooltip(muted, false, version);
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let _ = tray.set_tooltip(Some(tip));
    }
    if let Some(panel) = app.get_webview_window(PANEL) {
        let _ = panel.emit(TRAY_STATUS_EVENT, current_status(app));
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
    fn tray_release_does_not_reopen_panel_dismissed_before_press() {
        let mut click = PanelClick {
            dismissed_over_icon: Some(Instant::now()),
            ..PanelClick::default()
        };
        click.press(false);
        assert!(click.release());
        click.press(false);
        assert!(!click.release());
    }

    #[test]
    fn tray_release_closes_panel_visible_when_pressed() {
        let mut click = PanelClick::default();
        click.press(true);
        assert!(click.release());
    }

    #[test]
    fn old_focus_loss_does_not_consume_new_click() {
        let mut click = PanelClick {
            dismissed_over_icon: Some(Instant::now() - Duration::from_secs(1)),
            ..PanelClick::default()
        };
        click.press(false);
        assert!(!click.release());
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
