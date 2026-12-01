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
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HANDLE, WAIT_TIMEOUT};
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

    fn arm_notify(key: &Option<RegKey>, event: HANDLE) {
        let Some(k) = key.as_ref() else {
            return;
        };
        // SAFETY: `bWatchSubtree = 1` memantau subtree ConsentStore secara asinkron.
        unsafe {
            let _ = RegNotifyChangeKeyValue(
                k.0,
                1,
                REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET,
                event,
                1,
            );
        }
    }

    pub fn watch(app: AppHandle, _rx: mpsc::Receiver<()>) {
        // SAFETY: event reset-otomatis lokal tanpa nama global.
        let wake_ev = WinEvent(unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) });
        let cam_ev = WinEvent(unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) });
        let mic_ev = WinEvent(unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) });
        WAKE_EVENT.store(wake_ev.0 as isize, Ordering::Relaxed);

        let mut last = (Vec::<String>::new(), Vec::<String>::new());
        loop {
            let s = app.state::<SettingsStore>().get();
            let active = s.island_enabled && s.island_privacy;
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

            let cam_key = open_key(HKEY_CURRENT_USER, CAM_PATH, KEY_READ | KEY_NOTIFY);
            let mic_key = open_key(HKEY_CURRENT_USER, MIC_PATH, KEY_READ | KEY_NOTIFY);
            arm_notify(&cam_key, cam_ev.0);
            arm_notify(&mic_key, mic_ev.0);

            let cam = scan_active(CAM_PATH);
            let mic = scan_active(MIC_PATH);
            if cam != last.0 || mic != last.1 {
                last = (cam.clone(), mic.clone());
                overlay::set_privacy_apps(cam, mic);
            }

            let handles = [wake_ev.0, cam_ev.0, mic_ev.0];
            // SAFETY: menunggu event Registry atau bangun pengaturan; batas 3 detik sebagai jaring pengaman.
            let _rc = unsafe { WaitForMultipleObjects(3, handles.as_ptr(), 0, 3_000) };
            let _ = _rc == WAIT_TIMEOUT;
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
