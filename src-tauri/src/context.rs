//! Konteks layar untuk AI: isi clipboard dan jendela yang sedang aktif.
//!
//! Hanya dibaca kalau pengguna menyebutnya dengan jelas ("ringkas yang aku copy",
//! "jendela ini aplikasi apa"), tidak pernah diam-diam di setiap perintah.

/// Batas isi clipboard yang dikirim ke AI.
const MAX_CLIPBOARD: usize = 4000;

#[cfg(windows)]
#[path = "clipboard.rs"]
mod clipboard;

/// Pengguna menyebut clipboard / teks yang disalin.
pub fn wants_clipboard(text: &str) -> bool {
    let t = text.to_lowercase();
    let words: Vec<&str> = t
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    if words
        .iter()
        .any(|w| matches!(*w, "jangan" | "without" | "never"))
    {
        return false;
    }
    if words.windows(2).any(|pair| {
        matches!(
            pair,
            ["cara", "kerja"]
                | ["cara", "baca"]
                | ["cara", "membaca"]
                | ["how", "to"]
                | ["how", "does"]
                | ["what", "is"]
                | ["apa", "itu"]
        )
    }) {
        return false;
    }
    let named = words.iter().any(|w| matches!(*w, "clipboard" | "klipbor"))
        || words.windows(2).any(|pair| pair == ["papan", "klip"]);
    let copied = t.contains("yang")
        && ["copy", "kopas", "dicopy", "salin", "kusalin", "copas"]
            .iter()
            .any(|w| {
                t.split(|c: char| !c.is_alphanumeric())
                    .any(|x| x.ends_with(w))
            });
    let operation = words.iter().any(|w| {
        matches!(
            *w,
            "ringkas"
                | "ringkaskan"
                | "terjemahkan"
                | "bacakan"
                | "baca"
                | "bacain"
                | "summarize"
                | "summarise"
                | "translate"
                | "read"
                | "analisis"
                | "analyze"
        )
    });
    let content = copied
        || (named
            && words
                .iter()
                .any(|w| matches!(*w, "isi" | "teks" | "text" | "content" | "contents")));
    (named || copied) && (operation || content)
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
unsafe fn open_clipboard_retry() -> bool {
    use windows_sys::Win32::System::DataExchange::OpenClipboard;
    for _ in 0..5 {
        if OpenClipboard(std::ptr::null_mut()) != 0 {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    false
}

#[cfg(windows)]
pub fn clipboard_text() -> Option<String> {
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, IsClipboardFormatAvailable,
    };
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
    const CF_UNICODETEXT: u32 = 13;
    // SAFETY: clipboard dibuka, datanya disalin selagi terkunci, lalu dilepas dan ditutup.
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT) == 0 || !open_clipboard_retry() {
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

#[cfg(windows)]
unsafe fn set_dword_format(name: &str, value: u32) {
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::DataExchange::{RegisterClipboardFormatW, SetClipboardData};
    use windows_sys::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE,
    };
    let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
    let fmt = RegisterClipboardFormatW(wide.as_ptr());
    if fmt == 0 {
        return;
    }
    let hmem = GlobalAlloc(GMEM_MOVEABLE, std::mem::size_of::<u32>());
    if hmem.is_null() {
        return;
    }
    let ptr = GlobalLock(hmem) as *mut u32;
    if ptr.is_null() {
        GlobalFree(hmem);
        return;
    }
    *ptr = value;
    GlobalUnlock(hmem);
    if SetClipboardData(fmt, hmem).is_null() {
        GlobalFree(hmem);
    }
}

#[cfg(windows)]
fn set_clipboard_internal(text: &str, private: bool) -> Result<(), String> {
    use windows_sys::Win32::Foundation::GlobalFree;
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{
        GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE,
    };
    const CF_UNICODETEXT: u32 = 13;
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide.len() * std::mem::size_of::<u16>();
    // SAFETY: membuka clipboard, mengalokasikan buffer global UTF-16, lalu menyerahkannya ke Windows.
    unsafe {
        if !open_clipboard_retry() {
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
        } else if private {
            // Jauhkan tempelan dikte sementara dari Riwayat Clipboard & sinkronisasi cloud Windows.
            set_dword_format("CanIncludeInClipboardHistory", 0);
            set_dword_format("CanUploadToCloudClipboard", 0);
        }
        CloseClipboard();
        if ok {
            Ok(())
        } else {
            Err("Gagal menyalin teks ke clipboard.".into())
        }
    }
}

/// Tulis teks ke clipboard Windows (`CF_UNICODETEXT`).
#[cfg(windows)]
pub fn set_clipboard_text(text: &str) -> Result<(), String> {
    set_clipboard_internal(text, false)
}

#[cfg(not(windows))]
pub fn set_clipboard_text(_text: &str) -> Result<(), String> {
    Ok(())
}

#[cfg(windows)]
fn send_ctrl_v() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    };
    const VK_CONTROL: u16 = 0x11;
    const VK_V: u16 = 0x56;
    let key = |vk: u16, flags: u32| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let inputs = [
        key(VK_CONTROL, 0),
        key(VK_V, 0),
        key(VK_V, KEYEVENTF_KEYUP),
        key(VK_CONTROL, KEYEVENTF_KEYUP),
    ];
    // SAFETY: array statis empat event keyboard valid selama pemanggilan.
    unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        ) == inputs.len() as u32
    }
}

/// Tempelkan `text` ke aplikasi yang sedang fokus lewat clipboard sementara (tidak masuk riwayat
/// clipboard Windows), kirim `Ctrl+V`, lalu pulihkan isi clipboard sebelumnya bila belum berubah.
#[cfg(windows)]
pub fn paste_and_restore(text: &str, alive: impl Fn() -> bool) -> Result<bool, String> {
    clipboard::paste(text, alive)
}

#[cfg(not(windows))]
pub fn paste_and_restore(_text: &str, _alive: impl Fn() -> bool) -> Result<bool, String> {
    Err("Dikte hanya tersedia di Windows.".into())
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
        assert!(!wants_clipboard("apa itu clipboard"));
        assert!(!wants_clipboard("jelaskan cara kerja clipboard Windows"));
        assert!(!wants_clipboard("how does clipboard history work"));
        assert!(!wants_clipboard("jangan baca clipboard"));
        assert!(!wants_clipboard(
            "how to read clipboard contents in Windows"
        ));
        assert!(wants_clipboard("summarize my clipboard"));
        assert!(wants_window("jendela ini aplikasi apa"));
        assert!(wants_window("ringkas halaman ini"));
        assert!(!wants_window("buka aplikasi spotify"));
    }
}
