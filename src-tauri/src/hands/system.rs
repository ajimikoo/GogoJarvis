//! Aksi ke Windows: membuka aplikasi/tautan, tombol media, layar, kunci, daya.
//! Di luar Windows (hanya untuk pengembangan) sebagian besar aksi tidak melakukan apa-apa.

use std::collections::HashMap;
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

/// Aplikasi yang bisa dibuka (menu Start, Store, atau pintasan `.lnk`/`.url` di Desktop).
#[derive(Debug, Clone, Deserialize)]
pub struct StartApp {
    #[serde(rename = "Name")]
    pub name: String,
    #[serde(rename = "AppID")]
    pub app_id: String,
    /// Path langsung ke pintasan `.lnk`/`.url` atau `.exe` bila ditemukan di Desktop/Start Menu.
    #[serde(skip)]
    pub path: Option<String>,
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
    let mut guard = START_APPS.lock().unwrap_or_else(|e| e.into_inner());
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

/// Pecah teks menjadi kata alfanumerik huruf kecil (`"Watch_Dogs 2"` → `["watch", "dogs", "2"]`).
fn clean_words(s: &str) -> Vec<String> {
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// Kunci identitas aplikasi untuk penggabungan: mempertahankan simbol penting (mis. `Notepad++`).
fn merge_key(s: &str) -> String {
    s.to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Gabungkan daftar aplikasi dari `Get-StartApps` dengan pintasan Desktop/Start Menu.
/// Kalau nama yang sama ada di keduanya, path langsung dilampirkan sebagai jalur utama.
fn merge_apps(mut base: Vec<StartApp>, extras: Vec<StartApp>) -> Vec<StartApp> {
    let mut by_key: HashMap<String, usize> = HashMap::new();
    for (i, app) in base.iter().enumerate() {
        let key = merge_key(&app.name);
        if !key.is_empty() {
            by_key.entry(key).or_insert(i);
        }
    }
    for extra in extras {
        let key = merge_key(&extra.name);
        if key.is_empty() {
            continue;
        }
        if let Some(&idx) = by_key.get(&key) {
            if base[idx].path.is_none() && extra.path.is_some() {
                base[idx].path = extra.path;
            }
        } else {
            by_key.insert(key, base.len());
            base.push(extra);
        }
    }
    base
}

#[cfg(windows)]
fn scan_shortcuts(dir: &std::path::Path, depth: usize, out: &mut Vec<StartApp>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            if depth > 0 {
                scan_shortcuts(&path, depth - 1, out);
            }
            continue;
        }
        if !ft.is_file() {
            continue;
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_lowercase);
        if !matches!(ext.as_deref(), Some("lnk" | "url")) {
            continue;
        }
        let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let Some(full) = path.to_str() else {
            continue;
        };
        out.push(StartApp {
            name: stem.to_string(),
            app_id: String::new(),
            path: Some(full.to_string()),
        });
    }
}

#[cfg(windows)]
fn reg_shell_folder(
    hkey: windows_sys::Win32::System::Registry::HKEY,
    name: &str,
) -> Option<PathBuf> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, RRF_RT_REG_SZ};
    let subkey: Vec<u16> =
        "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\User Shell Folders\0"
            .encode_utf16()
            .collect();
    let val: Vec<u16> = format!("{name}\0").encode_utf16().collect();
    let mut size: u32 = 0;
    // SAFETY: string diakhiri nol; `pvData` null hanya menanyakan ukuran buffer.
    let rc = unsafe {
        RegGetValueW(
            hkey,
            subkey.as_ptr(),
            val.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut size,
        )
    };
    if rc != 0 || size <= 2 {
        return None;
    }
    let mut buf = vec![0u16; (size as usize).div_ceil(2)];
    let mut out_size = (buf.len() * 2) as u32;
    // SAFETY: `buf` cukup besar untuk `out_size` byte dan string berakhiran nol.
    let rc = unsafe {
        RegGetValueW(
            hkey,
            subkey.as_ptr(),
            val.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut out_size,
        )
    };
    if rc != 0 {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let path = String::from_utf16_lossy(&buf[..len]);
    (!path.trim().is_empty()).then(|| PathBuf::from(path.trim()))
}

#[cfg(windows)]
fn load_shortcut_apps() -> Vec<StartApp> {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
    let mut out = Vec::new();
    let mut desktop_dirs: Vec<PathBuf> = Vec::new();
    if let Some(d) = reg_shell_folder(HKEY_CURRENT_USER, "Desktop") {
        desktop_dirs.push(d);
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let fallback = PathBuf::from(profile).join("Desktop");
        if !desktop_dirs.contains(&fallback) {
            desktop_dirs.push(fallback);
        }
    }
    if let Some(d) = reg_shell_folder(HKEY_LOCAL_MACHINE, "Common Desktop") {
        if !desktop_dirs.contains(&d) {
            desktop_dirs.push(d);
        }
    }
    if let Ok(public) = std::env::var("PUBLIC") {
        let fallback = PathBuf::from(public).join("Desktop");
        if !desktop_dirs.contains(&fallback) {
            desktop_dirs.push(fallback);
        }
    }
    for dir in desktop_dirs {
        scan_shortcuts(&dir, 0, &mut out);
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        let sm = PathBuf::from(appdata)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs");
        scan_shortcuts(&sm, 4, &mut out);
    }
    if let Ok(progdata) = std::env::var("ProgramData") {
        let sm = PathBuf::from(progdata)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs");
        scan_shortcuts(&sm, 4, &mut out);
    }
    out
}

#[cfg(windows)]
fn load_start_apps() -> Vec<StartApp> {
    let script = "[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-StartApps | Select-Object Name,AppID | ConvertTo-Json -Compress";
    let start_apps = hidden(Command::new("powershell").args([
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        script,
    ]))
    .output()
    .ok()
    .map(|out| {
        let text = String::from_utf8_lossy(&out.stdout);
        let text = text.trim();
        if text.starts_with('[') {
            serde_json::from_str(text).unwrap_or_default()
        } else {
            serde_json::from_str::<StartApp>(text)
                .map(|a| vec![a])
                .unwrap_or_default()
        }
    })
    .unwrap_or_default();
    merge_apps(start_apps, load_shortcut_apps())
}

#[cfg(not(windows))]
fn load_start_apps() -> Vec<StartApp> {
    Vec::new()
}

/// Cari aplikasi (menu Start, Store, atau Desktop) yang namanya paling cocok dengan ucapan.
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

/// True bila `spoken` cocok dengan akronim nama aplikasi (`"idm"` → Internet Download Manager,
/// `"vscode"` → Visual Studio Code).
fn matches_acronym(spoken_compact: &str, app_words: &[String]) -> bool {
    if app_words.len() < 2 || spoken_compact.len() < 3 {
        return false;
    }
    let initials: String = app_words.iter().filter_map(|w| w.chars().next()).collect();
    if initials == spoken_compact {
        return true;
    }
    // Pola "vs" + "code" → "vscode" untuk "Visual Studio Code".
    if let Some((last, prefix)) = app_words.split_last() {
        let mut combined: String = prefix.iter().filter_map(|w| w.chars().next()).collect();
        combined.push_str(last);
        if combined == spoken_compact {
            return true;
        }
    }
    false
}

pub fn best_match<'a>(spoken: &str, apps: &'a [StartApp]) -> Option<&'a StartApp> {
    let spoken_key = merge_key(spoken);
    let spoken_words = clean_words(spoken);
    if spoken_words.is_empty() {
        return None;
    }
    let spoken_norm = spoken_words.join(" ");
    let spoken_compact: String = spoken_words.concat();

    let mut best: Option<(&StartApp, f64)> = None;
    for app in apps {
        let name = app.name.to_lowercase();
        if name.contains("uninstall") || name.contains("hapus instal") {
            continue;
        }
        let app_words = clean_words(&name);
        if app_words.is_empty() {
            continue;
        }
        let app_key = merge_key(&name);
        let app_norm = app_words.join(" ");
        let app_compact: String = app_words.concat();

        let mut score = if app_key == spoken_key {
            1.0
        } else if app_norm == spoken_norm || app_compact == spoken_compact {
            0.99
        } else if matches_acronym(&spoken_compact, &app_words) {
            0.96
        } else if let Some(pos) = app_words
            .windows(spoken_words.len())
            .position(|w| w == spoken_words.as_slice())
        {
            let base = if pos == 0 { 0.97 } else { 0.95 };
            base - (app_norm.len() as f64 / 1000.0)
        } else {
            let mut s = jaro_winkler(&spoken_norm, &app_norm);
            if spoken_words.len() == 1 && spoken_norm.len() >= 4 {
                for w in &app_words {
                    let diff = (w.len() as isize - spoken_norm.len() as isize).abs();
                    if diff <= 2 {
                        s = s.max(jaro_winkler(&spoken_norm, w) - 0.01);
                    }
                }
            }
            s
        };

        // Penalti kecil untuk utilitas/editor pendamping bila kata itu tidak disebut pengguna
        // (mis. "buka roblox" memilih "Roblox Player" alih-alih "Roblox Studio").
        const AUX: &[&str] = &[
            "updater",
            "support",
            "helper",
            "manual",
            "readme",
            "documentation",
        ];
        if AUX
            .iter()
            .any(|k| app_words.iter().any(|w| w == k) && !spoken_words.iter().any(|w| w == k))
        {
            score -= 0.08;
        }
        if app_words.iter().any(|w| w == "studio") && !spoken_words.iter().any(|w| w == "studio") {
            score -= 0.02;
        }

        if score >= 0.9 && best.map_or(true, |(_, s)| score > s) {
            best = Some((app, score));
        }
    }
    best.map(|(a, _)| a)
}

/// Buka aplikasi lewat pintasan `.lnk`/`.url`/`.exe` langsung atau AppID menu Start.
pub fn open_start_app(app: &StartApp) -> Result<(), String> {
    if let Some(path) = app.path.as_deref() {
        match shell_open(path) {
            Ok(()) => return Ok(()),
            Err(e) if app.app_id.is_empty() => return Err(e),
            Err(_) => {}
        }
    }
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

/// Tekan tombol Enter (`VK_RETURN`) pada jendela yang sedang fokus.
#[cfg(windows)]
pub fn press_enter() -> Result<(), String> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    };
    let key = |flags: u32| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: 0x0D,
                wScan: 0,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    let inputs = [key(0), key(KEYEVENTF_KEYUP)];
    // SAFETY: `inputs` valid sepanjang panggilan `SendInput`.
    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    if sent == 0 {
        return Err(
            "Tidak bisa menekan Enter di jendela ini. Mungkin aplikasinya berjalan sebagai administrator."
                .into(),
        );
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn press_enter() -> Result<(), String> {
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

/// Atur volume master Windows langsung ke `0..=100` persen lewat Core Audio (`IAudioEndpointVolume`).
/// Jika target > 0 dan audio sedang dibisukan, otomatis melepas bisu juga.
#[cfg(windows)]
pub fn set_volume(level: u8) -> Result<u8, String> {
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
    };

    let target = level.min(100);
    // SAFETY: inisialisasi COM per panggilan lalu semua antarmuka Core Audio dijatuhkan sebelum `CoUninitialize`.
    unsafe {
        let should_uninit = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let res = (|| -> windows::core::Result<()> {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
            let endpoint: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
            endpoint.SetMasterVolumeLevelScalar(f32::from(target) / 100.0, std::ptr::null())?;
            if target > 0 {
                endpoint.SetMute(false, std::ptr::null())?;
            }
            Ok(())
        })();
        if should_uninit {
            CoUninitialize();
        }
        res.map_err(|e| format!("Gagal mengatur volume Windows: {e}"))?;
    }
    Ok(target)
}

#[cfg(not(windows))]
pub fn set_volume(level: u8) -> Result<u8, String> {
    Ok(level.min(100))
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

/// Informasi baterai perangkat dari Win32 `GetSystemPowerStatus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatteryStatus {
    pub percent: Option<u8>,
    pub charging: bool,
    pub on_ac: bool,
    pub no_battery: bool,
    pub remaining_secs: Option<u32>,
}

/// Urai bit `BatteryFlag` dari Win32 `SYSTEM_POWER_STATUS` (`255` = status tidak diketahui).
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
fn parse_battery_flags(flag: u8) -> (bool, bool) {
    if flag == 255 {
        return (false, false);
    }
    ((flag & 128) != 0, (flag & 8) != 0)
}

#[cfg(windows)]
pub fn battery_status() -> Option<BatteryStatus> {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    let mut s = SYSTEM_POWER_STATUS {
        ACLineStatus: 0,
        BatteryFlag: 0,
        BatteryLifePercent: 255,
        SystemStatusFlag: 0,
        BatteryLifeTime: u32::MAX,
        BatteryFullLifeTime: u32::MAX,
    };
    // SAFETY: pointer ke struct valid pada stack.
    if unsafe { GetSystemPowerStatus(&mut s) } == 0 {
        return None;
    }
    let (no_battery, charging) = parse_battery_flags(s.BatteryFlag);
    let on_ac = s.ACLineStatus == 1;
    let percent = (s.BatteryLifePercent <= 100).then_some(s.BatteryLifePercent);
    let remaining_secs =
        (s.BatteryLifeTime != u32::MAX && s.BatteryLifeTime > 0).then_some(s.BatteryLifeTime);
    Some(BatteryStatus {
        percent,
        charging,
        on_ac,
        no_battery,
        remaining_secs,
    })
}

#[cfg(not(windows))]
pub fn battery_status() -> Option<BatteryStatus> {
    None
}

/// Rangkai kalimat alami untuk status baterai perangkat.
pub fn format_battery(st: BatteryStatus, en: bool) -> String {
    if st.no_battery {
        return if en {
            "This computer is running on direct power without a battery.".into()
        } else {
            "Komputer ini tersambung listrik langsung, tanpa baterai.".into()
        };
    }
    let Some(pct) = st.percent else {
        return if en {
            "I couldn't read the battery level right now.".into()
        } else {
            "Status baterai belum bisa dibaca sekarang.".into()
        };
    };
    if st.charging {
        return if en {
            format!("Battery is at {pct} percent and charging.")
        } else {
            format!("Baterai {pct} persen, sedang diisi daya.")
        };
    }
    if st.on_ac {
        if pct >= 100 {
            return if en {
                "Battery is at 100 percent and fully charged.".into()
            } else {
                "Baterai 100 persen, sudah penuh.".into()
            };
        }
        return if en {
            format!("Battery is at {pct} percent, plugged in and not charging.")
        } else {
            format!("Baterai {pct} persen, tersambung daya dan tidak mengisi.")
        };
    }
    if let Some(secs) = st.remaining_secs {
        let mins = secs / 60;
        let hours = mins / 60;
        let rem_mins = mins % 60;
        let est = match (hours, rem_mins, en) {
            (0, m, true) if m > 0 => format!(", about {m} minutes left"),
            (0, m, false) if m > 0 => format!(", sekitar {m} menit lagi"),
            (h, 0, true) if h > 0 => format!(", about {h} hours left"),
            (h, 0, false) if h > 0 => format!(", sekitar {h} jam lagi"),
            (h, m, true) if h > 0 => format!(", about {h} hours {m} minutes left"),
            (h, m, false) if h > 0 => format!(", sekitar {h} jam {m} menit lagi"),
            _ => String::new(),
        };
        return if en {
            format!("Battery is at {pct} percent{est}.")
        } else {
            format!("Baterai {pct} persen{est}.")
        };
    }
    if en {
        format!("Battery is at {pct} percent, not charging.")
    } else {
        format!("Baterai {pct} persen, tidak sedang diisi daya.")
    }
}

/// Atur kecerahan layar ke persentase tertentu (`0..=100`).
/// Memakai WMI (`WmiMonitorBrightnessMethods`) untuk layar laptop, dengan cadangan
/// DDC/CI (`dxva2.dll`) untuk monitor eksternal.
#[cfg(windows)]
pub fn set_brightness(level: u8) -> Result<u8, String> {
    let target = level.min(100);
    if lcd_set_brightness(target).is_ok() {
        crate::overlay::show_brightness_hud(target);
        return Ok(target);
    }
    ddc_set_brightness(target)?;
    crate::overlay::show_brightness_hud(target);
    Ok(target)
}

/// Naikkan atau turunkan kecerahan layar sebesar `delta` persen (mis. `+15` atau `-15`).
#[cfg(windows)]
pub fn adjust_brightness(delta: i16) -> Result<u8, String> {
    if let Ok(next) = lcd_adjust_brightness(delta) {
        crate::overlay::show_brightness_hud(next);
        return Ok(next);
    }
    if let Ok(cur) = ddc_get_brightness() {
        let next = (i16::from(cur) + delta).clamp(0, 100) as u8;
        ddc_set_brightness(next)?;
        crate::overlay::show_brightness_hud(next);
        return Ok(next);
    }
    Err("Layar ini tidak mendukung pengaturan kecerahan otomatis.".into())
}

/// Fokuskan jendela aplikasi yang cocok (atau buka aplikasinya) saat toast notifikasi diklik.
#[cfg(windows)]
pub fn focus_or_launch_app(app_name: &str, primary_id: &str) {
    use windows_sys::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
        SetForegroundWindow, ShowWindow, SW_RESTORE,
    };

    struct Search {
        needles: Vec<String>,
        found: Option<HWND>,
    }

    let mut needles = Vec::new();
    let app_low = app_name.trim().to_ascii_lowercase();
    if !app_low.is_empty() {
        needles.push(app_low);
    }
    let pid_stem = primary_id
        .rsplit(['\\', '/', '!'])
        .next()
        .unwrap_or(primary_id)
        .trim_end_matches(".exe")
        .trim_end_matches(".EXE")
        .to_ascii_lowercase();
    if !pid_stem.is_empty() && !needles.contains(&pid_stem) {
        needles.push(pid_stem);
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lp: LPARAM) -> BOOL {
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let search = &mut *(lp as *mut Search);
        let mut title = [0u16; 256];
        let tlen = GetWindowTextW(hwnd, title.as_mut_ptr(), title.len() as i32);
        if tlen <= 0 {
            return 1;
        }
        let title_low = String::from_utf16_lossy(&title[..tlen as usize]).to_ascii_lowercase();
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let mut exe_low = String::new();
        if pid != 0 {
            let hproc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if !hproc.is_null() {
                let mut buf = [0u16; 512];
                let mut len = buf.len() as u32;
                if QueryFullProcessImageNameW(hproc, 0, buf.as_mut_ptr(), &mut len) != 0 {
                    let full = String::from_utf16_lossy(&buf[..len as usize]).to_ascii_lowercase();
                    exe_low = full
                        .rsplit('\\')
                        .next()
                        .unwrap_or(&full)
                        .trim_end_matches(".exe")
                        .to_string();
                }
                let _ = CloseHandle(hproc);
            }
        }
        if exe_low.contains("gogojarvis") {
            return 1;
        }
        if search
            .needles
            .iter()
            .any(|n| (!exe_low.is_empty() && exe_low.contains(n)) || title_low.contains(n))
        {
            search.found = Some(hwnd);
            return 0;
        }
        1
    }

    let mut search = Search {
        needles,
        found: None,
    };
    if !search.needles.is_empty() {
        // SAFETY: enumerasi jendela top-level dengan pointer struct `Search` lokal di stack.
        unsafe {
            EnumWindows(Some(enum_proc), (&mut search as *mut Search) as isize);
            if let Some(hwnd) = search.found {
                if IsIconic(hwnd) != 0 {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                }
                let _ = SetForegroundWindow(hwnd);
                return;
            }
        }
    }

    let safe_aumid = !primary_id.is_empty()
        && primary_id.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '!' | '-' | '\\' | ':' | ' ')
        });
    if safe_aumid && primary_id.contains('!') {
        let _ = shell_open(&format!("shell:AppsFolder\\{primary_id}"));
        return;
    }
    if let Some(app) = find_start_app(app_name) {
        let _ = open_start_app(&app);
    }
}

#[cfg(not(windows))]
pub fn focus_or_launch_app(_app_name: &str, _primary_id: &str) {}

#[cfg(not(windows))]
pub fn set_brightness(level: u8) -> Result<u8, String> {
    Ok(level.min(100))
}

#[cfg(not(windows))]
pub fn adjust_brightness(delta: i16) -> Result<u8, String> {
    Ok((50 + delta).clamp(0, 100) as u8)
}

#[cfg(windows)]
#[repr(C)]
struct DisplayBrightness {
    display_policy: u8,
    ac_brightness: u8,
    dc_brightness: u8,
}

#[cfg(windows)]
fn with_lcd_device<T>(
    f: impl FnOnce(windows_sys::Win32::Foundation::HANDLE) -> Result<T, String>,
) -> Result<T, String> {
    use windows_sys::Win32::Foundation::{
        CloseHandle, GENERIC_READ, GENERIC_WRITE, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };

    let path: Vec<u16> = "\\\\.\\LCD\0".encode_utf16().collect();
    // SAFETY: membuka device panel internal standar Windows (`\\.\LCD`) dan langsung menutupnya.
    unsafe {
        let handle = CreateFileW(
            path.as_ptr(),
            GENERIC_READ | GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_ATTRIBUTE_NORMAL,
            std::ptr::null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE || handle.is_null() {
            return Err("Perangkat \\\\.\\LCD tidak tersedia".into());
        }
        let res = f(handle);
        let _ = CloseHandle(handle);
        res
    }
}

#[cfg(windows)]
fn lcd_get_brightness(handle: windows_sys::Win32::Foundation::HANDLE) -> Result<u8, String> {
    use windows_sys::Win32::System::IO::DeviceIoControl;
    const IOCTL_VIDEO_QUERY_DISPLAY_BRIGHTNESS: u32 = 0x0023_0498;

    let mut db = DisplayBrightness {
        display_policy: 0,
        ac_brightness: 0,
        dc_brightness: 0,
    };
    let mut returned: u32 = 0;
    // SAFETY: `db` berukuran tepat `size_of::<DisplayBrightness>()` untuk IOCTL standar Windows.
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_VIDEO_QUERY_DISPLAY_BRIGHTNESS,
            std::ptr::null(),
            0,
            (&mut db as *mut DisplayBrightness).cast(),
            std::mem::size_of::<DisplayBrightness>() as u32,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err("Gagal membaca kecerahan lewat \\\\.\\LCD".into());
    }
    let val = if db.display_policy == 2 {
        db.dc_brightness
    } else {
        db.ac_brightness
    };
    Ok(val.min(100))
}

#[cfg(windows)]
fn lcd_set_brightness_handle(
    handle: windows_sys::Win32::Foundation::HANDLE,
    target: u8,
) -> Result<(), String> {
    use windows_sys::Win32::System::IO::DeviceIoControl;
    const IOCTL_VIDEO_SET_DISPLAY_BRIGHTNESS: u32 = 0x0023_049C;
    const DISPLAYPOLICY_BOTH: u8 = 0x03;

    let level = target.min(100);
    let db = DisplayBrightness {
        display_policy: DISPLAYPOLICY_BOTH,
        ac_brightness: level,
        dc_brightness: level,
    };
    let mut returned: u32 = 0;
    // SAFETY: `db` berukuran tepat `size_of::<DisplayBrightness>()` untuk IOCTL standar Windows.
    let ok = unsafe {
        DeviceIoControl(
            handle,
            IOCTL_VIDEO_SET_DISPLAY_BRIGHTNESS,
            (&db as *const DisplayBrightness).cast(),
            std::mem::size_of::<DisplayBrightness>() as u32,
            std::ptr::null_mut(),
            0,
            &mut returned,
            std::ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err("Gagal mengatur kecerahan layar lewat \\\\.\\LCD".into());
    }
    Ok(())
}

#[cfg(windows)]
fn lcd_adjust_brightness(delta: i16) -> Result<u8, String> {
    with_lcd_device(|handle| {
        let cur = lcd_get_brightness(handle)?;
        let next = (i16::from(cur) + delta).clamp(0, 100) as u8;
        lcd_set_brightness_handle(handle, next)?;
        Ok(next)
    })
}

#[cfg(windows)]
fn lcd_set_brightness(target: u8) -> Result<(), String> {
    with_lcd_device(|handle| lcd_set_brightness_handle(handle, target))
}

#[cfg(windows)]
fn with_primary_physical_monitor<T>(
    f: impl FnOnce(
        windows_sys::Win32::Foundation::HANDLE,
        windows_sys::Win32::Foundation::HMODULE,
    ) -> Result<T, String>,
) -> Result<T, String> {
    use windows_sys::Win32::Foundation::{FreeLibrary, HANDLE, POINT};
    use windows_sys::Win32::Graphics::Gdi::{MonitorFromPoint, HMONITOR, MONITOR_DEFAULTTOPRIMARY};
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    #[repr(C)]
    struct PhysicalMonitor {
        handle: HANDLE,
        desc: [u16; 128],
    }
    type GetCountFn = unsafe extern "system" fn(HMONITOR, *mut u32) -> i32;
    type GetListFn = unsafe extern "system" fn(HMONITOR, u32, *mut PhysicalMonitor) -> i32;
    type DestroyFn = unsafe extern "system" fn(u32, *mut PhysicalMonitor) -> i32;

    let dll: Vec<u16> = "dxva2.dll\0".encode_utf16().collect();
    // SAFETY: memanggil API DDC/CI standar `dxva2.dll` untuk monitor utama.
    unsafe {
        let lib = LoadLibraryW(dll.as_ptr());
        if lib.is_null() {
            return Err("dxva2.dll tidak tersedia".into());
        }
        let result = (|| -> Result<T, String> {
            let p_count = GetProcAddress(
                lib,
                c"GetNumberOfPhysicalMonitorsFromHMONITOR".as_ptr().cast(),
            )
            .ok_or("API monitor tidak ditemukan")?;
            let p_list = GetProcAddress(lib, c"GetPhysicalMonitorsFromHMONITOR".as_ptr().cast())
                .ok_or("API monitor tidak ditemukan")?;
            let p_destroy = GetProcAddress(lib, c"DestroyPhysicalMonitors".as_ptr().cast())
                .ok_or("API monitor tidak ditemukan")?;
            let get_count: GetCountFn =
                std::mem::transmute::<unsafe extern "system" fn() -> isize, GetCountFn>(p_count);
            let get_list: GetListFn =
                std::mem::transmute::<unsafe extern "system" fn() -> isize, GetListFn>(p_list);
            let destroy: DestroyFn =
                std::mem::transmute::<unsafe extern "system" fn() -> isize, DestroyFn>(p_destroy);

            let hmon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
            let mut count: u32 = 0;
            if get_count(hmon, &mut count) == 0 || count == 0 {
                return Err("Monitor fisik tidak ditemukan".into());
            }
            let mut mons: Vec<PhysicalMonitor> = (0..count)
                .map(|_| PhysicalMonitor {
                    handle: std::ptr::null_mut(),
                    desc: [0u16; 128],
                })
                .collect();
            if get_list(hmon, count, mons.as_mut_ptr()) == 0 {
                return Err("Monitor tidak mendukung DDC/CI".into());
            }
            let out = f(mons[0].handle, lib);
            let _ = destroy(count, mons.as_mut_ptr());
            out
        })();
        let _ = FreeLibrary(lib);
        result
    }
}

#[cfg(windows)]
fn ddc_get_brightness() -> Result<u8, String> {
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::LibraryLoader::GetProcAddress;
    type GetBrightnessFn = unsafe extern "system" fn(HANDLE, *mut u32, *mut u32, *mut u32) -> i32;

    with_primary_physical_monitor(|mon, lib| unsafe {
        let proc = GetProcAddress(lib, c"GetMonitorBrightness".as_ptr().cast())
            .ok_or("GetMonitorBrightness tidak ditemukan")?;
        let get_fn: GetBrightnessFn =
            std::mem::transmute::<unsafe extern "system" fn() -> isize, GetBrightnessFn>(proc);
        let (mut min_b, mut cur_b, mut max_b) = (0u32, 0u32, 0u32);
        if get_fn(mon, &mut min_b, &mut cur_b, &mut max_b) == 0 || max_b <= min_b {
            return Err("Monitor tidak mendukung pembacaan kecerahan".into());
        }
        let pct = ((cur_b.saturating_sub(min_b)) * 100) / (max_b - min_b);
        Ok(pct.min(100) as u8)
    })
}

#[cfg(windows)]
fn ddc_set_brightness(target: u8) -> Result<(), String> {
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::System::LibraryLoader::GetProcAddress;
    type GetBrightnessFn = unsafe extern "system" fn(HANDLE, *mut u32, *mut u32, *mut u32) -> i32;
    type SetBrightnessFn = unsafe extern "system" fn(HANDLE, u32) -> i32;

    with_primary_physical_monitor(|mon, lib| unsafe {
        let p_get = GetProcAddress(lib, c"GetMonitorBrightness".as_ptr().cast())
            .ok_or("GetMonitorBrightness tidak ditemukan")?;
        let p_set = GetProcAddress(lib, c"SetMonitorBrightness".as_ptr().cast())
            .ok_or("SetMonitorBrightness tidak ditemukan")?;
        let get_fn: GetBrightnessFn =
            std::mem::transmute::<unsafe extern "system" fn() -> isize, GetBrightnessFn>(p_get);
        let set_fn: SetBrightnessFn =
            std::mem::transmute::<unsafe extern "system" fn() -> isize, SetBrightnessFn>(p_set);
        let (mut min_b, mut cur_b, mut max_b) = (0u32, 0u32, 0u32);
        if get_fn(mon, &mut min_b, &mut cur_b, &mut max_b) == 0 || max_b <= min_b {
            return Err("Layar ini tidak mendukung pembacaan rentang kecerahan DDC/CI.".into());
        }
        let mapped = min_b + ((max_b - min_b) * u32::from(target.min(100))) / 100;
        if set_fn(mon, mapped) == 0 {
            return Err("Layar ini tidak mendukung pengaturan kecerahan otomatis.".into());
        }
        Ok(())
    })
}
#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str) -> StartApp {
        StartApp {
            name: name.into(),
            app_id: name.into(),
            path: None,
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
            app("Roblox Studio"),
            app("Roblox Player"),
            app("Watch_Dogs 2"),
            app("EA SPORTS FC™ 26"),
            app("Middle-earth™ Shadow of War™"),
            app("Internet Download Manager"),
            app("OBS Studio (64bit)"),
            app("Steam Support Center"),
            app("Steam"),
            app("EA Updater"),
            app("EA"),
        ];
        let name = |s| best_match(s, &apps).map(|a| a.name.as_str());
        assert_eq!(name("chrome"), Some("Google Chrome"));
        assert_eq!(name("spotify"), Some("Spotify"));
        assert_eq!(name("visual studio code"), Some("Visual Studio Code"));
        assert_eq!(name("vscode"), Some("Visual Studio Code"));
        assert_eq!(name("vs code"), Some("Visual Studio Code"));
        assert_eq!(name("idm"), Some("Internet Download Manager"));
        assert_eq!(name("roblox"), Some("Roblox Player"));
        assert_eq!(name("roblok"), Some("Roblox Player"));
        assert_eq!(name("roblox studio"), Some("Roblox Studio"));
        assert_eq!(name("watch dogs"), Some("Watch_Dogs 2"));
        assert_eq!(name("ea sports fc 26"), Some("EA SPORTS FC™ 26"));
        assert_eq!(name("shadow of war"), Some("Middle-earth™ Shadow of War™"));
        assert_eq!(name("obs"), Some("OBS Studio (64bit)"));
        assert_eq!(name("steam"), Some("Steam"));
        assert_eq!(name("ea"), Some("EA"));
        assert_eq!(name("kalkulator"), Some("Kalkulator"));
        assert_eq!(name("edge"), Some("Microsoft Edge"));
        assert_eq!(name("photoshop"), None);
    }

    #[test]
    fn merge_attaches_shortcut_path_and_adds_desktop_only_apps() {
        let base = vec![app("Discord")];
        let extras = vec![
            StartApp {
                name: "Discord".into(),
                app_id: String::new(),
                path: Some(r"C:\Users\Test\Desktop\Discord.lnk".into()),
            },
            StartApp {
                name: "Roblox Player".into(),
                app_id: String::new(),
                path: Some(r"C:\Users\Test\Desktop\Roblox Player.lnk".into()),
            },
        ];
        let merged = merge_apps(base, extras);
        assert_eq!(merged.len(), 2);
        assert!(merged[0].path.as_deref().is_some());
        assert_eq!(merged[1].name, "Roblox Player");

        // Simbol pembeda seperti Notepad vs Notepad++ tidak boleh tertukar.
        let sym = merge_apps(
            vec![app("Notepad")],
            vec![StartApp {
                name: "Notepad++".into(),
                app_id: String::new(),
                path: Some(r"C:\Users\Test\Desktop\Notepad++.lnk".into()),
            }],
        );
        assert_eq!(sym.len(), 2);
        assert!(sym[0].path.is_none());
        assert_eq!(
            best_match("notepad", &sym).map(|a| a.name.as_str()),
            Some("Notepad")
        );
        assert_eq!(
            best_match("notepad++", &sym).map(|a| a.name.as_str()),
            Some("Notepad++")
        );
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

    #[test]
    fn battery_flags_and_formatting() {
        assert_eq!(parse_battery_flags(255), (false, false));
        assert_eq!(parse_battery_flags(128), (true, false));
        assert_eq!(parse_battery_flags(8), (false, true));
        assert_eq!(parse_battery_flags(9), (false, true));

        let plugged_not_charging = BatteryStatus {
            percent: Some(80),
            charging: false,
            on_ac: true,
            no_battery: false,
            remaining_secs: None,
        };
        assert_eq!(
            format_battery(plugged_not_charging, false),
            "Baterai 80 persen, tersambung daya dan tidak mengisi."
        );
        assert_eq!(
            format_battery(plugged_not_charging, true),
            "Battery is at 80 percent, plugged in and not charging."
        );

        let charging = BatteryStatus {
            charging: true,
            ..plugged_not_charging
        };
        assert_eq!(
            format_battery(charging, false),
            "Baterai 80 persen, sedang diisi daya."
        );
        assert_eq!(
            format_battery(charging, true),
            "Battery is at 80 percent and charging."
        );

        let full = BatteryStatus {
            percent: Some(100),
            charging: false,
            on_ac: true,
            no_battery: false,
            remaining_secs: None,
        };
        assert_eq!(
            format_battery(full, false),
            "Baterai 100 persen, sudah penuh."
        );
    }
}
