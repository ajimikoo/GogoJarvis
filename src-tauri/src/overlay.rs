//! Jendela overlay "pulau kaca": transparan, selalu di atas, tembus klik,
//! tidak mengambil fokus. Di Windows diberi efek Acrylic dan dipotong
//! menjadi persegi panjang membulat agar blur hanya ada di bentuk pulau.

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
    {
        use window_vibrancy::{apply_acrylic, apply_blur};
        // Tint gelap tipis; warna kaca utama tetap diatur CSS sesuai pengaturan.
        if apply_acrylic(&win, Some((18, 20, 24, 110))).is_err() {
            let _ = apply_blur(&win, Some((18, 20, 24, 110)));
        }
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

/// Dipanggil UI overlay setiap ukuran pulau berubah, agar jendela (dan area blur)
/// selalu pas dengan bentuk pulau.
#[tauri::command]
pub fn overlay_fit(app: AppHandle, width: f64, height: f64, radius: f64) -> Result<(), String> {
    let win = window(&app).ok_or("overlay tidak ditemukan")?;
    let width = width.clamp(120.0, 720.0).ceil();
    let height = height.clamp(40.0, 480.0).ceil();
    win.set_size(LogicalSize::new(width, height))
        .map_err(|e| e.to_string())?;
    reposition(&app, &win);

    #[cfg(windows)]
    {
        let scale = win.scale_factor().unwrap_or(1.0);
        round_region(
            &win,
            (width * scale) as i32,
            (height * scale) as i32,
            (radius * scale) as i32,
        );
    }
    #[cfg(not(windows))]
    let _ = radius;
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

#[cfg(windows)]
fn round_region(win: &WebviewWindow, w: i32, h: i32, r: i32) {
    use windows_sys::Win32::Graphics::Gdi::{CreateRoundRectRgn, SetWindowRgn};
    let Ok(hwnd) = win.hwnd() else { return };
    unsafe {
        // +1 karena batas kanan/bawah region bersifat eksklusif.
        let rgn = CreateRoundRectRgn(0, 0, w + 1, h + 1, r * 2, r * 2);
        // Windows mengambil alih kepemilikan region; tidak perlu DeleteObject.
        SetWindowRgn(hwnd.0 as _, rgn, 1);
    }
}
