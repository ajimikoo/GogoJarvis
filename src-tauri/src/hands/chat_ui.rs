//! Mengetik dan mengirim pesan ke jendela chat WhatsApp atau Discord yang sedang terbuka.
//!
//! Menggunakan UI Automation Windows untuk:
//! - Memverifikasi tujuan (nama proses desktop atau URL address bar browser — bukan judul tab).
//! - Memastikan fokus berada di kotak ketik pesan (bukan kotak pencarian atau address bar).
//! - Menolak pengiriman jika ruang chat/tab berpindah atau kotak pesan sudah berisi draf.
//! - Memverifikasi ulang fokus jendela sebelum mengetik dan sebelum menekan Enter.

use super::{close, system};
use crate::settings::ContactAlias;
use strsim::jaro_winkler;

const BROWSERS: &[&str] = &[
    "chrome.exe",
    "msedge.exe",
    "firefox.exe",
    "brave.exe",
    "opera.exe",
    "vivaldi.exe",
];

/// Skor minimal agar elemen dianggap kotak ketik pesan yang meyakinkan (memerlukan bukti label).
const COMPOSER_MIN_SCORE: i32 = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatWindow {
    pub hwnd: isize,
    pub app: &'static str,
    /// Identitas ruang chat (judul tanpa badge angka belum dibaca + label kotak pesan).
    pub identity: String,
}

/// Kenali aplikasi chat desktop berdasarkan nama proses OS (tidak bisa dipalsukan halaman web).
pub fn detect_desktop_chat_app(exe: &str) -> Option<&'static str> {
    let exe_l = exe.trim().to_ascii_lowercase();
    if exe_l.contains("whatsapp") {
        return Some("WhatsApp");
    }
    if exe_l.contains("discord") {
        return Some("Discord");
    }
    None
}

/// Verifikasi apakah URL di address bar browser benar-benar milik WhatsApp Web atau Discord.
pub fn verify_browser_chat_url(url: &str) -> Option<&'static str> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return None;
    }
    let without_scheme = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .unwrap_or(trimmed);
    let authority = without_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    let host = authority
        .rsplit('@')
        .next()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("");
    match host {
        "web.whatsapp.com" => Some("WhatsApp"),
        "discord.com" | "ptb.discord.com" | "canary.discord.com" | "discordapp.com" => {
            Some("Discord")
        }
        _ => None,
    }
}

/// Normalisasi judul jendela dengan membuang awalan badge angka belum dibaca seperti `"(3) "`.
pub fn normalize_chat_title(title: &str) -> String {
    let s = title.trim();
    if let Some((_, after)) = s
        .strip_prefix('(')
        .and_then(|rest| rest.split_once(')'))
        .filter(|(num, _)| !num.is_empty() && num.chars().all(|c| c.is_ascii_digit()))
    {
        return after.trim_start().to_string();
    }
    s.to_string()
}

fn identify_chat_window(win: &close::Win) -> Option<(&'static str, String)> {
    let app = if let Some(desktop) = detect_desktop_chat_app(&win.exe) {
        desktop
    } else if BROWSERS.contains(&win.exe.trim().to_ascii_lowercase().as_str()) {
        // Untuk browser, wajib verifikasi host dari address bar (tidak pernah percaya judul tab).
        let url = imp::browser_address_url(win.id)?;
        verify_browser_chat_url(&url)?
    } else {
        return None;
    };
    let composer_label = imp::composer_name(win.id).unwrap_or_default();
    let identity = format!(
        "{}|{}",
        normalize_chat_title(&win.title),
        composer_label.trim()
    );
    Some((app, identity))
}

/// Jendela WhatsApp atau Discord yang sedang aktif di layar saat ini.
pub fn active_chat_window() -> Option<ChatWindow> {
    let win = close::active_win()?;
    let (app, identity) = identify_chat_window(&win)?;
    Some(ChatWindow {
        hwnd: win.id,
        app,
        identity,
    })
}

/// Cocokkan nama kontak yang diucapkan dengan daftar alias kontak di Pengaturan.
pub fn match_contact_alias<'a>(
    query: &str,
    contacts: &'a [ContactAlias],
) -> Option<&'a ContactAlias> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    if let Some(exact) = contacts.iter().find(|c| c.name.trim().to_lowercase() == q) {
        return Some(exact);
    }
    if let Some(sub) = contacts.iter().find(|c| {
        let name = c.name.trim().to_lowercase();
        !name.is_empty() && (name.starts_with(&q) || q.starts_with(&name))
    }) {
        return Some(sub);
    }
    contacts
        .iter()
        .filter_map(|c| {
            let score = jaro_winkler(&q, &c.name.trim().to_lowercase());
            (score >= 0.88).then_some((score, c))
        })
        .max_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, c)| c)
}

/// Skor kecocokan kotak pencarian kontak di WhatsApp (berbeda dari kotak ketik pesan).
pub fn score_search_candidate(name: &str, top: i32, win_h: i32) -> i32 {
    let lower = name.trim().to_ascii_lowercase();
    const SEARCH_HINTS: &[&str] = &[
        "search or start new chat",
        "cari atau mulai chat",
        "search input",
        "kotak pencarian",
        "pencarian",
        "search",
        "cari",
    ];
    if !SEARCH_HINTS.iter().any(|h| lower.contains(h)) {
        return -1000;
    }
    // Tolak address bar browser.
    if lower.contains("address") || lower.contains("alamat") || lower.contains("url") {
        return -1000;
    }
    // Kotak pencarian selalu berada di separuh atas jendela WhatsApp.
    if win_h > 0 && top > win_h / 2 {
        return -500;
    }
    let mut score = 200;
    if lower.contains("chat") || lower.contains("kontak") || lower.contains("contact") {
        score += 100;
    }
    score
}

fn find_whatsapp_window() -> Option<close::Win> {
    if let Some(active) = close::active_win() {
        let is_wa = detect_desktop_chat_app(&active.exe) == Some("WhatsApp")
            || (BROWSERS.contains(&active.exe.trim().to_ascii_lowercase().as_str())
                && imp::browser_address_url(active.id).and_then(|u| verify_browser_chat_url(&u))
                    == Some("WhatsApp"));
        if is_wa {
            return Some(active);
        }
    }
    let all = close::windows();
    if let Some(desktop) = all
        .iter()
        .find(|w| detect_desktop_chat_app(&w.exe) == Some("WhatsApp"))
    {
        return Some(desktop.clone());
    }
    all.into_iter().find(|w| {
        BROWSERS.contains(&w.exe.trim().to_ascii_lowercase().as_str())
            && imp::browser_address_url(w.id).and_then(|u| verify_browser_chat_url(&u))
                == Some("WhatsApp")
    })
}

fn identity_matches_contact(identity: &str, hints: &[&str]) -> bool {
    let lower = identity.to_lowercase();
    let digits: String = identity.chars().filter(|c| c.is_ascii_digit()).collect();
    for hint in hints {
        let h = hint.trim().to_lowercase();
        if h.len() >= 2 && lower.contains(&h) {
            return true;
        }
        let h_digits: String = h.chars().filter(|c| c.is_ascii_digit()).collect();
        if h_digits.len() >= 8 {
            let tail = &h_digits[h_digits.len() - 8..];
            if digits.contains(tail) {
                return true;
            }
        }
    }
    false
}

fn wait_for_whatsapp_contact_chat(
    timeout_ms: u64,
    prev_identity: Option<&str>,
    hints: &[&str],
) -> Option<ChatWindow> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
    while std::time::Instant::now() < deadline {
        let ready = find_whatsapp_window().and_then(|win| {
            let (app, identity) = identify_chat_window(&win)?;
            if app != "WhatsApp" || imp::composer_name(win.id).is_none() {
                return None;
            }
            let verified = identity_matches_contact(&identity, hints)
                || imp::chat_header_matches(win.id, hints)
                || prev_identity.is_some_and(|prev| prev != identity);
            verified.then_some(ChatWindow {
                hwnd: win.id,
                app,
                identity,
            })
        });
        if ready.is_some() {
            return ready;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    None
}

/// Buka ruang chat kontak tertentu di WhatsApp (belum mengetik/mengirim pesan).
/// Jalur 1: cocokkan alias kontak di Pengaturan → buka langsung lewat `whatsapp://send?phone=...`.
/// Jalur 2: fokus/buka WhatsApp → cari kontak otomatis lewat kotak Search UI Automation.
pub fn open_whatsapp_contact(
    recipient: &str,
    contacts: &[ContactAlias],
) -> Result<(ChatWindow, String), String> {
    let clean_name = sanitize_chat_text(recipient);
    if clean_name.is_empty() {
        return Err("Nama kontak tujuan kosong.".into());
    }
    let prev_identity = find_whatsapp_window()
        .and_then(|w| identify_chat_window(&w))
        .map(|(_, id)| id);

    // Jalur 1: alias kontak tersimpan di Pengaturan (akurasi 100%).
    if let Some(alias) = match_contact_alias(&clean_name, contacts) {
        let phone: String = alias.phone.chars().filter(|c| c.is_ascii_digit()).collect();
        if (8..=15).contains(&phone.len()) {
            let uri = format!("whatsapp://send?phone={phone}");
            system::shell_open(&uri)
                .map_err(|e| format!("Gagal membuka WhatsApp untuk {}: {e}", alias.name))?;
            let hints = [alias.name.as_str(), phone.as_str()];
            if let Some(chat) =
                wait_for_whatsapp_contact_chat(5500, prev_identity.as_deref(), &hints)
            {
                let _ = close::focus_window(chat.hwnd);
                return Ok((chat, alias.name.clone()));
            }
            return Err(format!(
                "Ruang chat {} di WhatsApp belum bisa dipastikan terbuka. Pastikan chat-nya tampil lalu coba ulangi.",
                alias.name
            ));
        }
    }

    // Jalur 2: pencarian kontak otomatis di jendela WhatsApp.
    let win = match find_whatsapp_window() {
        Some(w) => w,
        None => {
            let opened = system::find_start_app("whatsapp")
                .filter(|app| app.name.trim().eq_ignore_ascii_case("whatsapp"))
                .is_some_and(|app| system::open_start_app(&app).is_ok());
            if !opened {
                let _ = system::shell_open("whatsapp:");
            }
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            let mut found = None;
            while std::time::Instant::now() < deadline {
                if let Some(w) = find_whatsapp_window() {
                    found = Some(w);
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
            found.ok_or(
                "WhatsApp tidak terbuka. Buka WhatsApp dulu atau simpan nomor kontak di Pengaturan.",
            )?
        }
    };

    close::focus_window(win.id)?;
    std::thread::sleep(std::time::Duration::from_millis(180));
    let matched_label = imp::search_and_open_whatsapp_contact(win.id, &clean_name)?;

    // Tunggu ruang chat selesai dimuat dan verifikasi bahwa kontak tujuan benar-benar terbuka.
    let hints = [matched_label.as_str(), clean_name.as_str()];
    let chat = wait_for_whatsapp_contact_chat(3000, prev_identity.as_deref(), &hints).ok_or_else(
        || format!("Ruang chat untuk “{matched_label}” belum bisa dipastikan terbuka di WhatsApp."),
    )?;
    Ok((chat, matched_label))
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
        "type to ",
        "ketik pesan",
        "ketik ke ",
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

fn verify_target_active(
    hwnd: isize,
    expected_app: &str,
    expected_identity: &str,
) -> Result<(), String> {
    let Some(active) = close::active_win().filter(|w| w.id == hwnd) else {
        return Err("Jendela chat sudah berpindah atau ditutup, pengiriman dibatalkan.".into());
    };
    let Some((app, identity)) = identify_chat_window(&active) else {
        return Err(format!(
            "Tab atau jendela {expected_app} sudah berpindah, pengiriman dibatalkan."
        ));
    };
    if app != expected_app || identity != expected_identity {
        return Err(format!(
            "Ruang chat di {expected_app} sudah berubah sejak konfirmasi. Ulangi perintah untuk mengirim."
        ));
    }
    Ok(())
}

/// Fokuskan jendela chat target, verifikasi identitas ruang chat dan tidak ada draf tersisa,
/// ketik teks, verifikasi fokus ulang, lalu tekan Enter.
pub fn send_to_window(
    hwnd: isize,
    expected_app: &str,
    expected_identity: &str,
    text: &str,
) -> Result<(), String> {
    let clean = sanitize_chat_text(text);
    if clean.is_empty() {
        return Err("Isi pesan kosong.".into());
    }
    close::focus_window(hwnd)?;
    verify_target_active(hwnd, expected_app, expected_identity)?;
    match imp::focus_clean_composer(hwnd)? {
        ComposerReady::Ready => {}
        ComposerReady::NotFound => {
            return Err(format!(
                "Kotak ketik pesan di {expected_app} tidak ditemukan. Pastikan ruang chat sudah terbuka."
            ));
        }
        ComposerReady::HasExistingDraft => {
            return Err(format!(
                "Kotak pesan di {expected_app} sudah berisi draf teks. Kosongkan dulu supaya tidak tercampur."
            ));
        }
    }
    // Verifikasi ulang sebelum mengetik dan sebelum menekan Enter agar keystroke tidak
    // pernah jatuh ke jendela lain yang merebut fokus.
    verify_target_active(hwnd, expected_app, expected_identity)?;
    system::type_text(&clean)?;
    std::thread::sleep(std::time::Duration::from_millis(60));
    verify_target_active(hwnd, expected_app, expected_identity)?;
    if !imp::is_composer_focused(hwnd) {
        return Err("Fokus berpindah dari kotak pesan sebelum dikirim.".into());
    }
    system::press_enter()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ComposerReady {
    Ready,
    NotFound,
    HasExistingDraft,
}

#[cfg(windows)]
mod imp {
    use super::{
        identity_matches_contact, score_input_candidate, score_search_candidate, system,
        ComposerReady, COMPOSER_MIN_SCORE,
    };
    use strsim::jaro_winkler;
    use windows::core::Interface;
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern,
        IUIAutomationSelectionItemPattern, IUIAutomationTextPattern, IUIAutomationValuePattern,
        TreeScope_Descendants, UIA_ButtonControlTypeId, UIA_DocumentControlTypeId,
        UIA_EditControlTypeId, UIA_InvokePatternId, UIA_ListItemControlTypeId,
        UIA_SelectionItemPatternId, UIA_TextPatternId, UIA_ValuePatternId,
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

    fn element_value(el: &IUIAutomationElement) -> Option<String> {
        // SAFETY: membaca `ValuePattern` bila kontrol mendukungnya.
        unsafe {
            let pat = el.GetCurrentPattern(UIA_ValuePatternId).ok()?;
            let val: IUIAutomationValuePattern = pat.cast().ok()?;
            val.CurrentValue().ok().map(|s| s.to_string())
        }
    }

    fn element_text(el: &IUIAutomationElement) -> Option<String> {
        if let Some(val) = element_value(el) {
            return Some(val);
        }
        // Fallback ke `TextPattern` untuk kotak ketik contenteditable (Discord / WhatsApp Web).
        // SAFETY: panggilan COM baca-saja untuk mengambil maksimal 64 karakter pertama.
        unsafe {
            let pat = el.GetCurrentPattern(UIA_TextPatternId).ok()?;
            let txt: IUIAutomationTextPattern = pat.cast().ok()?;
            let range = txt.DocumentRange().ok()?;
            range.GetText(64).ok().map(|s| s.to_string())
        }
    }

    fn has_existing_draft(el: &IUIAutomationElement, placeholder_name: &str) -> bool {
        let Some(val) = element_text(el) else {
            return false;
        };
        let is_blank = |c: char| c.is_whitespace() || matches!(c, '\u{200b}' | '\u{feff}');
        let v = val.trim_matches(is_blank);
        !v.is_empty() && !v.eq_ignore_ascii_case(placeholder_name.trim())
    }

    /// Baca URL address bar browser lewat UI Automation (tidak dapat dipalsukan judul tab).
    pub fn browser_address_url(hwnd: isize) -> Option<String> {
        let raw_hwnd = HWND(hwnd as *mut _);
        // SAFETY: membaca kontrol address bar browser melalui UI Automation.
        unsafe {
            let mut win_rect = RECT::default();
            GetWindowRect(raw_hwnd, &mut win_rect).ok()?;
            let win_h = win_rect.bottom - win_rect.top;
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let uia: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
            let root = uia.ElementFromHandle(raw_hwnd).ok()?;
            let cond = uia.CreateTrueCondition().ok()?;
            let all = root.FindAll(TreeScope_Descendants, &cond).ok()?;
            let count = all.Length().unwrap_or(0);
            for i in 0..count {
                let Ok(el) = all.GetElement(i) else {
                    continue;
                };
                if el.CurrentControlType().ok() != Some(UIA_EditControlTypeId) {
                    continue;
                }
                let Ok(r) = el.CurrentBoundingRectangle() else {
                    continue;
                };
                // Address bar selalu berada di bagian atas jendela browser.
                if win_h > 0 && (r.top - win_rect.top) > win_h / 3 {
                    continue;
                }
                let name = el
                    .CurrentName()
                    .map(|s| s.to_string())
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let is_addr = name.contains("address")
                    || name.contains("alamat")
                    || name.contains("search with")
                    || name.contains("url");
                if let Some(url) = is_addr
                    .then(|| element_value(&el))
                    .flatten()
                    .filter(|u| !u.trim().is_empty())
                {
                    return Some(url);
                }
            }
            None
        }
    }

    fn find_best_composer(
        uia: &IUIAutomation,
        raw_hwnd: HWND,
        win_rect: RECT,
    ) -> Result<Option<(String, IUIAutomationElement)>, String> {
        // SAFETY: traversing elemen UIA jendela target secara baca-saja.
        unsafe {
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
            let mut best: Option<(i32, String, IUIAutomationElement)> = None;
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
                let name = el.CurrentName().map(|s| s.to_string()).unwrap_or_default();
                let rel_bottom = r.bottom - win_rect.top;
                let score = score_input_candidate(&name, is_edit, rel_bottom, win_h);
                let better = match &best {
                    Some((b, _, _)) => score > *b,
                    None => true,
                };
                if score >= COMPOSER_MIN_SCORE && better {
                    best = Some((score, name, el));
                }
            }
            Ok(best.map(|(_, name, el)| (name, el)))
        }
    }

    /// Ambil label kotak ketik pesan aktif untuk mengidentifikasi ruang chat saat konfirmasi.
    pub fn composer_name(hwnd: isize) -> Option<String> {
        let raw_hwnd = HWND(hwnd as *mut _);
        // SAFETY: baca-saja via UI Automation.
        unsafe {
            let mut win_rect = RECT::default();
            GetWindowRect(raw_hwnd, &mut win_rect).ok()?;
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let uia: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).ok()?;
            find_best_composer(&uia, raw_hwnd, win_rect)
                .ok()
                .flatten()
                .map(|(name, _)| name)
        }
    }

    /// Cek apakah fokus keyboard saat ini berada pada kotak ketik pesan di dalam `hwnd`.
    pub fn is_composer_focused(hwnd: isize) -> bool {
        let raw_hwnd = HWND(hwnd as *mut _);
        // SAFETY: baca-saja pada elemen fokus saat ini.
        unsafe {
            let mut win_rect = RECT::default();
            if GetWindowRect(raw_hwnd, &mut win_rect).is_err() {
                return false;
            }
            let mut target_pid: u32 = 0;
            GetWindowThreadProcessId(raw_hwnd, Some(&mut target_pid));
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let Ok(uia): windows::core::Result<IUIAutomation> =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
            else {
                return false;
            };
            let Ok(focused) = uia.GetFocusedElement() else {
                return false;
            };
            let same_pid = focused
                .CurrentProcessId()
                .ok()
                .is_some_and(|p| p as u32 == target_pid);
            let Some(is_edit) = is_editable_control(&focused) else {
                return false;
            };
            let Ok(r) = focused.CurrentBoundingRectangle() else {
                return false;
            };
            let name = focused
                .CurrentName()
                .map(|s| s.to_string())
                .unwrap_or_default();
            let rel_bottom = r.bottom - win_rect.top;
            let win_h = win_rect.bottom - win_rect.top;
            same_pid
                && rect_inside(r, win_rect)
                && score_input_candidate(&name, is_edit, rel_bottom, win_h) >= COMPOSER_MIN_SCORE
        }
    }

    /// Pastikan fokus keyboard berada di kotak ketik pesan yang kosong dalam `hwnd`.
    pub fn focus_clean_composer(hwnd: isize) -> Result<ComposerReady, String> {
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

            // 1. Jalur cepat: hanya terima elemen fokus jika skornya memenuhi ambang kotak pesan.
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
                        && score_input_candidate(&name, is_edit, rel_bottom, win_h)
                            >= COMPOSER_MIN_SCORE
                    {
                        if has_existing_draft(&focused, &name) {
                            return Ok(ComposerReady::HasExistingDraft);
                        }
                        return Ok(ComposerReady::Ready);
                    }
                }
            }

            // 2. Cari kotak ketik pesan di dalam jendela chat, cek draf, lalu fokuskan.
            let Some((name, target)) = find_best_composer(&uia, raw_hwnd, win_rect)? else {
                return Ok(ComposerReady::NotFound);
            };
            if has_existing_draft(&target, &name) {
                return Ok(ComposerReady::HasExistingDraft);
            }
            target
                .SetFocus()
                .map_err(|e| format!("Gagal memfokuskan kotak pesan: {e}"))?;
            std::thread::sleep(std::time::Duration::from_millis(60));
            Ok(ComposerReady::Ready)
        }
    }

    fn clear_focused_input() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
        };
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
        // Ctrl+A lalu Backspace untuk mengosongkan kotak pencarian.
        let inputs = [
            key(0x11, 0),
            key(0x41, 0),
            key(0x41, KEYEVENTF_KEYUP),
            key(0x11, KEYEVENTF_KEYUP),
            key(0x08, 0),
            key(0x08, KEYEVENTF_KEYUP),
        ];
        // SAFETY: `inputs` valid sepanjang pemanggilan `SendInput`.
        unsafe {
            let _ = SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            );
        }
    }

    fn activate_uia_item(el: &IUIAutomationElement) -> bool {
        // SAFETY: memanggil pola UIA standar (Invoke / SelectionItem) atau fokus + Enter.
        unsafe {
            let invoked = el
                .GetCurrentPattern(UIA_InvokePatternId)
                .ok()
                .and_then(|p| p.cast::<IUIAutomationInvokePattern>().ok())
                .is_some_and(|inv| inv.Invoke().is_ok());
            if invoked {
                return true;
            }
            let selected = el
                .GetCurrentPattern(UIA_SelectionItemPatternId)
                .ok()
                .and_then(|p| p.cast::<IUIAutomationSelectionItemPattern>().ok())
                .is_some_and(|sel| sel.Select().is_ok());
            if selected {
                return true;
            }
            if el.SetFocus().is_ok() {
                std::thread::sleep(std::time::Duration::from_millis(60));
                return system::press_enter().is_ok();
            }
            false
        }
    }

    /// Cari kontak `query` lewat kotak pencarian WhatsApp lalu buka ruang chat-nya.
    pub fn search_and_open_whatsapp_contact(hwnd: isize, query: &str) -> Result<String, String> {
        let raw_hwnd = HWND(hwnd as *mut _);
        // SAFETY: traversing elemen UI Automation pada jendela WhatsApp yang sudah aktif.
        unsafe {
            let mut win_rect = RECT::default();
            GetWindowRect(raw_hwnd, &mut win_rect)
                .map_err(|_| "Gagal membaca posisi jendela WhatsApp.".to_string())?;
            let win_h = win_rect.bottom - win_rect.top;

            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
                .map_err(|e| format!("UI Automation tidak tersedia: {e}"))?;
            let root = uia
                .ElementFromHandle(raw_hwnd)
                .map_err(|e| format!("Gagal membaca jendela WhatsApp: {e}"))?;
            let cond = uia
                .CreateTrueCondition()
                .map_err(|e| format!("UI Automation: {e}"))?;
            let all = root
                .FindAll(TreeScope_Descendants, &cond)
                .map_err(|e| format!("Gagal memindai kotak pencarian WhatsApp: {e}"))?;

            // 1. Cari kotak Search / Cari di bagian atas WhatsApp.
            let mut best_search: Option<(i32, RECT, IUIAutomationElement)> = None;
            let count = all.Length().unwrap_or(0);
            for i in 0..count {
                let Ok(el) = all.GetElement(i) else {
                    continue;
                };
                if is_editable_control(&el).is_none() {
                    continue;
                }
                let Ok(r) = el.CurrentBoundingRectangle() else {
                    continue;
                };
                if !rect_inside(r, win_rect) {
                    continue;
                }
                let name = el.CurrentName().map(|s| s.to_string()).unwrap_or_default();
                let score = score_search_candidate(&name, r.top - win_rect.top, win_h);
                let better = match &best_search {
                    Some((b, _, _)) => score > *b,
                    None => true,
                };
                if score > 0 && better {
                    best_search = Some((score, r, el));
                }
            }
            let Some((_, search_rect, search_el)) = best_search else {
                return Err(
                    "Kotak pencarian kontak di WhatsApp tidak ditemukan. Tambahkan nomor kontak di Pengaturan agar lebih akurat."
                        .into(),
                );
            };

            search_el
                .SetFocus()
                .map_err(|e| format!("Gagal memfokuskan pencarian WhatsApp: {e}"))?;
            std::thread::sleep(std::time::Duration::from_millis(80));
            clear_focused_input();
            std::thread::sleep(std::time::Duration::from_millis(50));
            system::type_text(query)?;
            std::thread::sleep(std::time::Duration::from_millis(650));

            // 2. Cari hasil kontak yang cocok tepat di bawah kotak pencarian.
            let results = root
                .FindAll(TreeScope_Descendants, &cond)
                .map_err(|e| format!("Gagal membaca hasil pencarian WhatsApp: {e}"))?;
            let needle = query.trim().to_lowercase();
            let mut best_contact: Option<(f64, String, IUIAutomationElement)> = None;
            let rcount = results.Length().unwrap_or(0);
            for i in 0..rcount {
                let Ok(el) = results.GetElement(i) else {
                    continue;
                };
                let Ok(ct) = el.CurrentControlType() else {
                    continue;
                };
                if ct != UIA_ListItemControlTypeId && ct != UIA_ButtonControlTypeId {
                    continue;
                }
                let Ok(r) = el.CurrentBoundingRectangle() else {
                    continue;
                };
                if r.top < search_rect.bottom - 4 || r.bottom <= r.top || !rect_inside(r, win_rect)
                {
                    continue;
                }
                let label = el.CurrentName().map(|s| s.to_string()).unwrap_or_default();
                let trimmed = label.trim();
                if trimmed.is_empty() {
                    continue;
                }
                // Ambil baris/segmen pertama sebagai nama kontak (hilangkan cuplikan pesan/jam).
                let first_line = trimmed
                    .lines()
                    .next()
                    .unwrap_or(trimmed)
                    .split(',')
                    .next()
                    .unwrap_or(trimmed)
                    .trim();
                let lower = first_line.to_lowercase();
                let score = if lower == needle {
                    1.0
                } else if lower.starts_with(&needle) {
                    0.96
                } else if lower.contains(&needle) {
                    0.90
                } else {
                    jaro_winkler(&needle, &lower)
                };
                let better = match &best_contact {
                    Some((b, _, _)) => score > *b,
                    None => true,
                };
                if score >= 0.82 && better {
                    best_contact = Some((score, first_line.to_string(), el));
                }
            }

            let Some((_, matched_name, contact_el)) = best_contact else {
                return Err(format!(
                    "Kontak “{query}” tidak ditemukan di WhatsApp. Tambahkan nomornya di Pengaturan agar selalu tepat."
                ));
            };
            if !activate_uia_item(&contact_el) {
                return Err(format!(
                    "Gagal membuka ruang chat “{matched_name}” di WhatsApp."
                ));
            }
            std::thread::sleep(std::time::Duration::from_millis(300));
            Ok(matched_name)
        }
    }

    /// Cek apakah header ruang chat (panel kanan atas WhatsApp) memuat nama/nomor kontak target.
    pub fn chat_header_matches(hwnd: isize, hints: &[&str]) -> bool {
        let raw_hwnd = HWND(hwnd as *mut _);
        // SAFETY: baca-saja elemen header ruang chat melalui UI Automation.
        unsafe {
            let mut win_rect = RECT::default();
            if GetWindowRect(raw_hwnd, &mut win_rect).is_err() {
                return false;
            }
            let win_w = win_rect.right - win_rect.left;
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let Ok(uia): windows::core::Result<IUIAutomation> =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
            else {
                return false;
            };
            let Ok(root) = uia.ElementFromHandle(raw_hwnd) else {
                return false;
            };
            let Ok(cond) = uia.CreateTrueCondition() else {
                return false;
            };
            let Ok(all) = root.FindAll(TreeScope_Descendants, &cond) else {
                return false;
            };
            let count = all.Length().unwrap_or(0);
            for i in 0..count {
                let Ok(el) = all.GetElement(i) else {
                    continue;
                };
                let Ok(r) = el.CurrentBoundingRectangle() else {
                    continue;
                };
                // Header kontak berada di area atas panel ruang chat (kanan daftar chat).
                if r.top < win_rect.top
                    || (r.top - win_rect.top) > 160
                    || (win_w > 400 && (r.left - win_rect.left) < win_w / 4)
                {
                    continue;
                }
                let name = el.CurrentName().map(|s| s.to_string()).unwrap_or_default();
                if !name.trim().is_empty() && identity_matches_contact(&name, hints) {
                    return true;
                }
            }
            false
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::ComposerReady;

    pub fn browser_address_url(_hwnd: isize) -> Option<String> {
        None
    }

    pub fn composer_name(_hwnd: isize) -> Option<String> {
        None
    }

    pub fn is_composer_focused(_hwnd: isize) -> bool {
        true
    }

    pub fn focus_clean_composer(_hwnd: isize) -> Result<ComposerReady, String> {
        Ok(ComposerReady::Ready)
    }

    pub fn search_and_open_whatsapp_contact(_hwnd: isize, query: &str) -> Result<String, String> {
        Ok(query.to_string())
    }

    pub fn chat_header_matches(_hwnd: isize, _hints: &[&str]) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_desktop_chat_apps_and_verifies_browser_urls() {
        assert_eq!(detect_desktop_chat_app("whatsapp.exe"), Some("WhatsApp"));
        assert_eq!(detect_desktop_chat_app("discord.exe"), Some("Discord"));
        assert_eq!(detect_desktop_chat_app("chrome.exe"), None);
        assert_eq!(detect_desktop_chat_app("notepad.exe"), None);

        assert_eq!(
            verify_browser_chat_url("https://web.whatsapp.com/"),
            Some("WhatsApp")
        );
        assert_eq!(
            verify_browser_chat_url("web.whatsapp.com"),
            Some("WhatsApp")
        );
        assert_eq!(
            verify_browser_chat_url("https://discord.com/channels/123/456"),
            Some("Discord")
        );
        assert_eq!(
            verify_browser_chat_url("https://ptb.discord.com/channels/@me"),
            Some("Discord")
        );
        // Situs palsu yang hanya meniru kata "whatsapp"/"discord" di path/subdomain ditolak.
        assert_eq!(
            verify_browser_chat_url("https://evil.example/whatsapp"),
            None
        );
        assert_eq!(
            verify_browser_chat_url("https://whatsapp.com.evil.test/"),
            None
        );
    }

    #[test]
    fn normalizes_unread_badge_prefix_from_chat_title() {
        assert_eq!(
            normalize_chat_title("(12) WhatsApp - Google Chrome"),
            "WhatsApp - Google Chrome"
        );
        assert_eq!(
            normalize_chat_title("#general | Server - Discord"),
            "#general | Server - Discord"
        );
    }

    #[test]
    fn scores_composer_above_search_bars() {
        let search = score_input_candidate("Search or start new chat", true, 120, 800);
        let nickname = score_input_candidate("Nickname", true, 500, 800);
        let composer = score_input_candidate("Type a message", true, 760, 800);
        let wa_type_to = score_input_candidate("Type to Budi", false, 760, 800);
        let discord_msg = score_input_candidate("Message #search-help", false, 770, 800);
        let address = score_input_candidate("Address and search bar", true, 50, 800);
        assert!(search < 0);
        assert!(address < 0);
        assert!(nickname < COMPOSER_MIN_SCORE);
        assert!(composer >= COMPOSER_MIN_SCORE);
        assert!(wa_type_to >= COMPOSER_MIN_SCORE);
        assert!(discord_msg >= COMPOSER_MIN_SCORE);
    }

    #[test]
    fn sanitizes_newlines_into_single_line() {
        assert_eq!(
            sanitize_chat_text("  halo\nbentar lagi\r\nsampai  "),
            "halo bentar lagi sampai"
        );
    }

    #[test]
    fn matches_saved_contact_aliases_and_scores_search_box() {
        let contacts = vec![
            ContactAlias {
                name: "Budi".into(),
                phone: "6281234567890".into(),
            },
            ContactAlias {
                name: "Mama".into(),
                phone: "6285712345678".into(),
            },
        ];
        assert_eq!(
            match_contact_alias("budi", &contacts).map(|c| c.phone.as_str()),
            Some("6281234567890")
        );
        assert_eq!(
            match_contact_alias("Budy", &contacts).map(|c| c.name.as_str()),
            Some("Budi")
        );
        assert!(match_contact_alias("Andi", &contacts).is_none());

        assert!(score_search_candidate("Search or start new chat", 90, 800) > 0);
        assert!(score_search_candidate("Cari atau mulai chat baru", 90, 800) > 0);
        assert!(score_search_candidate("Address and search bar", 50, 800) < 0);
        assert!(score_search_candidate("Type a message", 740, 800) < 0);
    }
}
