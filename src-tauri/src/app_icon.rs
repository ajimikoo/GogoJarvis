//! Ikon aplikasi untuk banner notifikasi, diambil dari Windows (Shell) per AppUserModelID.
//! Hasil disimpan per aplikasi; aplikasi tanpa ikon jatuh ke huruf awal di pulau.

use std::collections::{HashMap, HashSet};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::Duration;

use crate::island::Artwork;

#[cfg(windows)]
const SIDE: i32 = 64;
#[cfg(windows)]
const DOCK_SIDE: i32 = 128;

type IconCache = Mutex<HashMap<String, Option<Arc<Artwork>>>>;
static CACHE: OnceLock<IconCache> = OnceLock::new();
static DOCK_CACHE: OnceLock<IconCache> = OnceLock::new();

/// Batas tunggu ikon pada cache miss; lewat ini banner tampil dulu dengan huruf awal.
const WAIT: Duration = Duration::from_millis(350);

static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
static DOCK_IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

/// Ikon aplikasi dengan AppUserModelID `app_id` (mis. "5319275A.WhatsAppDesktop_…!App").
/// Cache hit langsung; cache miss menunggu paling lama `WAIT`. Pengambilan jalan terus di
/// thread latar dan hasilnya disimpan untuk notifikasi berikutnya, jadi pemanggil tidak
/// pernah tertahan oleh Shell yang lambat.
pub fn icon_for(app_id: &str) -> Option<Arc<Artwork>> {
    if app_id.trim().is_empty() {
        return None;
    }
    let cache = CACHE.get_or_init(Default::default);
    if let Ok(map) = cache.lock() {
        if let Some(hit) = map.get(app_id) {
            return hit.clone();
        }
    }
    let in_flight = IN_FLIGHT.get_or_init(Default::default);
    // Satu pengambilan per aplikasi; yang lain langsung memakai huruf awal.
    let started = in_flight
        .lock()
        .map(|mut set| set.insert(app_id.to_string()))
        .unwrap_or(false);
    if !started {
        return None;
    }
    let (tx, rx) = mpsc::channel();
    let id = app_id.to_string();
    // Shell butuh COM apartemen sendiri, jadi dijalankan di thread terpisah.
    let spawned = std::thread::Builder::new()
        .name("app-icon".into())
        .spawn(move || {
            let icon = load(&id).map(Arc::new);
            if let Ok(mut map) = CACHE.get_or_init(Default::default).lock() {
                map.insert(id.clone(), icon.clone());
            }
            if let Ok(mut set) = IN_FLIGHT.get_or_init(Default::default).lock() {
                set.remove(&id);
            }
            let _ = tx.send(icon);
        });
    if spawned.is_err() {
        if let Ok(mut set) = in_flight.lock() {
            set.remove(app_id);
        }
        return None;
    }
    rx.recv_timeout(WAIT).ok().flatten()
}

/// Ikon resolusi tinggi (128x128) untuk Mac Dock; cache hit langsung dikembalikan, sedangkan
/// cache miss dimuat di latar belakang lalu memicu `dock::wake()` agar UI langsung segar.
pub fn icon_for_dock(key: &str) -> Option<Arc<Artwork>> {
    if key.trim().is_empty() {
        return None;
    }
    let cache = DOCK_CACHE.get_or_init(Default::default);
    if let Ok(map) = cache.lock() {
        if let Some(hit) = map.get(key) {
            return hit.clone();
        }
    }
    let in_flight = DOCK_IN_FLIGHT.get_or_init(Default::default);
    let started = in_flight
        .lock()
        .map(|mut set| set.insert(key.to_string()))
        .unwrap_or(false);
    if !started {
        return None;
    }
    let id = key.to_string();
    let spawned = std::thread::Builder::new()
        .name("dock-icon".into())
        .spawn(move || {
            let icon = load_dock_icon(&id).map(Arc::new);
            if let Ok(mut map) = DOCK_CACHE.get_or_init(Default::default).lock() {
                map.insert(id.clone(), icon);
            }
            if let Ok(mut set) = DOCK_IN_FLIGHT.get_or_init(Default::default).lock() {
                set.remove(&id);
            }
            crate::dock::wake();
        });
    if spawned.is_err() {
        if let Ok(mut set) = in_flight.lock() {
            set.remove(key);
        }
    }
    None
}

#[cfg(not(windows))]
fn load(_app_id: &str) -> Option<Artwork> {
    None
}

#[cfg(not(windows))]
fn load_dock_icon(_key: &str) -> Option<Artwork> {
    None
}

#[cfg(windows)]
fn load_dock_icon(key: &str) -> Option<Artwork> {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};

    // SAFETY: semua panggilan Win32/COM di bawah dipakai di thread ini saja; handle dan
    // apartemen COM dilepas sebelum keluar.
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let result = if key.starts_with("shell:") {
            load_from_shell_item_sized(key, DOCK_SIDE)
        } else {
            let p = std::path::Path::new(key);
            if p.is_absolute() && !key.starts_with(r"\\") && (p.is_file() || p.is_dir()) {
                load_from_shell_item_sized(key, DOCK_SIDE).or_else(|| load_file_icon(key))
            } else {
                None
            }
        }
        .or_else(|| load_from_shell_item_sized(&format!("shell:AppsFolder\\{key}"), DOCK_SIDE))
        .or_else(|| load_from_registry(key));
        if com {
            CoUninitialize();
        }
        result
    }
}

#[cfg(windows)]
unsafe fn load_file_icon(path: &str) -> Option<Artwork> {
    use windows::core::HSTRING;
    use windows::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, SelectObject, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    };
    use windows::Win32::Storage::FileSystem::FILE_FLAGS_AND_ATTRIBUTES;
    use windows::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON};
    use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, DrawIconEx, DI_NORMAL};

    let mut icon = SHFILEINFOW::default();
    let ok = SHGetFileInfoW(
        &HSTRING::from(path),
        FILE_FLAGS_AND_ATTRIBUTES(0),
        Some(&mut icon),
        std::mem::size_of::<SHFILEINFOW>() as u32,
        SHGFI_ICON | SHGFI_LARGEICON,
    );
    if ok == 0 || icon.hIcon.is_invalid() {
        return None;
    }

    const SIDE: i32 = 48;
    let result = (|| {
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return None;
        }
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: SIDE,
                biHeight: -SIDE,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let result = (|| {
            let bitmap =
                CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
            let old = SelectObject(dc, bitmap.into());
            let pixels = (!bits.is_null() && !old.is_invalid())
                .then(|| {
                    let buffer = std::slice::from_raw_parts_mut(
                        bits.cast::<u8>(),
                        (SIDE * SIDE * 4) as usize,
                    );
                    buffer.fill(0);
                    DrawIconEx(dc, 0, 0, icon.hIcon, SIDE, SIDE, 0, None, DI_NORMAL).ok()?;
                    Some(buffer.to_vec())
                })
                .flatten();
            if !old.is_invalid() {
                SelectObject(dc, old);
            }
            let _ = DeleteObject(bitmap.into());
            let mut pixels = pixels?;
            if pixels.chunks_exact(4).all(|p| p[3] == 0) {
                for pixel in pixels.chunks_exact_mut(4) {
                    if pixel[..3] != [0, 0, 0] {
                        pixel[3] = 255;
                    }
                }
            }
            premultiply_if_needed(&mut pixels);
            Some(Artwork {
                side: SIDE as u32,
                pixels,
            })
        })();
        let _ = DeleteDC(dc);
        result
    })();
    let _ = DestroyIcon(icon.hIcon);
    result
}

#[cfg(windows)]
fn load(app_id: &str) -> Option<Artwork> {
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};

    // SAFETY: semua panggilan Win32/COM di bawah dipakai di thread ini saja; handle dan
    // apartemen COM dilepas sebelum keluar.
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let result = load_from_shell_item(&format!("shell:AppsFolder\\{app_id}"))
            .or_else(|| load_from_registry(app_id))
            .or_else(|| {
                let p = std::path::Path::new(app_id);
                (p.is_absolute() && !app_id.starts_with(r"\\") && p.is_file())
                    .then(|| load_from_shell_item(app_id))
                    .flatten()
            });
        if com {
            CoUninitialize();
        }
        result
    }
}

#[cfg(windows)]
unsafe fn load_from_shell_item(parsing_name: &str) -> Option<Artwork> {
    load_from_shell_item_sized(parsing_name, SIDE)
}

#[cfg(windows)]
unsafe fn load_from_shell_item_sized(parsing_name: &str, req_side: i32) -> Option<Artwork> {
    use std::ffi::c_void;
    use windows::core::HSTRING;
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::{
        DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
    };
    use windows::Win32::UI::Shell::{
        IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_ICONONLY,
    };

    let path = HSTRING::from(parsing_name);
    let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&path, None).ok()?;
    let hbmp = factory
        .GetImage(
            SIZE {
                cx: req_side,
                cy: req_side,
            },
            SIIGBF_ICONONLY,
        )
        .ok()?;
    let mut bm = BITMAP::default();
    let got = GetObjectW(
        HGDIOBJ(hbmp.0),
        std::mem::size_of::<BITMAP>() as i32,
        Some((&mut bm as *mut BITMAP).cast::<c_void>()),
    );
    let side = bm.bmWidth;
    let pixels = if got == 0 || side <= 0 || side != bm.bmHeight {
        None
    } else {
        let mut info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: side,
                // Negatif: baris dari atas ke bawah.
                biHeight: -side,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut buf = vec![0u8; (side * side * 4) as usize];
        let dc = GetDC(None);
        let lines = GetDIBits(
            dc,
            hbmp,
            0,
            side as u32,
            Some(buf.as_mut_ptr().cast::<c_void>()),
            &mut info,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, dc);
        (lines != 0).then_some(buf)
    };
    let _ = DeleteObject(HGDIOBJ(hbmp.0));
    let mut pixels = pixels?;
    premultiply_if_needed(&mut pixels);
    Some(Artwork {
        side: side as u32,
        pixels,
    })
}

#[cfg(windows)]
fn read_bounded_bytes(path: &str, max_bytes: usize) -> Option<Vec<u8>> {
    use std::io::Read;

    let file = std::fs::File::open(path).ok()?;
    if file
        .metadata()
        .ok()
        .is_some_and(|m| m.len() > max_bytes as u64)
    {
        return None;
    }
    let mut buf = Vec::new();
    file.take(max_bytes as u64 + 1).read_to_end(&mut buf).ok()?;
    (buf.len() <= max_bytes).then_some(buf)
}

#[cfg(windows)]
unsafe fn load_from_registry(app_id: &str) -> Option<Artwork> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

    const MAX_ICON_BYTES: usize = 8 * 1024 * 1024;
    if app_id.trim().is_empty() || app_id.contains(['\\', '\0']) || app_id.contains("..") {
        return None;
    }
    let prefixes = [
        (HKEY_CURRENT_USER, "SOFTWARE\\Classes\\AppUserModelId"),
        (HKEY_LOCAL_MACHINE, "SOFTWARE\\Classes\\AppUserModelId"),
        (
            HKEY_CURRENT_USER,
            "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Notifications\\Settings",
        ),
        (
            HKEY_LOCAL_MACHINE,
            "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Notifications\\Settings",
        ),
    ];
    for (root, prefix) in prefixes {
        let subkey = format!("{prefix}\\{app_id}");
        let Some(raw_uri) = read_reg_string(root, &subkey, "IconUri") else {
            continue;
        };
        let Some(path) = resolve_icon_uri(&raw_uri) else {
            continue;
        };
        let Some(mut art) = read_bounded_bytes(&path, MAX_ICON_BYTES)
            .and_then(|bytes| crate::island::decode_artwork_bytes(&bytes, SIDE as u32))
            .or_else(|| load_from_shell_item(&path))
        else {
            continue;
        };
        ensure_dark_bg_visible(&mut art.pixels);
        return Some(art);
    }
    None
}

#[cfg(windows)]
unsafe fn read_reg_string(
    root: windows_sys::Win32::Foundation::HANDLE,
    subkey: &str,
    value_name: &str,
) -> Option<String> {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegOpenKeyExW, RegQueryValueExW, HKEY, KEY_READ, REG_EXPAND_SZ, REG_SZ,
    };

    let sub_wide: Vec<u16> = subkey.encode_utf16().chain(Some(0)).collect();
    let mut hkey: HKEY = std::ptr::null_mut();
    if RegOpenKeyExW(root, sub_wide.as_ptr(), 0, KEY_READ, &mut hkey) != ERROR_SUCCESS
        || hkey.is_null()
    {
        return None;
    }
    let val_wide: Vec<u16> = value_name.encode_utf16().chain(Some(0)).collect();
    let mut val_type: u32 = 0;
    let mut size: u32 = 0;
    let first = RegQueryValueExW(
        hkey,
        val_wide.as_ptr(),
        std::ptr::null_mut(),
        &mut val_type,
        std::ptr::null_mut(),
        &mut size,
    );
    if first != ERROR_SUCCESS || (val_type != REG_SZ && val_type != REG_EXPAND_SZ) || size < 2 {
        let _ = RegCloseKey(hkey);
        return None;
    }
    let mut buf = vec![0u16; (size as usize).div_ceil(2)];
    let rc = RegQueryValueExW(
        hkey,
        val_wide.as_ptr(),
        std::ptr::null_mut(),
        &mut val_type,
        buf.as_mut_ptr().cast(),
        &mut size,
    );
    let _ = RegCloseKey(hkey);
    if rc != ERROR_SUCCESS {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

#[cfg(windows)]
fn resolve_icon_uri(raw: &str) -> Option<String> {
    use windows::core::HSTRING;
    use windows::Win32::UI::Shell::SHLoadIndirectString;

    let expanded = expand_env_vars(raw.trim().trim_matches('"'));
    if expanded.is_empty() {
        return None;
    }
    let candidate = if let Some(rest) = expanded.strip_prefix("ms-resource://") {
        let pkg = rest.split('/').next().unwrap_or("");
        if pkg.is_empty() || pkg.contains(['\\', '\0']) || pkg.contains("..") {
            return None;
        }
        let sys_root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_string());
        let pri = format!(r"{sys_root}\SystemResources\{pkg}\{pkg}.pri");
        if !std::path::Path::new(&pri).is_file() {
            return None;
        }
        format!("@{{{pri}?{expanded}}}")
    } else {
        expanded
    };

    let resolved = if candidate.starts_with('@') {
        let mut out = vec![0u16; 1024];
        // SAFETY: buffer stack/heap UTF-16 valid untuk SHLoadIndirectString.
        let ok =
            unsafe { SHLoadIndirectString(&HSTRING::from(candidate.as_str()), &mut out, None) }
                .is_ok();
        if !ok {
            return None;
        }
        let len = out.iter().position(|&c| c == 0).unwrap_or(out.len());
        expand_env_vars(&String::from_utf16_lossy(&out[..len]))
    } else {
        candidate
    };

    let path = normalize_file_uri(&resolved)?;
    if path.starts_with(r"\\") || !std::path::Path::new(&path).is_file() {
        return None;
    }
    Some(path)
}

/// Direct2D butuh BGRA premultiplied. Bitmap Shell biasanya sudah begitu; bila ada kanal
/// yang melebihi alfa, anggap lurus dan kalikan dengan alfa.
#[cfg_attr(not(windows), allow(dead_code))]
fn premultiply_if_needed(px: &mut [u8]) {
    let straight = px
        .chunks_exact(4)
        .any(|c| c[0] > c[3] || c[1] > c[3] || c[2] > c[3]);
    if !straight {
        return;
    }
    for c in px.chunks_exact_mut(4) {
        let a = u32::from(c[3]);
        for v in &mut c[..3] {
            *v = (u32::from(*v) * a / 255) as u8;
        }
    }
}

/// Ekspansi `%VAR%` menggunakan environment proses.
#[cfg_attr(not(windows), allow(dead_code))]
fn expand_env_vars(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(end) = after.find('%') {
            let name = &after[..end];
            if !name.is_empty() {
                if let Some(val) = std::env::var_os(name).and_then(|v| v.into_string().ok()) {
                    out.push_str(&val);
                    rest = &after[end + 1..];
                    continue;
                }
            }
            out.push('%');
            out.push_str(name);
            out.push('%');
            rest = &after[end + 1..];
        } else {
            out.push_str(&rest[start..]);
            return out;
        }
    }
    out.push_str(rest);
    out
}

/// Ubah `file:///C:/...` atau path biasa menjadi path lokal Windows (tolak skema eksternal/UNC).
#[cfg_attr(not(windows), allow(dead_code))]
fn normalize_file_uri(input: &str) -> Option<String> {
    let s = input.trim().trim_matches('"');
    if s.is_empty() || s.starts_with(r"\\") {
        return None;
    }
    let lower = s.to_ascii_lowercase();
    if let Some(rest) = lower
        .starts_with("file:///")
        .then(|| &s["file:///".len()..])
    {
        let decoded = decode_uri_bytes(rest);
        let win = decoded.replace('/', "\\");
        return (!win.is_empty() && !win.starts_with('\\')).then_some(win);
    }
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("ms-appx:")
        || lower.starts_with("ms-appdata:")
        || lower.starts_with("ms-resource:")
    {
        return None;
    }
    Some(s.to_string())
}

#[cfg_attr(not(windows), allow(dead_code))]
fn decode_uri_bytes(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_nibble(bytes[i + 1]), hex_nibble(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Ikon monokrom hitam-transparan dari Windows (`@BackgroundAccessToastIcon.png`, dll.)
/// nyaris tak terlihat di atas pulau gelap: angkat ke putih sambil menjaga kanal alfa.
#[cfg_attr(not(windows), allow(dead_code))]
fn ensure_dark_bg_visible(px: &mut [u8]) {
    let mut has_visible = false;
    let mut has_alpha = false;
    for c in px.chunks_exact(4) {
        if c[3] < 245 {
            has_alpha = true;
        }
        if c[3] > 20 {
            has_visible = true;
            if c[0].max(c[1]).max(c[2]) >= 85 {
                return;
            }
        }
    }
    if !has_visible || !has_alpha {
        return;
    }
    for c in px.chunks_exact_mut(4) {
        let a = c[3];
        c[0] = a;
        c[1] = a;
        c[2] = a;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn premultiplies_only_straight_pixels() {
        let mut already = [10u8, 20, 30, 200];
        premultiply_if_needed(&mut already);
        assert_eq!(already, [10, 20, 30, 200]);

        let mut straight = [255u8, 255, 255, 128];
        premultiply_if_needed(&mut straight);
        assert_eq!(straight, [128, 128, 128, 128]);
    }

    #[test]
    fn normalizes_icon_uris_and_dark_silhouettes() {
        std::env::set_var("JARVIS_TEST_ROOT", r"C:\Windows");
        assert_eq!(
            expand_env_vars(r"%JARVIS_TEST_ROOT%\System32\@AudioToastIcon.png"),
            r"C:\Windows\System32\@AudioToastIcon.png"
        );
        std::env::remove_var("JARVIS_TEST_ROOT");

        assert_eq!(
            normalize_file_uri("file:///C:/Program%20Files/App/icon.png").as_deref(),
            Some(r"C:\Program Files\App\icon.png")
        );
        assert_eq!(normalize_file_uri(r"\\server\share\icon.png"), None);
        assert_eq!(normalize_file_uri("https://example.com/a.png"), None);

        let mut dark = [0u8, 0, 0, 0, 12, 12, 12, 200];
        ensure_dark_bg_visible(&mut dark);
        assert_eq!(dark, [0, 0, 0, 0, 200, 200, 200, 200]);

        let mut colored = [0u8, 0, 0, 0, 220, 120, 40, 255];
        ensure_dark_bg_visible(&mut colored);
        assert_eq!(colored, [0, 0, 0, 0, 220, 120, 40, 255]);
    }
}
