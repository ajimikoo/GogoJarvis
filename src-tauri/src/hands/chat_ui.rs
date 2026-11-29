//! Mengetik dan mengirim pesan ke jendela chat WhatsApp atau Discord yang sedang terbuka.
//!
//! Menggunakan UI Automation Windows untuk memastikan fokus berada di kotak ketik pesan
//! (bukan kotak pencarian atau address bar browser), lalu mengetik lewat `SendInput`
//! dan menekan Enter. Selalu dipanggil setelah pengguna mengonfirmasi ("ya").

use super::{close, system};

const BROWSERS: &[&str] = &[
    "chrome.exe",
    "msedge.exe",
    "firefox.exe",
    "brave.exe",
    "opera.exe",
    "vivaldi.exe",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatWindow {
    pub hwnd: isize,
    pub app: &'static str,
    pub title: String,
}

/// Kenali apakah jendela yang sedang aktif adalah WhatsApp atau Discord (aplikasi desktop
/// maupun tab aktif di browser).
pub fn detect_chat_app(title: &str, exe: &str) -> Option<&'static str> {
    let exe_l = exe.trim().to_ascii_lowercase();
    let title_l = title.trim().to_ascii_lowercase();
    if exe_l.contains("whatsapp") {
        return Some("WhatsApp");
    }
    if exe_l.contains("discord") {
        return Some("Discord");
    }
    if BROWSERS.contains(&exe_l.as_str()) {
        if title_l.contains("whatsapp") {
            return Some("WhatsApp");
        }
        if title_l.contains("discord") {
            return Some("Discord");
        }
    }
    None
}

/// Jendela WhatsApp atau Discord yang sedang aktif di layar saat ini.
pub fn active_chat_window() -> Option<ChatWindow> {
    let win = close::active_win()?;
    let app = detect_chat_app(&win.title, &win.exe)?;
    Some(ChatWindow {
        hwnd: win.id,
        app,
        title: win.title,
    })
}

/// Bersihkan baris baru agar `type_text` tidak mengirim Enter prematur di tengah pesan.
pub fn sanitize_chat_text(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Nilai kecocokan kontrol input di dalam jendela chat. Nilai negatif = kotak pencarian /
/// address bar yang tidak boleh dipakai untuk mengirim pesan.
pub fn score_input_candidate(name: &str, is_edit: bool, bottom: i32, win_bottom: i32) -> i32 {
    let lower = name.trim().to_ascii_lowercase();
    const EXPLICIT_COMPOSER: &[&str] = &[
        "message #",
        "message @",
        "type a message",
        "ketik pesan",
        "kirim pesan",
        "tulis pesan",
    ];
    let explicit = EXPLICIT_COMPOSER.iter().any(|p| lower.starts_with(p));
    const REJECT: &[&str] = &[
        "search",
        "cari",
        "pencarian",
        "filter",
        "find",
        "telusuri",
        "address",
        "alamat",
        "url",
    ];
    if !explicit && REJECT.iter().any(|w| lower.contains(w)) {
        return -1000;
    }
    let mut score = if is_edit { 30 } else { 20 };
    const HINTS: &[&str] = &[
        "message",
        "pesan",
        "ketik",
        "type a message",
        "balas",
        "reply",
        "chat",
        "kirim",
    ];
    if explicit || HINTS.iter().any(|w| lower.contains(w)) {
        score += 200;
    }
    if win_bottom > 0 && bottom > 0 {
        let ratio = ((i64::from(bottom) * 100) / i64::from(win_bottom)).clamp(0, 100) as i32;
        score += ratio;
    }
    score
}

/// Fokuskan jendela chat target, pastikan kotak ketik pesan aktif, ketik teks, lalu tekan Enter.
pub fn send_to_window(hwnd: isize, expected_app: &str, text: &str) -> Result<(), String> {
    let clean = sanitize_chat_text(text);
    if clean.is_empty() {
        return Err("Isi pesan kosong.".into());
    }
    close::focus_window(hwnd)?;
    let Some(active) = close::active_win().filter(|w| w.id == hwnd) else {
        return Err("Jendela chat sudah berpindah atau ditutup.".into());
    };
    if detect_chat_app(&active.title, &active.exe) != Some(expected_app) {
        return Err(format!(
            "Tab atau jendela {expected_app} sudah berpindah, pengiriman dibatalkan."
        ));
    }
    if !imp::focus_chat_input(hwnd)? {
        return Err(format!(
            "Kotak ketik pesan di {expected_app} tidak ditemukan. Pastikan ruang chat sudah terbuka."
        ));
    }
    system::type_text(&clean)?;
    std::thread::sleep(std::time::Duration::from_millis(60));
    system::press_enter()
}

#[cfg(windows)]
mod imp {
    use super::score_input_candidate;
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationElement, TreeScope_Descendants,
        UIA_DocumentControlTypeId, UIA_EditControlTypeId,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, GetWindowThreadProcessId};

    fn is_editable_control(el: &IUIAutomationElement) -> Option<bool> {
        // SAFETY: panggilan COM baca-saja pada elemen UIA aktif.
        unsafe {
            let ct = el.CurrentControlType().ok()?;
            let is_edit = if ct == UIA_EditControlTypeId {
                true
            } else if ct == UIA_DocumentControlTypeId {
                false
            } else {
                return None;
            };
            if !el.CurrentIsEnabled().ok()?.as_bool()
                || !el.CurrentIsKeyboardFocusable().ok()?.as_bool()
            {
                return None;
            }
            Some(is_edit)
        }
    }

    fn rect_inside(inner: RECT, outer: RECT) -> bool {
        let w = inner.right - inner.left;
        let h = inner.bottom - inner.top;
        let outer_h = outer.bottom - outer.top;
        // Tolak elemen dokumen setinggi halaman penuh browser (bukan kotak ketik pesan).
        w > 20
            && h > 10
            && (outer_h <= 0 || h < outer_h / 2)
            && inner.left >= outer.left - 8
            && inner.right <= outer.right + 8
            && inner.top >= outer.top - 8
            && inner.bottom <= outer.bottom + 8
    }

    /// Pastikan fokus keyboard berada di kotak ketik pesan dalam `hwnd`.
    pub fn focus_chat_input(hwnd: isize) -> Result<bool, String> {
        let raw_hwnd = HWND(hwnd as *mut _);
        // SAFETY: panggilan Win32 & COM UI Automation standar pada jendela target.
        unsafe {
            let mut win_rect = RECT::default();
            if GetWindowRect(raw_hwnd, &mut win_rect).is_err() {
                return Err("Gagal membaca posisi jendela chat.".into());
            }
            let mut target_pid: u32 = 0;
            GetWindowThreadProcessId(raw_hwnd, Some(&mut target_pid));

            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("UI Automation tidak tersedia: {e}"))?;

            // 1. Jalur cepat: jika kursor sudah berada di kotak ketik pesan di jendela target.
            if let Ok(focused) = uia.GetFocusedElement() {
                let same_pid = focused
                    .CurrentProcessId()
                    .ok()
                    .is_some_and(|p| p as u32 == target_pid);
                if let (true, Some(is_edit), Ok(r)) = (
                    same_pid,
                    is_editable_control(&focused),
                    focused.CurrentBoundingRectangle(),
                ) {
                    let name = focused
                        .CurrentName()
                        .map(|s| s.to_string())
                        .unwrap_or_default();
                    let rel_bottom = r.bottom - win_rect.top;
                    let win_h = win_rect.bottom - win_rect.top;
                    if rect_inside(r, win_rect)
                        && score_input_candidate(&name, is_edit, rel_bottom, win_h) >= 0
                    {
                        return Ok(true);
                    }
                }
            }

            // 2. Cari kotak ketik pesan di dalam jendela chat dan fokuskan.
            let root = uia
                .ElementFromHandle(raw_hwnd)
                .map_err(|e| format!("Gagal membaca elemen jendela chat: {e}"))?;
            let cond = uia
                .CreateTrueCondition()
                .map_err(|e| format!("UI Automation: {e}"))?;
            let all = root
                .FindAll(TreeScope_Descendants, &cond)
                .map_err(|e| format!("Gagal mencari kotak pesan: {e}"))?;

            let win_h = win_rect.bottom - win_rect.top;
            let mut best: Option<(i32, IUIAutomationElement)> = None;
            let count = all.Length().unwrap_or(0);
            for i in 0..count {
                let Ok(el) = all.GetElement(i) else {
                    continue;
                };
                let Some(is_edit) = is_editable_control(&el) else {
                    continue;
                };
                let Ok(r) = el.CurrentBoundingRectangle() else {
                    continue;
                };
                if !rect_inside(r, win_rect) {
                    continue;
                }
                let name = el
                    .CurrentName()
                    .map(|s| s.to_string())
                    .unwrap_or_default();
                let rel_bottom = r.bottom - win_rect.top;
                let score = score_input_candidate(&name, is_edit, rel_bottom, win_h);
                if score >= 0 && best.as_ref().is_none_or(|(b, _)| score > *b) {
                    best = Some((score, el));
                }
            }

            let Some((_, target)) = best else {
                return Ok(false);
            };
            target
                .SetFocus()
                .map_err(|e| format!("Gagal memfokuskan kotak pesan: {e}"))?;
            std::thread::sleep(std::time::Duration::from_millis(60));
            Ok(true)
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn focus_chat_input(_hwnd: isize) -> Result<bool, String> {
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_whatsapp_and_discord_desktop_and_web() {
        assert_eq!(
            detect_chat_app("WhatsApp", "whatsapp.exe"),
            Some("WhatsApp")
        );
        assert_eq!(
            detect_chat_app("(2) WhatsApp - Google Chrome", "chrome.exe"),
            Some("WhatsApp")
        );
        assert_eq!(
            detect_chat_app("#general | Server - Discord", "discord.exe"),
            Some("Discord")
        );
        assert_eq!(
            detect_chat_app("Discord | #chat - Microsoft Edge", "msedge.exe"),
            Some("Discord")
        );
        assert_eq!(detect_chat_app("Google - Google Chrome", "chrome.exe"), None);
        assert_eq!(detect_chat_app("notes.txt - Notepad", "notepad.exe"), None);
    }

    #[test]
    fn scores_composer_above_search_bars() {
        let search = score_input_candidate("Search or start new chat", true, 120, 800);
        let composer = score_input_candidate("Type a message", true, 760, 800);
        let discord_msg = score_input_candidate("Message #general", false, 770, 800);
        let address = score_input_candidate("Address and search bar", true, 50, 800);
        assert!(search < 0);
        assert!(address < 0);
        assert!(composer > 200);
        assert!(discord_msg > 200);
    }

    #[test]
    fn sanitizes_newlines_into_single_line() {
        assert_eq!(
            sanitize_chat_text("  halo\nbentar lagi\r\nsampai  "),
            "halo bentar lagi sampai"
        );
    }
}
