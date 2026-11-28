//! Jendela overlay "pulau kaca": transparan, selalu di atas, tembus klik,
//! tidak mengambil fokus. Di Windows diberi blur Acrylic dan dipotong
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
    if let Ok(hwnd) = win.hwnd() {
        glass::apply(hwnd.0 as _);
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

/// Blur Acrylic lewat `SetWindowCompositionAttribute`.
///
/// Backdrop resmi Windows 11 (`DWMWA_SYSTEMBACKDROP_TYPE`) hanya tampil saat
/// jendela aktif; overlay tidak pernah aktif karena tidak boleh mencuri fokus,
/// sehingga backdrop itu jatuh ke warna abu-abu solid. Accent policy ini tetap
/// mem-blur meski jendela tidak aktif, di Windows 10 maupun 11.
#[cfg(windows)]
mod glass {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryA};

    #[repr(C)]
    struct AccentPolicy {
        accent_state: u32,
        accent_flags: u32,
        gradient_color: u32,
        animation_id: u32,
    }

    #[repr(C)]
    struct CompositionData {
        attribute: u32,
        data: *mut c_void,
        size: usize,
    }

    const WCA_ACCENT_POLICY: u32 = 19;
    const ACCENT_ENABLE_BLURBEHIND: u32 = 3;
    const ACCENT_ENABLE_ACRYLICBLURBEHIND: u32 = 4;
    /// Warna tint dalam format 0xAABBGGRR: abu kebiruan gelap, alpha rendah.
    /// Kepekatan utama diatur CSS sesuai pengaturan "Kepekatan kaca".
    const TINT: u32 = 0x2018_1614;

    type SetWca = unsafe extern "system" fn(HWND, *mut CompositionData) -> i32;

    pub fn apply(hwnd: HWND) {
        unsafe {
            let user32 = LoadLibraryA(c"user32.dll".as_ptr().cast());
            if user32.is_null() {
                return;
            }
            let Some(proc) =
                GetProcAddress(user32, c"SetWindowCompositionAttribute".as_ptr().cast())
            else {
                return;
            };
            let set: SetWca = std::mem::transmute(proc);
            for state in [ACCENT_ENABLE_ACRYLICBLURBEHIND, ACCENT_ENABLE_BLURBEHIND] {
                let mut policy = AccentPolicy {
                    accent_state: state,
                    accent_flags: 2,
                    gradient_color: TINT,
                    animation_id: 0,
                };
                let mut data = CompositionData {
                    attribute: WCA_ACCENT_POLICY,
                    data: (&mut policy as *mut AccentPolicy).cast(),
                    size: std::mem::size_of::<AccentPolicy>(),
                };
                if set(hwnd, &mut data) != 0 {
                    return;
                }
            }
        }
    }
}
