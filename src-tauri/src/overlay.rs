//! Jendela overlay "pulau kaca": transparan, selalu di atas, tembus klik,
//! tidak mengambil fokus.
//!
//! Jendelanya transparan per piksel dan bentuk kaca (sudut bulat, tint, garis tepi,
//! bayangan) digambar CSS, jadi tepinya halus. Versi sebelumnya memakai blur Acrylic dan
//! `SetWindowRgn`: region Windows tidak punya anti-aliasing (sudutnya bergerigi seperti
//! kotak-kotak) dan Acrylic tetap mengisi kotak jendela di Windows 11.

use tauri::{AppHandle, LogicalSize, Manager, PhysicalPosition, WebviewWindow};

use crate::settings::{OverlayPosition, SettingsStore};

pub const LABEL: &str = "overlay";

fn window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window(LABEL)
}

pub fn setup(app: &AppHandle) {
    let Some(win) = window(app) else { return };
    let _ = win.set_ignore_cursor_events(true);

    #[cfg(windows)]
    if let Ok(hwnd) = win.hwnd() {
        plain_frame(hwnd.0 as _);
    }
}

pub fn show(app: &AppHandle) {
    if let Some(win) = window(app) {
        reposition(app, &win);
        let _ = win.show();
        // Pastikan tetap tembus klik setelah ditampilkan ulang.
        let _ = win.set_ignore_cursor_events(true);
    }
}

pub fn hide(app: &AppHandle) {
    if let Some(win) = window(app) {
        let _ = win.hide();
    }
}

/// Dipanggil UI overlay setiap ukuran pulau berubah, agar jendela selalu pas
/// dengan pulau (plus ruang bayangan yang sudah dihitung UI).
#[tauri::command]
pub fn overlay_fit(app: AppHandle, width: f64, height: f64) -> Result<(), String> {
    let win = window(&app).ok_or("overlay tidak ditemukan")?;
    let width = width.clamp(120.0, 800.0).ceil();
    let height = height.clamp(40.0, 560.0).ceil();
    win.set_size(LogicalSize::new(width, height))
        .map_err(|e| e.to_string())?;
    reposition(&app, &win);
    Ok(())
}

/// Letakkan overlay di monitor tempat kursor berada: tengah horizontal,
/// vertikal sesuai pengaturan (atas, tengah, bawah).
fn reposition(app: &AppHandle, win: &WebviewWindow) {
    let pos = app.state::<SettingsStore>().get().overlay_position;
    let Ok(size) = win.outer_size() else { return };

    let monitor = app
        .cursor_position()
        .ok()
        .and_then(|c| app.monitor_from_point(c.x, c.y).ok().flatten())
        .or_else(|| app.primary_monitor().ok().flatten());
    let Some(m) = monitor else { return };

    let (mx, my) = (m.position().x, m.position().y);
    let (mw, mh) = (m.size().width as i32, m.size().height as i32);
    let (w, h) = (size.width as i32, size.height as i32);

    let x = mx + (mw - w) / 2;
    // Tepi atas pulau tetap di tempat saat tingginya bertambah (kecuali posisi bawah).
    let y = match pos {
        OverlayPosition::Top => my + mh * 8 / 100,
        OverlayPosition::Center => my + mh * 36 / 100,
        OverlayPosition::Bottom => my + mh * 86 / 100 - h,
    };
    let _ = win.set_position(PhysicalPosition::new(x, y));
}

/// Windows 11 memberi jendela tanpa bingkai sudut bulat kecil dan garis tepi 1 px.
/// Keduanya dimatikan supaya hanya bentuk dari CSS yang terlihat.
#[cfg(windows)]
fn plain_frame(hwnd: windows_sys::Win32::Foundation::HWND) {
    use windows_sys::Win32::Graphics::Dwm::{
        DwmSetWindowAttribute, DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE,
        DWMWCP_DONOTROUND,
    };
    /// `DWMWA_COLOR_NONE`: tanpa garis tepi.
    const COLOR_NONE: u32 = 0xFFFF_FFFE;
    // SAFETY: hwnd milik jendela overlay yang masih hidup; ukuran data sesuai atributnya.
    // Di Windows 10 atribut ini tidak dikenal dan panggilannya gagal tanpa efek.
    unsafe {
        let corner = DWMWCP_DONOTROUND;
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_WINDOW_CORNER_PREFERENCE as u32,
            (&corner as *const i32).cast(),
            std::mem::size_of::<i32>() as u32,
        );
        DwmSetWindowAttribute(
            hwnd,
            DWMWA_BORDER_COLOR as u32,
            (&COLOR_NONE as *const u32).cast(),
            std::mem::size_of::<u32>() as u32,
        );
    }
}
