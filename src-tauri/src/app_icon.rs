//! Ikon aplikasi untuk banner notifikasi, diambil dari Windows (Shell) per AppUserModelID.
//! Hasil disimpan per aplikasi; aplikasi tanpa ikon jatuh ke huruf awal di pulau.

use std::collections::{HashMap, HashSet};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::Duration;

use crate::island::Artwork;

#[cfg(windows)]
const SIDE: i32 = 64;

type IconCache = Mutex<HashMap<String, Option<Arc<Artwork>>>>;
static CACHE: OnceLock<IconCache> = OnceLock::new();

/// Batas tunggu ikon pada cache miss; lewat ini banner tampil dulu dengan huruf awal.
const WAIT: Duration = Duration::from_millis(350);

static IN_FLIGHT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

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

#[cfg(not(windows))]
fn load(_app_id: &str) -> Option<Artwork> {
    None
}

#[cfg(windows)]
fn load(app_id: &str) -> Option<Artwork> {
    use std::ffi::c_void;
    use windows::core::HSTRING;
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::{
        DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
    };
    use windows::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{
        IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF_ICONONLY,
    };

    // SAFETY: semua panggilan Win32/COM di bawah dipakai di thread ini saja; handle bitmap
    // dan DC dilepas sebelum keluar.
    unsafe {
        let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let result = (|| {
            let path = HSTRING::from(format!("shell:AppsFolder\\{app_id}"));
            let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&path, None).ok()?;
            let hbmp = factory
                .GetImage(SIZE { cx: SIDE, cy: SIDE }, SIIGBF_ICONONLY)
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
        })();
        if com {
            CoUninitialize();
        }
        result
    }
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
}
