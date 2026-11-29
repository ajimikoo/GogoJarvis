//! Aksi ke Windows: membuka aplikasi/tautan, tombol media, layar, kunci, daya.
//! Di luar Windows (hanya untuk pengembangan) sebagian besar aksi tidak melakukan apa-apa.

use std::path::PathBuf;
use std::process::Command;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde::Deserialize;
use strsim::jaro_winkler;

#[derive(Debug, Clone, Copy)]
pub enum Key {
    VolumeUp,
    VolumeDown,
    Mute,
    PlayPause,
    Next,
    Prev,
}

/// Aplikasi di menu Start (termasuk aplikasi Store), dari `Get-StartApps`.
#[derive(Debug, Clone, Deserialize)]
pub struct StartApp {
    #[serde(rename = "Name")]
    pub name: String,
    #[serde(rename = "AppID")]
    pub app_id: String,
}

/// Daftar aplikasi menu Start dan kapan terakhir dibaca. Jarvis bisa berjalan berhari-hari
/// sejak Windows menyala, jadi daftar ini dibaca ulang: aplikasi yang baru dipasang tetap
/// ditemukan, dan bacaan pertama yang gagal (PowerShell belum siap saat login) tidak permanen.
static START_APPS: Mutex<Option<(Vec<StartApp>, Instant)>> = Mutex::new(None);
/// Daftar dianggap basi setelah ini.
const START_APPS_TTL: Duration = Duration::from_secs(10 * 60);
/// Kalau nama tidak ditemukan, baca ulang paling sering setiap ini.
const START_APPS_RETRY: Duration = Duration::from_secs(30);

/// Baca daftar aplikasi menu Start di latar belakang saat Jarvis mulai.
pub fn warm_start_apps() {
    std::thread::spawn(|| {
        start_apps(Duration::ZERO);
    });
}

/// Daftar aplikasi; dibaca ulang kalau kosong atau lebih tua dari `max_age`
/// (`Duration::ZERO` = pakai yang ada kalau tidak kosong).
fn start_apps(max_age: Duration) -> Vec<StartApp> {
    let mut guard = START_APPS.lock().unwrap();
    let stale = match &*guard {
        None => true,
        Some((apps, at)) => apps.is_empty() || (max_age > Duration::ZERO && at.elapsed() > max_age),
    };
    if stale {
        let apps = load_start_apps();
        log::info!("menu Start: {} aplikasi", apps.len());
        *guard = Some((apps, Instant::now()));
    }
    guard.as_ref().map(|(a, _)| a.clone()).unwrap_or_default()
}

fn start_apps_age() -> Option<Duration> {
    START_APPS
        .lock()
        .unwrap()
        .as_ref()
        .map(|(_, at)| at.elapsed())
}

#[cfg(windows)]
fn load_start_apps() -> Vec<StartApp> {
    let script = "[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-StartApps | Select-Object Name,AppID | ConvertTo-Json -Compress";
    let out = hidden(Command::new("powershell").args([
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        script,
    ]))
    .output();
    let Ok(out) = out else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let text = text.trim();
    if text.starts_with('[') {
        serde_json::from_str(text).unwrap_or_default()
    } else {
        serde_json::from_str::<StartApp>(text)
            .map(|a| vec![a])
            .unwrap_or_default()
    }
}

#[cfg(not(windows))]
fn load_start_apps() -> Vec<StartApp> {
    Vec::new()
}

/// Cari aplikasi menu Start yang namanya paling cocok dengan ucapan.
pub fn find_start_app(spoken: &str) -> Option<StartApp> {
    if let Some(app) = best_match(spoken, &start_apps(START_APPS_TTL)) {
        return Some(app.clone());
    }
    // Belum ada: mungkin baru dipasang. Baca ulang sekali (dibatasi supaya tidak setiap perintah).
    if start_apps_age().is_some_and(|age| age > START_APPS_RETRY) {
        return best_match(spoken, &start_apps(START_APPS_RETRY)).cloned();
    }
    None
}

pub fn best_match<'a>(spoken: &str, apps: &'a [StartApp]) -> Option<&'a StartApp> {
    let spoken = spoken.to_lowercase();
    let mut best: Option<(&StartApp, f64)> = None;
    for app in apps {
        let name = app.name.to_lowercase();
        if name.contains("uninstall") || name.contains("hapus instal") {
            continue;
        }
        let words: Vec<&str> = name
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect();
        let score = if name == spoken {
            1.0
        } else if words.contains(&spoken.as_str()) || name.starts_with(&format!("{spoken} ")) {
            // "chrome" → "Google Chrome"; nama pendek lebih diutamakan.
            0.97 - (name.len() as f64 / 1000.0)
        } else if spoken.contains(' ') && name.contains(&spoken) {
            0.95
        } else {
            jaro_winkler(&spoken, &name)
        };
        if score >= 0.9 && best.map_or(true, |(_, s)| score > s) {
            best = Some((app, score));
        }
    }
    best.map(|(a, _)| a)
}

/// Buka aplikasi menu Start lewat AppID-nya.
pub fn open_start_app(app: &StartApp) -> Result<(), String> {
    shell_open(&format!("shell:AppsFolder\\{}", app.app_id))
}

/// Lokasi umum `Spotify.exe` di Windows saat pintasan menu Start tidak tersedia.
fn spotify_exe_candidates(appdata: Option<&str>, localappdata: Option<&str>) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(dir) = appdata.filter(|s| !s.is_empty()) {
        paths.push(PathBuf::from(dir).join("Spotify").join("Spotify.exe"));
    }
    if let Some(dir) = localappdata.filter(|s| !s.is_empty()) {
        let base = PathBuf::from(dir);
        let store = base.join("Microsoft").join("WindowsApps");
        paths.push(store.join("Spotify.exe"));
        paths.push(base.join("Spotify").join("Spotify.exe"));
    }
    paths
}

/// True kalau protokol URI (mis. `"spotify"`) punya handler terdaftar di Windows Registry.
#[cfg(windows)]
pub fn has_uri_scheme(scheme: &str) -> bool {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CLASSES_ROOT, RRF_RT_REG_SZ};
    let subkey: Vec<u16> = format!("{scheme}\\shell\\open\\command\0")
        .encode_utf16()
        .collect();
    let mut size: u32 = 0;
    // SAFETY: `subkey` diakhiri nol; `pvData` null hanya mengecek keberadaan dan ukuran nilai.
    let rc = unsafe {
        RegGetValueW(
            HKEY_CLASSES_ROOT,
            subkey.as_ptr(),
            std::ptr::null(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut size,
        )
    };
    rc == 0 && size > 2
}

#[cfg(not(windows))]
pub fn has_uri_scheme(_scheme: &str) -> bool {
    false
}

/// Hasil percobaan membuka aplikasi desktop Spotify.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpotifyLaunch {
    Opened,
    NotInstalled,
    Failed(String),
}

/// Buka aplikasi desktop Spotify: menu Start, lokasi `Spotify.exe` standar, lalu URI `spotify:`.
pub fn open_spotify() -> SpotifyLaunch {
    let mut last_err: Option<String> = None;
    if let Some(app) = find_start_app("spotify") {
        match open_start_app(&app) {
            Ok(()) => return SpotifyLaunch::Opened,
            Err(e) => last_err = Some(e),
        }
    }
    let appdata = std::env::var("APPDATA").ok();
    let localappdata = std::env::var("LOCALAPPDATA").ok();
    for path in spotify_exe_candidates(appdata.as_deref(), localappdata.as_deref()) {
        if !path.is_file() {
            continue;
        }
        if let Some(s) = path.to_str() {
            match shell_open(s) {
                Ok(()) => return SpotifyLaunch::Opened,
                Err(e) => last_err = Some(e),
            }
        }
    }
    if has_uri_scheme("spotify") {
        match shell_open("spotify:") {
            Ok(()) => return SpotifyLaunch::Opened,
            Err(e) => last_err = Some(e),
        }
    }
    match last_err {
        Some(e) => SpotifyLaunch::Failed(e),
        None => SpotifyLaunch::NotInstalled,
    }
}

#[cfg(windows)]
fn hidden(cmd: &mut Command) -> &mut Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW)
}

#[cfg(not(windows))]
fn hidden(cmd: &mut Command) -> &mut Command {
    cmd
}

/// Buka file, folder, aplikasi, URL, atau URI (`ms-settings:`) seperti klik dua kali.
#[cfg(windows)]
pub fn shell_open(target: &str) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let verb = wide("open");
    let file = wide(target);
    // SAFETY: semua string diakhiri nol dan hidup sampai pemanggilan selesai.
    let code = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    } as isize;
    if code > 32 {
        Ok(())
    } else {
        Err(format!(
            "Windows tidak bisa membuka “{target}” (kode {code})"
        ))
    }
}

#[cfg(not(windows))]
pub fn shell_open(target: &str) -> Result<(), String> {
    Command::new("xdg-open")
        .arg(target)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Tidak bisa membuka “{target}”: {e}"))
}

/// Jalankan baris perintah cmd tanpa jendela.
pub fn run_shell(line: &str) -> Result<(), String> {
    #[cfg(windows)]
    let mut cmd = {
        use std::os::windows::process::CommandExt;
        let mut c = Command::new("cmd");
        c.arg("/C").raw_arg(line);
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new("sh");
        c.args(["-c", line]);
        c
    };
    hidden(&mut cmd)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Perintah gagal dijalankan: {e}"))
}

#[cfg(windows)]
fn tap(vks: &[u16]) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{keybd_event, KEYEVENTF_KEYUP};
    // SAFETY: keybd_event hanya mengantrikan input keyboard.
    unsafe {
        for &vk in vks {
            keybd_event(vk as u8, 0, 0, 0);
        }
        for &vk in vks.iter().rev() {
            keybd_event(vk as u8, 0, KEYEVENTF_KEYUP, 0);
        }
    }
}

#[cfg(not(windows))]
fn tap(_vks: &[u16]) {}

/// Ketik teks ke jendela yang sedang aktif (dikte). Huruf apa pun (emoji, aksen) dikirim
/// sebagai karakter Unicode, baris baru sebagai Enter.
#[cfg(windows)]
pub fn type_text(text: &str) -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE,
    };
    let key = |vk: u16, scan: u16, flags: u32| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let mut inputs = Vec::new();
    for c in text.replace("\r\n", "\n").chars() {
        if c == '\n' {
            inputs.push(key(0x0D, 0, 0));
            inputs.push(key(0x0D, 0, KEYEVENTF_KEYUP));
            continue;
        }
        let mut units = [0u16; 2];
        for &u in c.encode_utf16(&mut units).iter() {
            inputs.push(key(0, u, KEYEVENTF_UNICODE));
            inputs.push(key(0, u, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
        }
    }
    if inputs.is_empty() {
        return Ok(());
    }
    // SAFETY: `inputs` hidup selama panggilan; SendInput hanya mengantrikan ketikan.
    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    if sent == 0 {
        return Err(
            "Tidak bisa mengetik di jendela ini. Mungkin aplikasinya berjalan sebagai administrator."
                .into(),
        );
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn type_text(_text: &str) -> Result<(), String> {
    Err("Mengetik hanya didukung di Windows.".into())
}

pub fn press(key: Key, times: u32) {
    let vk = match key {
        Key::VolumeUp => 0xAF,
        Key::VolumeDown => 0xAE,
        Key::Mute => 0xAD,
        Key::PlayPause => 0xB3,
        Key::Next => 0xB0,
        Key::Prev => 0xB1,
    };
    for _ in 0..times {
        tap(&[vk]);
    }
}

/// Win+D.
pub fn show_desktop() {
    tap(&[0x5B, 0x44]);
}

pub fn screenshot() -> Result<(), String> {
    shell_open("ms-screenclip:")
}

#[cfg(windows)]
pub fn screen_off() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        PostMessageW, HWND_BROADCAST, SC_MONITORPOWER, WM_SYSCOMMAND,
    };
    // SAFETY: pesan siaran standar untuk mematikan monitor (2 = mati).
    unsafe {
        PostMessageW(HWND_BROADCAST, WM_SYSCOMMAND, SC_MONITORPOWER as usize, 2);
    }
}

#[cfg(not(windows))]
pub fn screen_off() {}

#[cfg(windows)]
pub fn lock() -> Result<(), String> {
    // SAFETY: tanpa argumen.
    let ok = unsafe { windows_sys::Win32::System::Shutdown::LockWorkStation() };
    if ok != 0 {
        Ok(())
    } else {
        Err("Layar tidak bisa dikunci".into())
    }
}

#[cfg(not(windows))]
pub fn lock() -> Result<(), String> {
    Ok(())
}

#[cfg(windows)]
pub fn sleep() -> Result<(), String> {
    // SAFETY: tanpa pointer; false = tidur (bukan hibernasi).
    let ok = unsafe { windows_sys::Win32::System::Power::SetSuspendState(0, 0, 0) };
    if ok != 0 {
        Ok(())
    } else {
        Err("Komputer tidak bisa ditidurkan".into())
    }
}

#[cfg(not(windows))]
pub fn sleep() -> Result<(), String> {
    Ok(())
}

pub fn shutdown(restart: bool) -> Result<(), String> {
    if cfg!(windows) {
        let flag = if restart { "/r" } else { "/s" };
        hidden(Command::new("shutdown").args([flag, "/t", "0"]))
            .spawn()
            .map(|_| ())
            .map_err(|e| format!("Gagal: {e}"))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str) -> StartApp {
        StartApp {
            name: name.into(),
            app_id: name.into(),
        }
    }

    #[test]
    fn start_app_matching() {
        let apps = vec![
            app("Google Chrome"),
            app("Visual Studio Code"),
            app("Uninstall Chrome Helper"),
            app("Spotify"),
            app("Kalkulator"),
            app("Microsoft Edge"),
        ];
        let name = |s| best_match(s, &apps).map(|a| a.name.as_str());
        assert_eq!(name("chrome"), Some("Google Chrome"));
        assert_eq!(name("spotify"), Some("Spotify"));
        assert_eq!(name("visual studio code"), Some("Visual Studio Code"));
        assert_eq!(name("kalkulator"), Some("Kalkulator"));
        assert_eq!(name("edge"), Some("Microsoft Edge"));
        assert_eq!(name("photoshop"), None);
    }

    #[test]
    fn spotify_candidates_include_roaming_and_store_paths() {
        let list = spotify_exe_candidates(
            Some(r"C:\Users\Test\AppData\Roaming"),
            Some(r"C:\Users\Test\AppData\Local"),
        );
        assert_eq!(list.len(), 3);
        assert!(list[0].ends_with(PathBuf::from("Spotify").join("Spotify.exe")));
        assert!(list[1].ends_with(PathBuf::from("WindowsApps").join("Spotify.exe")));
        assert!(list[2].ends_with(PathBuf::from("Spotify").join("Spotify.exe")));
        assert!(spotify_exe_candidates(None, Some("")).is_empty());
    }
}
