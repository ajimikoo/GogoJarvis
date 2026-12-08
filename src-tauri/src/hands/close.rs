//! "Tutup YouTube", "tutup Spotify": tutup jendela yang judulnya cocok, atau semua
//! jendela aplikasi yang nama prosesnya cocok. Untuk browser yang tab aktifnya
//! cocok, hanya tab itu yang ditutup (Ctrl+W), bukan seluruh jendela.
//!
//! Pencarian jendela yang sama dipakai untuk "minimize Chrome" dan "maximize Word".

use super::intent::WindowSlot;

#[derive(Debug, Clone)]
pub struct Win {
    pub id: isize,
    pub title: String,
    /// Nama file proses tanpa folder, huruf kecil, mis. "chrome.exe".
    pub exe: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl WorkRect {
    pub fn width(self) -> i32 {
        (self.right - self.left).max(0)
    }

    pub fn height(self) -> i32 {
        (self.bottom - self.top).max(0)
    }
}

pub fn slot_rect(work: WorkRect, slot: WindowSlot) -> WorkRect {
    let w = work.width();
    let h = work.height();
    match slot {
        WindowSlot::Left => WorkRect {
            left: work.left,
            top: work.top,
            right: work.left + w / 2,
            bottom: work.bottom,
        },
        WindowSlot::Right => WorkRect {
            left: work.left + w / 2,
            top: work.top,
            right: work.right,
            bottom: work.bottom,
        },
        WindowSlot::Center => {
            let cw = ((w * 7) / 10).max(480.min(w));
            let ch = ((h * 85) / 100).max(360.min(h));
            let left = work.left + (w - cw) / 2;
            let top = work.top + (h - ch) / 2;
            WorkRect {
                left,
                top,
                right: left + cw,
                bottom: top + ch,
            }
        }
        WindowSlot::OtherMonitor => work,
    }
}

pub fn rect_matches_slot(actual: WorkRect, expected: WorkRect) -> bool {
    const TOL: i32 = 24;
    (actual.left - expected.left).abs() <= TOL
        && (actual.top - expected.top).abs() <= TOL
        && (actual.width() - expected.width()).abs() <= TOL * 2
        && (actual.height() - expected.height()).abs() <= TOL * 2
}

#[derive(Debug, PartialEq)]
pub enum Plan {
    /// Tab aktif di browser: fokuskan jendela lalu Ctrl+W.
    Tab(isize),
    /// Tutup jendela-jendela ini (WM_CLOSE).
    Windows(Vec<isize>),
}

const BROWSERS: &[&str] = &[
    "chrome.exe",
    "msedge.exe",
    "firefox.exe",
    "brave.exe",
    "opera.exe",
    "vivaldi.exe",
];

/// Nama yang sering diucapkan → nama proses.
/// Singkatan yang sering diucapkan → nama lengkap yang dicari di judul/proses.
const SHORT_NAMES: &[(&str, &str)] = &[
    ("wa", "whatsapp"),
    ("yt", "youtube"),
    ("ig", "instagram"),
    ("fb", "facebook"),
];

const PROCESS_ALIASES: &[(&str, &str)] = &[
    ("google chrome", "chrome.exe"),
    ("edge", "msedge.exe"),
    ("microsoft edge", "msedge.exe"),
    ("word", "winword.exe"),
    ("microsoft word", "winword.exe"),
    ("excel", "excel.exe"),
    ("powerpoint", "powerpnt.exe"),
    ("file explorer", "explorer.exe"),
    ("vs code", "code.exe"),
    ("visual studio code", "code.exe"),
    ("vscode", "code.exe"),
    ("kalkulator", "calculatorapp.exe"),
    ("calculator", "calculatorapp.exe"),
    ("notepad", "notepad.exe"),
];

fn squash(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Rencanakan apa yang ditutup untuk `target` (sudah huruf kecil). `None` kalau tidak ada.
pub fn plan(target: &str, windows: &[Win]) -> Option<(Plan, String)> {
    let target = SHORT_NAMES
        .iter()
        .find(|(short, _)| *short == target)
        .map_or(target, |(_, full)| *full);
    let t = squash(target);
    if t.is_empty() {
        return None;
    }
    // 1. Nama proses persis ("word" → winword.exe, "spotify" → spotify.exe). Dicek sebelum
    //    judul, supaya "tutup word" tidak menutup tab "WordPress" di browser.
    let alias = PROCESS_ALIASES
        .iter()
        .find(|(name, _)| squash(name) == t)
        .map(|(_, exe)| *exe);
    let exact: Vec<isize> = windows
        .iter()
        .filter(|w| alias == Some(w.exe.as_str()) || squash(w.exe.trim_end_matches(".exe")) == t)
        .map(|w| w.id)
        .collect();
    if !exact.is_empty() {
        return Some((Plan::Windows(exact), title_case(target)));
    }
    // 2. Judul jendela memuat nama yang diucapkan ("YouTube - Google Chrome"). Nama yang
    //    terlalu pendek ("x", "wa") cocok dengan hampir semua judul, jadi tidak dipakai.
    if let Some(w) = windows
        .iter()
        .find(|w| t.chars().count() >= 3 && squash(&w.title).contains(&t))
    {
        let label = w.title.split(" - ").next().unwrap_or(&w.title).trim();
        let label = if label.is_empty() { target } else { label };
        let plan = if BROWSERS.contains(&w.exe.as_str()) && !is_browser_name(&t) {
            Plan::Tab(w.id)
        } else {
            Plan::Windows(vec![w.id])
        };
        return Some((plan, label.to_string()));
    }
    // 3. Nama proses yang diawali nama itu ("spot" → spotify.exe).
    let ids: Vec<isize> = windows
        .iter()
        .filter(|w| {
            let stem = squash(w.exe.trim_end_matches(".exe"));
            alias == Some(w.exe.as_str()) || stem == t || (t.len() >= 4 && stem.starts_with(&t))
        })
        .map(|w| w.id)
        .collect();
    (!ids.is_empty()).then(|| (Plan::Windows(ids), title_case(target)))
}

fn is_browser_name(t: &str) -> bool {
    [
        "chrome",
        "googlechrome",
        "edge",
        "msedge",
        "firefox",
        "brave",
        "opera",
        "vivaldi",
        "browser",
    ]
    .contains(&t)
}

fn title_case(s: &str) -> String {
    s.split_whitespace()
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Jendela yang sedang aktif: (judul, nama program), kecuali Jarvis sendiri.
pub fn active_window() -> Option<(String, String)> {
    imp::active_win().map(|w| (w.title, w.exe))
}

/// Informasi lengkap jendela yang sedang aktif (termasuk HWND), kecuali Jarvis sendiri.
pub fn active_win() -> Option<Win> {
    imp::active_win()
}

/// Fokuskan jendela tertentu ke depan bila masih terbuka.
pub fn focus_window(id: isize) -> Result<(), String> {
    imp::focus_window(id)
}

/// Fokuskan jendela utama milik proses `exe_name` (mis. `"chrome.exe"`) bila sudah terbuka.
/// Mengembalikan `true` kalau jendela yang ada berhasil dibawa ke depan tanpa meluncurkan ulang.
pub fn focus_process(exe_name: &str) -> bool {
    let wins = imp::top_windows();
    let Some(win) = wins.iter().find(|w| w.exe.eq_ignore_ascii_case(exe_name)) else {
        return false;
    };
    imp::focus_window(win.id).is_ok()
}

/// Jalankan: cari jendela, lalu tutup. Mengembalikan nama yang ditutup.
/// Jendela utama yang terlihat (dipakai juga untuk menyetir aplikasi Spotify).
pub fn windows() -> Vec<Win> {
    imp::top_windows()
}

pub fn close(target: &str) -> Result<String, String> {
    let wins = imp::top_windows();
    let Some((plan, label)) = plan(target, &wins) else {
        return Err(format!(
            "Tidak ada jendela “{target}” yang terbuka. Kalau itu tab browser, pastikan tab-nya sedang aktif."
        ));
    };
    match plan {
        Plan::Tab(id) => imp::close_tab(id)?,
        Plan::Windows(ids) => ids.into_iter().for_each(imp::close_window),
    }
    Ok(label)
}

fn resolve_target_windows(target: Option<&str>) -> Result<(Vec<isize>, String), String> {
    match target {
        None => {
            let id = imp::foreground().ok_or("Tidak ada jendela aplikasi yang aktif.")?;
            let title = imp::top_windows()
                .into_iter()
                .find(|w| w.id == id)
                .map(|w| w.title)
                .unwrap_or_default();
            let label = title.split(" - ").next().unwrap_or("").trim();
            let label = if label.is_empty() {
                "jendela ini"
            } else {
                label
            };
            Ok((vec![id], label.to_string()))
        }
        Some(target) => {
            let wins = imp::top_windows();
            let Some((plan, label)) = plan(target, &wins) else {
                return Err(format!("Tidak ada jendela “{target}” yang terbuka."));
            };
            let ids = match plan {
                Plan::Tab(id) => vec![id],
                Plan::Windows(ids) => ids,
            };
            Ok((ids, label))
        }
    }
}

/// Kecilkan (`maximize = false`) atau besarkan jendela. `None` = jendela yang sedang
/// aktif. Mengembalikan nama jendela yang diubah.
pub fn resize(target: Option<&str>, maximize: bool) -> Result<String, String> {
    let (ids, label) = resolve_target_windows(target)?;
    if maximize {
        // Satu jendela saja yang dibawa ke depan dan dibesarkan.
        imp::maximize(ids[0])?;
    } else {
        ids.into_iter().for_each(imp::minimize);
    }
    Ok(label)
}

/// Atur posisi jendela ke kiri, kanan, tengah, atau layar lain.
pub fn arrange(target: Option<&str>, slot: WindowSlot) -> Result<String, String> {
    let (ids, label) = resolve_target_windows(target)?;
    imp::arrange(ids[0], slot)?;
    Ok(label)
}

#[cfg(windows)]
mod imp {
    use super::Win;
    use windows_sys::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{keybd_event, KEYEVENTF_KEYUP};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetWindow, GetWindowTextLengthW, GetWindowTextW,
        GetWindowThreadProcessId, IsIconic, IsWindowVisible, PostMessageW, SetForegroundWindow,
        ShowWindow, ShowWindowAsync, GW_OWNER, SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, WM_CLOSE,
    };

    unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let out = &mut *(lparam as *mut Vec<Win>);
        // Hanya jendela utama yang terlihat dan punya judul.
        if IsWindowVisible(hwnd) == 0 || !GetWindow(hwnd, GW_OWNER).is_null() {
            return 1;
        }
        // Desktop dan taskbar milik explorer.exe: WM_CLOSE ke "Program Manager" membuka
        // dialog Shut Down Windows, jadi jangan pernah ikut ditutup.
        let mut class = [0u16; 64];
        let n = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
        let class = String::from_utf16_lossy(&class[..n.max(0) as usize]);
        if matches!(
            class.as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        ) {
            return 1;
        }
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return 1;
        }
        let mut buf = vec![0u16; len as usize + 1];
        let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        let title = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == std::process::id() {
            return 1;
        }
        out.push(Win {
            id: hwnd as isize,
            title,
            exe: exe_name(pid),
        });
        1
    }

    fn exe_name(pid: u32) -> String {
        // SAFETY: handle proses hanya untuk membaca nama file, lalu ditutup.
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return String::new();
            }
            let mut buf = [0u16; 520];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len);
            CloseHandle(h);
            if ok == 0 {
                return String::new();
            }
            let path = String::from_utf16_lossy(&buf[..len as usize]);
            path.rsplit('\\').next().unwrap_or("").to_lowercase()
        }
    }

    pub fn top_windows() -> Vec<Win> {
        let mut out: Vec<Win> = Vec::new();
        // SAFETY: `collect` hanya menulis ke `out` selama EnumWindows berjalan.
        unsafe {
            EnumWindows(Some(collect), &mut out as *mut Vec<Win> as LPARAM);
        }
        out
    }

    pub fn close_window(id: isize) {
        // SAFETY: WM_CLOSE meminta jendela menutup diri dengan sopan (bisa tanya "simpan?").
        unsafe {
            PostMessageW(id as HWND, WM_CLOSE, 0, 0);
        }
    }

    pub fn close_tab(id: isize) -> Result<(), String> {
        let hwnd = id as HWND;
        // SAFETY: memfokuskan jendela lalu mengetik Ctrl+W. Menekan Alt dulu membuat Windows
        // mengizinkan proses latar belakang memindahkan fokus.
        unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }
            keybd_event(0x12, 0, 0, 0);
            let focused = SetForegroundWindow(hwnd);
            keybd_event(0x12, 0, KEYEVENTF_KEYUP, 0);
            if focused == 0 {
                return Err("Jendela browser tidak bisa difokuskan untuk menutup tab.".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(150));
            keybd_event(0x11, 0, 0, 0);
            keybd_event(0x57, 0, 0, 0);
            keybd_event(0x57, 0, KEYEVENTF_KEYUP, 0);
            keybd_event(0x11, 0, KEYEVENTF_KEYUP, 0);
        }
        Ok(())
    }

    pub fn minimize(id: isize) {
        // SAFETY: versi async tidak ikut menggantung kalau aplikasinya sedang hang.
        unsafe {
            ShowWindowAsync(id as HWND, SW_MINIMIZE);
        }
    }

    pub fn maximize(id: isize) -> Result<(), String> {
        let hwnd = id as HWND;
        // SAFETY: sama seperti close_tab, Alt membuat Windows mengizinkan pindah fokus.
        unsafe {
            ShowWindowAsync(hwnd, SW_MAXIMIZE);
            keybd_event(0x12, 0, 0, 0);
            SetForegroundWindow(hwnd);
            keybd_event(0x12, 0, KEYEVENTF_KEYUP, 0);
        }
        Ok(())
    }

    pub fn arrange(id: isize, slot: super::WindowSlot) -> Result<(), String> {
        use super::{slot_rect, WorkRect};
        use windows_sys::Win32::Foundation::RECT;
        use windows_sys::Win32::Graphics::Gdi::{
            EnumDisplayMonitors, GetMonitorInfoW, MonitorFromWindow, HDC, HMONITOR, MONITORINFO,
            MONITOR_DEFAULTTONEAREST,
        };
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetWindowRect, IsZoomed, SetWindowPos, SWP_NOACTIVATE, SWP_NOZORDER,
        };

        unsafe extern "system" fn collect_monitors(
            mon: HMONITOR,
            _hdc: HDC,
            _rc: *mut RECT,
            lparam: LPARAM,
        ) -> BOOL {
            let out = &mut *(lparam as *mut Vec<(isize, WorkRect)>);
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..std::mem::zeroed()
            };
            if GetMonitorInfoW(mon, &mut mi) != 0 {
                let r = mi.rcWork;
                out.push((
                    mon as isize,
                    WorkRect {
                        left: r.left,
                        top: r.top,
                        right: r.right,
                        bottom: r.bottom,
                    },
                ));
            }
            1
        }

        let hwnd = id as HWND;
        // SAFETY: handle jendela valid; koordinat diperoleh dari MonitorFromWindow/EnumDisplayMonitors.
        unsafe {
            let cur_mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
            let mut mons: Vec<(isize, WorkRect)> = Vec::new();
            EnumDisplayMonitors(
                std::ptr::null_mut(),
                std::ptr::null(),
                Some(collect_monitors),
                &mut mons as *mut Vec<(isize, WorkRect)> as LPARAM,
            );
            let cur_work = mons
                .iter()
                .find(|(m, _)| *m == cur_mon as isize)
                .map(|(_, w)| *w)
                .ok_or_else(|| crate::i18n::tr("window_arrange_failed"))?;
            let dst_rect = if slot == super::WindowSlot::OtherMonitor {
                if mons.len() < 2 {
                    return Err(crate::i18n::tr("window_single_monitor"));
                }
                let idx = mons
                    .iter()
                    .position(|(m, _)| *m == cur_mon as isize)
                    .unwrap_or(0);
                let (_, other_work) = mons[(idx + 1) % mons.len()];
                let mut cur_win: RECT = std::mem::zeroed();
                if GetWindowRect(hwnd, &mut cur_win) != 0 && IsZoomed(hwnd) == 0 {
                    let cw = (cur_win.right - cur_win.left)
                        .min(other_work.width())
                        .max(320.min(other_work.width()));
                    let ch = (cur_win.bottom - cur_win.top)
                        .min(other_work.height())
                        .max(240.min(other_work.height()));
                    let left = other_work.left + (other_work.width() - cw) / 2;
                    let top = other_work.top + (other_work.height() - ch) / 2;
                    WorkRect {
                        left,
                        top,
                        right: left + cw,
                        bottom: top + ch,
                    }
                } else {
                    other_work
                }
            } else {
                slot_rect(cur_work, slot)
            };

            if IsIconic(hwnd) != 0 || IsZoomed(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
            }
            let ok = SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                dst_rect.left,
                dst_rect.top,
                dst_rect.width(),
                dst_rect.height(),
                SWP_NOZORDER | SWP_NOACTIVATE,
            );
            if ok == 0 {
                return Err(crate::i18n::tr("window_arrange_failed"));
            }
            let mut after: RECT = std::mem::zeroed();
            if GetWindowRect(hwnd, &mut after) == 0 {
                return Err(crate::i18n::tr("window_arrange_failed"));
            }
            let placed = WorkRect {
                left: after.left,
                top: after.top,
                right: after.right,
                bottom: after.bottom,
            };
            if !super::rect_matches_slot(placed, dst_rect) {
                return Err(crate::i18n::tr("window_arrange_failed"));
            }
        }
        Ok(())
    }

    /// Jendela utama di depan, kecuali milik Jarvis sendiri.
    pub fn foreground() -> Option<isize> {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetAncestor, GetForegroundWindow, GA_ROOTOWNER,
        };
        // SAFETY: hanya membaca jendela di depan dan pemiliknya.
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_null() {
                return None;
            }
            // Dialog (jendela milik aplikasi lain) diarahkan ke jendela utamanya.
            let root = GetAncestor(hwnd, GA_ROOTOWNER);
            let id = if root.is_null() { hwnd } else { root } as isize;
            top_windows().iter().any(|w| w.id == id).then_some(id)
        }
    }

    /// Fokuskan jendela target dan pastikan benar-benar menjadi jendela foreground.
    pub fn focus_window(id: isize) -> Result<(), String> {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetAncestor, GetForegroundWindow, IsWindow, GA_ROOT, GA_ROOTOWNER,
        };
        let hwnd = id as HWND;
        let is_target_fg = |fg: HWND| -> bool {
            if fg.is_null() {
                return false;
            }
            if fg == hwnd {
                return true;
            }
            // SAFETY: `GetAncestor` baca-saja terhadap handle jendela valid.
            unsafe { GetAncestor(fg, GA_ROOT) == hwnd || GetAncestor(fg, GA_ROOTOWNER) == hwnd }
        };
        // SAFETY: memvalidasi handle lalu memfokuskan jendela milik pengguna.
        unsafe {
            if IsWindow(hwnd) == 0 {
                return Err("Jendela chat sudah ditutup.".into());
            }
            if IsIconic(hwnd) != 0 {
                ShowWindow(hwnd, SW_RESTORE);
                std::thread::sleep(std::time::Duration::from_millis(80));
            }
            if !is_target_fg(GetForegroundWindow()) {
                // Coba SetForegroundWindow langsung dulu tanpa menekan Alt agar tidak
                // memicu menu bar / melepas fokus kotak ketik di aplikasi WebView2.
                let _ = SetForegroundWindow(hwnd);
                std::thread::sleep(std::time::Duration::from_millis(60));
            }
            if !is_target_fg(GetForegroundWindow()) {
                keybd_event(0x12, 0, 0, 0);
                let _ = SetForegroundWindow(hwnd);
                keybd_event(0x12, 0, KEYEVENTF_KEYUP, 0);
                std::thread::sleep(std::time::Duration::from_millis(90));
            }
            if is_target_fg(GetForegroundWindow()) {
                Ok(())
            } else {
                Err("Jendela chat tidak bisa difokuskan.".into())
            }
        }
    }

    /// Jendela di depan lengkap dengan HWND, judul, dan nama program (`None` kalau Jarvis sendiri).
    pub fn active_win() -> Option<Win> {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetAncestor, GetForegroundWindow, GA_ROOT, GA_ROOTOWNER,
        };
        // SAFETY: hanya membaca judul dan pemilik jendela.
        unsafe {
            let hwnd = GetForegroundWindow();
            if hwnd.is_null() {
                return None;
            }
            let root = GetAncestor(hwnd, GA_ROOT);
            let owner = GetAncestor(hwnd, GA_ROOTOWNER);
            let target = if !owner.is_null() {
                owner
            } else if !root.is_null() {
                root
            } else {
                hwnd
            };
            let mut pid = 0u32;
            GetWindowThreadProcessId(target, &mut pid);
            if pid == std::process::id() {
                return None;
            }
            let mut buf = [0u16; 512];
            let n = GetWindowTextW(target, buf.as_mut_ptr(), buf.len() as i32);
            let title = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
            Some(Win {
                id: target as isize,
                title,
                exe: exe_name(pid),
            })
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::Win;
    pub fn active_win() -> Option<Win> {
        None
    }
    pub fn focus_window(_id: isize) -> Result<(), String> {
        Ok(())
    }
    pub fn top_windows() -> Vec<Win> {
        Vec::new()
    }
    pub fn close_window(_id: isize) {}
    pub fn minimize(_id: isize) {}
    pub fn maximize(_id: isize) -> Result<(), String> {
        Ok(())
    }
    pub fn arrange(_id: isize, _slot: super::WindowSlot) -> Result<(), String> {
        Ok(())
    }
    pub fn foreground() -> Option<isize> {
        None
    }
    pub fn close_tab(_id: isize) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(id: isize, title: &str, exe: &str) -> Win {
        Win {
            id,
            title: title.into(),
            exe: exe.into(),
        }
    }

    #[test]
    fn plans() {
        let wins = vec![
            w(1, "Lo-fi beats - YouTube - Google Chrome", "chrome.exe"),
            w(2, "Spotify Premium", "spotify.exe"),
            w(3, "Dokumen1 - Word", "winword.exe"),
            w(4, "Catatan - Notepad", "notepad.exe"),
        ];
        assert_eq!(
            plan("youtube", &wins).unwrap(),
            (Plan::Tab(1), "Lo-fi beats".into())
        );
        assert_eq!(plan("chrome", &wins).unwrap().0, Plan::Windows(vec![1]));
        assert_eq!(plan("spotify", &wins).unwrap().0, Plan::Windows(vec![2]));
        assert_eq!(plan("word", &wins).unwrap().0, Plan::Windows(vec![3]));
        assert!(plan("discord", &wins).is_none());

        // Nama proses menang atas judul tab yang kebetulan memuat kata itu.
        let mut more = wins.clone();
        more.insert(0, w(5, "WordPress - Google Chrome", "chrome.exe"));
        assert_eq!(plan("word", &more).unwrap().0, Plan::Windows(vec![3]));
        // Nama pendek tidak dicocokkan ke sembarang judul.
        let short = vec![w(6, "Berita Jawa Pos - Google Chrome", "chrome.exe")];
        assert!(plan("x", &short).is_none());
        assert!(plan("wa", &short).is_none());
        let wa = vec![w(7, "(3) WhatsApp - Google Chrome", "chrome.exe")];
        assert_eq!(plan("wa", &wa).unwrap().0, Plan::Tab(7));
    }

    #[test]
    fn slot_rects_match_work_area() {
        let work = WorkRect {
            left: 0,
            top: 0,
            right: 1920,
            bottom: 1032,
        };
        assert_eq!(
            slot_rect(work, WindowSlot::Left),
            WorkRect {
                left: 0,
                top: 0,
                right: 960,
                bottom: 1032,
            }
        );
        assert_eq!(
            slot_rect(work, WindowSlot::Right),
            WorkRect {
                left: 960,
                top: 0,
                right: 1920,
                bottom: 1032,
            }
        );
        let c = slot_rect(work, WindowSlot::Center);
        assert!(c.left > 0 && c.right < 1920);
        assert!(c.top > 0 && c.bottom < 1032);
        assert_eq!(c.left + c.right, 1920);

        let left_slot = slot_rect(work, WindowSlot::Left);
        assert!(rect_matches_slot(
            WorkRect {
                left: -7,
                top: 0,
                right: 967,
                bottom: 1039,
            },
            left_slot,
        ));
        assert!(!rect_matches_slot(
            WorkRect {
                left: 0,
                top: 0,
                right: 1200,
                bottom: 1032,
            },
            left_slot,
        ));
    }
}
