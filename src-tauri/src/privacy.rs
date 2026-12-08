//! Pemantau privasi kamera dan mikrofon Windows (berbasis event Registry ConsentStore).
//!
//! Menggunakan `RegNotifyChangeKeyValue` dengan event Waitable sehingga menggunakan ~0% CPU saat diam,
//! lalu memetakan subkey Packaged / NonPackaged menjadi nama aplikasi yang rapi.

use std::sync::{mpsc, Mutex, OnceLock};
use tauri::{AppHandle, Manager};

use crate::overlay;
use crate::settings::SettingsStore;

static WAKE: OnceLock<Mutex<mpsc::Sender<()>>> = OnceLock::new();

pub fn start(app: &AppHandle) {
    let (tx, rx) = mpsc::channel::<()>();
    let _ = WAKE.set(Mutex::new(tx));
    let app = app.clone();
    let _ = std::thread::Builder::new()
        .name("jarvis-privacy".into())
        .spawn(move || imp::watch(app, rx));
}

pub fn wake_settings() {
    if let Some(tx) = WAKE.get() {
        let _ = tx.lock().unwrap_or_else(|e| e.into_inner()).send(());
    }
    #[cfg(windows)]
    imp::wake_handle();
}

/// Terjemahkan kunci subkey ConsentStore (`NonPackaged` `#`-encoded path atau PackageFamilyName)
/// menjadi nama aplikasi yang bersih, atau `None` jika itu GogoJarvis sendiri.
pub fn friendly_app_name(subkey: &str) -> Option<String> {
    let trimmed = subkey.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("NonPackaged") {
        return None;
    }
    let raw_name = if trimmed.contains('#') {
        let exe = trimmed.rsplit('#').next().unwrap_or(trimmed);
        exe.strip_suffix(".exe")
            .or_else(|| exe.strip_suffix(".EXE"))
            .unwrap_or(exe)
    } else {
        trimmed.split('_').next().unwrap_or(trimmed)
    };
    let lower = raw_name.to_ascii_lowercase();
    if lower.contains("gogojarvis") {
        return None;
    }
    let known = match lower.as_str() {
        "chrome" => "Chrome",
        "msedge" => "Edge",
        "firefox" => "Firefox",
        "brave" => "Brave",
        "discord" | "discordptb" | "discordcanary" => "Discord",
        "zoom" => "Zoom",
        "msteams" | "teams" | "ms-teams" => "Teams",
        "whatsapp" | "whatsapp.root" => "WhatsApp",
        "telegram" => "Telegram",
        "obs64" | "obs32" => "OBS Studio",
        "slack" => "Slack",
        "windowscamera" | "microsoft.windowscamera" => "Kamera",
        "soundrecorder" | "microsoft.windowssoundrecorder" => "Voice Recorder",
        _ => "",
    };
    if !known.is_empty() {
        return Some(known.to_string());
    }
    let clean = raw_name
        .strip_prefix("Microsoft.")
        .unwrap_or(raw_name)
        .replace('.', " ");
    let clean = clean.trim();
    if clean.is_empty() {
        return None;
    }
    let mut chars = clean.chars();
    let c = chars.next()?;
    let titled: String = c.to_uppercase().chain(chars).collect();
    Some(titled)
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::collections::BTreeSet;
    use std::sync::atomic::{AtomicIsize, Ordering};
    use std::time::Instant;
    use tauri::Emitter;
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE};
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegNotifyChangeKeyValue, RegOpenKeyExW, RegQueryValueExW, HKEY,
        HKEY_CURRENT_USER, KEY_NOTIFY, KEY_READ, REG_NOTIFY_CHANGE_LAST_SET,
        REG_NOTIFY_CHANGE_NAME, REG_QWORD,
    };
    use windows_sys::Win32::System::Threading::{
        CreateEventW, SetEvent, WaitForMultipleObjects, INFINITE,
    };

    const CAM_PATH: &str =
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\webcam";
    const MIC_PATH: &str =
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\microphone";

    static WAKE_EVENT: AtomicIsize = AtomicIsize::new(0);

    pub fn wake_handle() {
        let raw = WAKE_EVENT.load(Ordering::Relaxed);
        if raw != 0 {
            // SAFETY: handle event dimiliki thread pemantau selama aplikasi berjalan.
            unsafe {
                let _ = SetEvent(raw as HANDLE);
            }
        }
    }

    struct RegKey(HKEY);
    impl Drop for RegKey {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: handle Registry valid dari RegOpenKeyExW.
                unsafe {
                    let _ = RegCloseKey(self.0);
                }
            }
        }
    }

    struct WinEvent(HANDLE);
    impl Drop for WinEvent {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: handle event valid dari CreateEventW.
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    fn open_key(parent: HKEY, sub: &str, access: u32) -> Option<RegKey> {
        let wide = to_wide(sub);
        let mut hkey: HKEY = std::ptr::null_mut();
        // SAFETY: string diakhiri nol dan pointer keluaran berada di stack.
        let rc = unsafe { RegOpenKeyExW(parent, wide.as_ptr(), 0, access, &mut hkey) };
        (rc == ERROR_SUCCESS && !hkey.is_null()).then_some(RegKey(hkey))
    }

    fn read_qword(key: HKEY, value_name: &str) -> Option<u64> {
        let name = to_wide(value_name);
        let mut val_type: u32 = 0;
        let mut val: u64 = 0;
        let mut size: u32 = std::mem::size_of::<u64>() as u32;
        // SAFETY: buffer `u64` dan ukurannya sesuai `REG_QWORD`.
        let rc = unsafe {
            RegQueryValueExW(
                key,
                name.as_ptr(),
                std::ptr::null_mut(),
                &mut val_type,
                (&mut val as *mut u64).cast(),
                &mut size,
            )
        };
        (rc == ERROR_SUCCESS && val_type == REG_QWORD && size == 8).then_some(val)
    }

    fn enum_subkeys(key: HKEY) -> Vec<String> {
        let mut names = Vec::new();
        let mut idx = 0u32;
        loop {
            let mut buf = [0u16; 512];
            let mut len = buf.len() as u32;
            // SAFETY: buffer UTF-16 valid sepanjang panggilan.
            let rc = unsafe {
                RegEnumKeyExW(
                    key,
                    idx,
                    buf.as_mut_ptr(),
                    &mut len,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if rc != ERROR_SUCCESS {
                break;
            }
            names.push(String::from_utf16_lossy(&buf[..len as usize]));
            idx += 1;
        }
        names
    }

    fn collect_active_in(parent: HKEY, out: &mut BTreeSet<String>) {
        for sub in enum_subkeys(parent) {
            let Some(child) = open_key(parent, &sub, KEY_READ) else {
                continue;
            };
            if sub.eq_ignore_ascii_case("NonPackaged") {
                collect_active_in(child.0, out);
                continue;
            }
            let started = read_qword(child.0, "LastUsedTimeStart").unwrap_or(0);
            let stopped = read_qword(child.0, "LastUsedTimeStop").unwrap_or(0);
            if started > 0 && stopped == 0 {
                if let Some(name) = friendly_app_name(&sub) {
                    out.insert(name);
                }
            }
        }
    }

    fn scan_active(base_path: &str) -> Vec<String> {
        let Some(root) = open_key(HKEY_CURRENT_USER, base_path, KEY_READ) else {
            return Vec::new();
        };
        let mut set = BTreeSet::new();
        collect_active_in(root.0, &mut set);
        set.into_iter().collect()
    }

    fn arm_notify(key: &RegKey, event: HANDLE) -> bool {
        // SAFETY: `bWatchSubtree = 1` memantau subtree ConsentStore secara asinkron.
        unsafe {
            RegNotifyChangeKeyValue(
                key.0,
                1,
                REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET,
                event,
                1,
            ) == ERROR_SUCCESS
        }
    }

    fn subscribe(path: &str, event: HANDLE) -> Option<RegKey> {
        open_key(HKEY_CURRENT_USER, path, KEY_READ | KEY_NOTIFY)
            .filter(|key| arm_notify(key, event))
    }

    fn browser_capturing(mic: &[String]) -> bool {
        mic.iter()
            .any(|app| matches!(app.as_str(), "Chrome" | "Edge" | "Firefox" | "Brave"))
    }

    fn meeting_candidate(mic: &[String]) -> Option<String> {
        if let Some(app) = mic
            .iter()
            .find(|app| matches!(app.as_str(), "Zoom" | "Teams" | "Discord"))
        {
            return Some(app.clone());
        }
        if !browser_capturing(mic) {
            return None;
        }

        use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            EnumWindows, GetWindowTextW, IsWindowVisible,
        };

        unsafe extern "system" fn find_meeting(hwnd: HWND, state: LPARAM) -> BOOL {
            // SAFETY: EnumWindows calls synchronously with a pointer to the caller's result.
            unsafe {
                if IsWindowVisible(hwnd) == 0 {
                    return 1;
                }
                let mut buffer = [0u16; 512];
                let len = GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32);
                if len <= 0 {
                    return 1;
                }
                let title = String::from_utf16_lossy(&buffer[..len as usize]).to_lowercase();
                let app = if title.contains("google meet") || title.starts_with("meet -") {
                    "Google Meet"
                } else if title.contains("microsoft teams") {
                    "Teams"
                } else if title.contains("zoom meeting") {
                    "Zoom"
                } else {
                    return 1;
                };
                *(state as *mut Option<String>) = Some(app.into());
                0
            }
        }

        let mut found: Option<String> = None;
        // SAFETY: the callback uses the result only during the synchronous enumeration.
        unsafe {
            EnumWindows(
                Some(find_meeting),
                (&mut found as *mut Option<String>) as LPARAM,
            );
        }
        found
    }

    pub fn watch(app: AppHandle, _rx: mpsc::Receiver<()>) {
        // SAFETY: event reset-otomatis lokal tanpa nama global.
        let wake_ev = WinEvent(unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) });
        let cam_ev = WinEvent(unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) });
        let mic_ev = WinEvent(unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) });
        WAKE_EVENT.store(wake_ev.0 as isize, Ordering::Relaxed);

        let mut last = (Vec::<String>::new(), Vec::<String>::new());
        let mut meeting = crate::meeting::Session::default();
        let mut cam_key = None;
        let mut mic_key = None;
        loop {
            let s = app.state::<SettingsStore>().get();
            let detect = s.island_enabled && s.meeting_mode_enabled;
            if !detect {
                if meeting.active.is_some() {
                    crate::meeting::set_active(false);
                    overlay::set_meeting(None);
                    let _ = app.emit("meeting://changed", Option::<String>::None);
                }
                meeting = crate::meeting::Session::default();
            }
            let active = s.island_enabled && (s.island_privacy || detect);
            if !active {
                if !last.0.is_empty() || !last.1.is_empty() {
                    last = (Vec::new(), Vec::new());
                    overlay::set_privacy_apps(Vec::new(), Vec::new());
                }
                let handles = [wake_ev.0];
                // SAFETY: menunggu event bangun dengan 0% CPU sampai pengaturan berubah.
                unsafe {
                    WaitForMultipleObjects(1, handles.as_ptr(), 0, INFINITE);
                }
                continue;
            }

            if cam_key.is_none() {
                cam_key = subscribe(CAM_PATH, cam_ev.0);
            }
            if mic_key.is_none() {
                mic_key = subscribe(MIC_PATH, mic_ev.0);
            }

            let mic = scan_active(MIC_PATH);
            let cam = if s.island_privacy || detect {
                scan_active(CAM_PATH)
            } else {
                Vec::new()
            };
            if detect {
                let was_active = meeting.active.is_some();
                let candidate = meeting_candidate(&mic).or_else(|| meeting_candidate(&cam));
                if meeting.observe(candidate, Instant::now()) {
                    let is_active = meeting.active.is_some();
                    crate::meeting::set_active(is_active);
                    overlay::set_meeting(meeting.active.clone());
                    let _ = app.emit("meeting://changed", &meeting.active);
                    if !was_active && is_active && s.meeting_auto_dnd_pause {
                        std::thread::spawn(crate::island::pause_if_playing);
                    }
                }
            }
            let browser_active = detect && (browser_capturing(&mic) || browser_capturing(&cam));
            let (cam, mic) = if s.island_privacy {
                (cam, mic)
            } else {
                (Vec::new(), Vec::new())
            };
            if cam != last.0 || mic != last.1 {
                last = (cam.clone(), mic.clone());
                overlay::set_privacy_apps(cam, mic);
            }

            let handles = [wake_ev.0, cam_ev.0, mic_ev.0];
            // ConsentStore does not signal when the active browser tab changes title.
            let fallback = if browser_active {
                1_000
            } else if cam_key.is_some() && mic_key.is_some() {
                INFINITE
            } else {
                3_000
            };
            let timeout = meeting
                .timeout_ms(Instant::now())
                .unwrap_or(INFINITE)
                .min(fallback);
            // SAFETY: the three events remain open for the lifetime of the watcher.
            let signaled = unsafe { WaitForMultipleObjects(3, handles.as_ptr(), 0, timeout) };
            match signaled {
                1 => cam_key = cam_key.take().filter(|key| arm_notify(key, cam_ev.0)),
                2 => mic_key = mic_key.take().filter(|key| arm_notify(key, mic_ev.0)),
                _ => {}
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub fn watch(_app: AppHandle, rx: mpsc::Receiver<()>) {
        while rx.recv().is_ok() {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_consent_store_subkeys_cleanly() {
        assert_eq!(friendly_app_name("NonPackaged"), None);
        assert_eq!(friendly_app_name(""), None);
        assert_eq!(
            friendly_app_name("C:#Users#User#AppData#Local#Discord#app-1.0#Discord.exe"),
            Some("Discord".into())
        );
        assert_eq!(
            friendly_app_name("C:#Program Files#Google#Chrome#Application#chrome.exe"),
            Some("Chrome".into())
        );
        assert_eq!(
            friendly_app_name("MSTeams_8wekyb3d8bbwe"),
            Some("Teams".into())
        );
        assert_eq!(
            friendly_app_name("C:#Users#User#GogoJarvis#gogojarvis.exe"),
            None
        );
    }
}
