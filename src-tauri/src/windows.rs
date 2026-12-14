//! Jendela web (pengaturan & sambutan). Keduanya dibuat saat dibuka dan dihancurkan
//! saat ditutup (Jarvis tetap di tray), supaya WebView2-nya tidak menyedot RAM
//! selama Jarvis hanya siaga di system tray. Saat siaga, tidak ada jendela web
//! yang hidup: semua event ke Pengaturan dibuang kalau jendelanya belum terbuka.

use std::sync::Mutex;

use tauri::{AppHandle, Emitter, Manager, WebviewWindowBuilder};

pub const SETTINGS: &str = "settings";
pub const WELCOME: &str = "welcome";

static PENDING_MAKE_COMMAND: Mutex<Option<String>> = Mutex::new(None);

pub fn show_settings(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || open_settings(&app));
}

pub fn show_settings_make_command(app: &AppHandle, phrase: String) {
    let phrase = phrase.trim().to_string();
    if phrase.is_empty() {
        show_settings(app);
        return;
    }
    *PENDING_MAKE_COMMAND
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(phrase.clone());
    if let Some(win) = app.get_webview_window(SETTINGS) {
        let _ = win.emit("settings://make-command", phrase);
    }
    show_settings(app);
}

pub fn take_pending_make_command() -> Option<String> {
    PENDING_MAKE_COMMAND
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take()
}

pub fn show_welcome(app: &AppHandle) {
    let app = app.clone();
    tauri::async_runtime::spawn_blocking(move || open_welcome(&app));
}

pub fn finish_welcome(app: &AppHandle, open_settings_after: bool) {
    let store = app.state::<crate::settings::SettingsStore>();
    let mut s = store.get();
    if !s.onboarding_done {
        s.onboarding_done = true;
        if let Err(e) = store.set(s.clone()) {
            log::warn!("onboarding_done: {e}");
        }
    }
    if let Some(w) = app.get_webview_window(WELCOME) {
        let _ = w.destroy();
    }
    if s.jarvis_enabled {
        crate::setup::first_run(app);
    }
    if open_settings_after {
        show_settings(app);
    }
}

#[cfg(windows)]
fn strip_transparent_window_border(w: &tauri::WebviewWindow) {
    use windows_sys::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE,
        DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND,
    };
    let _ = w.set_shadow(false);
    let Ok(hwnd) = w.hwnd() else {
        return;
    };
    let border = DWMWA_COLOR_NONE;
    let corners = DWMWCP_DONOTROUND as u32;
    // SAFETY: `border` dan `corners` adalah u32 lokal 4 byte yang valid untuk handle HWND.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd.0 as _,
            DWMWA_BORDER_COLOR as u32,
            std::ptr::addr_of!(border).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd.0 as _,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            std::ptr::addr_of!(corners).cast(),
            std::mem::size_of::<u32>() as u32,
        );
    }
}

fn open_welcome(app: &AppHandle) {
    static OPENING: Mutex<()> = Mutex::new(());
    let Ok(_guard) = OPENING.try_lock() else {
        return;
    };
    let win = match app.get_webview_window(WELCOME) {
        Some(w) => w,
        None => {
            let Some(cfg) = app.config().app.windows.iter().find(|w| w.label == WELCOME) else {
                return;
            };
            match WebviewWindowBuilder::from_config(app, cfg).and_then(|b| b.build()) {
                Ok(w) => {
                    #[cfg(windows)]
                    strip_transparent_window_border(&w);
                    let app_close = app.clone();
                    w.on_window_event(move |event| {
                        if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                            api.prevent_close();
                            finish_welcome(&app_close, false);
                        }
                    });
                    w
                }
                Err(e) => {
                    log::warn!("jendela sambutan: {e}");
                    return;
                }
            }
        }
    };
    let _ = win.unminimize();
    let _ = win.show();
    let _ = win.set_focus();
}

fn open_settings(app: &AppHandle) {
    static OPENING: Mutex<()> = Mutex::new(());
    let Ok(_guard) = OPENING.try_lock() else {
        return;
    };
    let win = match app.get_webview_window(SETTINGS) {
        Some(w) => w,
        None => {
            let Some(cfg) = app
                .config()
                .app
                .windows
                .iter()
                .find(|w| w.label == SETTINGS)
            else {
                return;
            };
            match WebviewWindowBuilder::from_config(app, cfg).and_then(|b| b.build()) {
                Ok(w) => {
                    #[cfg(windows)]
                    strip_transparent_window_border(&w);
                    let app_close = app.clone();
                    w.on_window_event(move |event| {
                        if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                            api.prevent_close();
                            if let Some(win) = app_close.get_webview_window(SETTINGS) {
                                let _ = win.destroy();
                            }
                        }
                    });
                    w
                }
                Err(e) => {
                    log::warn!("jendela pengaturan: {e}");
                    return;
                }
            }
        }
    };
    let _ = win.unminimize();
    let _ = win.show();
    let _ = win.set_focus();
}
