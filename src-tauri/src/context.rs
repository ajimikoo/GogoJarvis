//! Konteks layar untuk AI: isi clipboard dan jendela yang sedang aktif.
//!
//! Hanya dibaca kalau pengguna menyebutnya dengan jelas ("ringkas yang aku copy",
//! "jendela ini aplikasi apa"), tidak pernah diam-diam di setiap perintah.

/// Batas isi clipboard yang dikirim ke AI.
const MAX_CLIPBOARD: usize = 4000;

/// Pengguna menyebut clipboard / teks yang disalin.
pub fn wants_clipboard(text: &str) -> bool {
    let t = text.to_lowercase();
    ["clipboard", "klipbor", "papan klip"]
        .iter()
        .any(|w| t.contains(w))
        || (t.contains("yang")
            && ["copy", "kopas", "dicopy", "salin", "kusalin", "copas"]
                .iter()
                .any(|w| {
                    t.split(|c: char| !c.is_alphanumeric())
                        .any(|x| x.ends_with(w))
                }))
}

/// Pengguna menyebut jendela/aplikasi yang sedang dibuka.
pub fn wants_window(text: &str) -> bool {
    let t = text.to_lowercase();
    [
        "jendela ini",
        "aplikasi ini",
        "window ini",
        "app ini",
        "program ini",
        "halaman ini",
        "tab ini",
        "jendela aktif",
        "aplikasi aktif",
        "lagi aku buka",
        "sedang aku buka",
        "lagi kubuka",
        "this window",
        "this app",
        "this page",
    ]
    .iter()
    .any(|w| t.contains(w))
}

/// Teks tambahan untuk pesan ke AI, atau `None` kalau pengguna tidak memintanya.
pub fn for_prompt(text: &str) -> Option<String> {
    let mut parts = Vec::new();
    if wants_clipboard(text) {
        match clipboard_text() {
            Some(c) => {
                let mut c: String = c.trim().chars().take(MAX_CLIPBOARD).collect();
                if c.chars().count() == MAX_CLIPBOARD {
                    c.push_str(" …(terpotong)");
                }
                log::info!(
                    "konteks: isi clipboard ({} karakter) disertakan",
                    c.chars().count()
                );
                parts.push(format!("[Isi clipboard pengguna]\n{c}"));
            }
            None => parts.push("[Clipboard kosong atau bukan teks]".into()),
        }
    }
    if wants_window(text) {
        if let Some((title, exe)) = active_window() {
            log::info!("konteks: jendela aktif disertakan");
            parts.push(format!("[Jendela aktif] judul “{title}”, program {exe}"));
        }
    }
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}

/// Judul dan nama program jendela yang sedang aktif (bukan Jarvis sendiri).
pub fn active_window() -> Option<(String, String)> {
    crate::hands::close::active_window()
}

#[cfg(windows)]
pub fn clipboard_text() -> Option<String> {
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable, OpenClipboard,
    };
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    const CF_UNICODETEXT: u32 = 13;
    // SAFETY: clipboard dibuka, datanya disalin selagi terkunci, lalu dilepas dan ditutup.
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT) == 0 {
            return None;
        }
        // Aplikasi lain bisa sedang memegang clipboard: coba beberapa kali.
        let mut opened = false;
        for _ in 0..5 {
            if OpenClipboard(std::ptr::null_mut()) != 0 {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        if !opened {
            return None;
        }
        let handle = GetClipboardData(CF_UNICODETEXT);
        let mut out = None;
        if !handle.is_null() {
            let ptr = GlobalLock(handle) as *const u16;
            if !ptr.is_null() {
                let max = GlobalSize(handle) / 2;
                let mut len = 0usize;
                while len < max && *ptr.add(len) != 0 {
                    len += 1;
                }
                out = Some(String::from_utf16_lossy(std::slice::from_raw_parts(
                    ptr, len,
                )));
                GlobalUnlock(handle);
            }
        }
        CloseClipboard();
        out.filter(|t| !t.trim().is_empty())
    }
}

#[cfg(not(windows))]
pub fn clipboard_text() -> Option<String> {
    None
}

/// Tulis teks ke clipboard Windows (`CF_UNICODETEXT`).
#[cfg(windows)]
pub fn set_clipboard_text(text: &str) -> Result<(), String> {
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE,
    };
    const CF_UNICODETEXT: u32 = 13;
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide.len() * std::mem::size_of::<u16>();
    // SAFETY: membuka clipboard, mengalokasikan buffer global UTF-16, lalu menyerahkannya ke Windows.
    unsafe {
        let mut opened = false;
        for _ in 0..5 {
            if OpenClipboard(std::ptr::null_mut()) != 0 {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        if !opened {
            return Err("Clipboard sedang dipakai aplikasi lain.".into());
        }
        let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if hmem.is_null() {
            CloseClipboard();
            return Err("Gagal menyiapkan memori clipboard.".into());
        }
        let ptr = GlobalLock(hmem) as *mut u16;
        if ptr.is_null() {
            GlobalFree(hmem);
            CloseClipboard();
            return Err("Gagal mengunci memori clipboard.".into());
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
        GlobalUnlock(hmem);
        EmptyClipboard();
        let ok = !SetClipboardData(CF_UNICODETEXT, hmem).is_null();
        if !ok {
            GlobalFree(hmem);
        }
        CloseClipboard();
        if ok {
            Ok(())
        } else {
            Err("Gagal menyalin teks ke clipboard.".into())
        }
    }
}

#[cfg(not(windows))]
pub fn set_clipboard_text(_text: &str) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_when_asked() {
        assert!(wants_clipboard("ringkas teks yang aku copy"));
        assert!(wants_clipboard("terjemahkan isi clipboard ke inggris"));
        assert!(wants_clipboard("jelaskan yang barusan kusalin"));
        assert!(!wants_clipboard("buka chrome"));
        assert!(!wants_clipboard("kopi apa yang enak"));
        assert!(wants_window("jendela ini aplikasi apa"));
        assert!(wants_window("ringkas halaman ini"));
        assert!(!wants_window("buka aplikasi spotify"));
    }
}
