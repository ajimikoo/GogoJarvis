//! Model, persistensi pin, deteksi aplikasi aktif, dan pengelola taskbar Windows untuk Mac Dock.

#![cfg_attr(not(windows), allow(dead_code))]

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use tauri::{AppHandle, Emitter, Manager};

use crate::commands::SETTINGS_EVENT;
use crate::settings::{
    DockGlass, DockSize, DockVisibility, IslandMonitor, Settings, SettingsStore,
};

const DOCK_FILE: &str = "dock.json";
#[cfg(not(windows))]
static TASKBAR_HIDDEN_FALLBACK: AtomicBool = AtomicBool::new(false);
#[cfg(windows)]
static TASKBAR_HIDDEN: AtomicBool = AtomicBool::new(false);
#[cfg(windows)]
static ORIG_TASKBAR_FLAGS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
#[cfg(windows)]
static TASKBAR_MARKER: OnceLock<PathBuf> = OnceLock::new();
#[cfg(windows)]
static TASKBAR_GATE: Mutex<()> = Mutex::new(());
static REVISION_GEN: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DockPin {
    pub id: String,
    pub name: String,
    pub target: String,
    pub icon_key: String,
    #[serde(default)]
    pub executable: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DockConfig {
    pub language: &'static str,
    pub enabled: bool,
    pub size: DockSize,
    pub magnification: bool,
    pub auto_hide: bool,
    pub glass: DockGlass,
    pub opacity: u8,
    pub blur: u8,
    pub hide_taskbar: bool,
    pub visibility: DockVisibility,
    pub monitor: IslandMonitor,
    pub show_start: bool,
    pub show_trash: bool,
}

impl From<&Settings> for DockConfig {
    fn from(s: &Settings) -> Self {
        Self {
            language: if s.language == "en" { "en" } else { "id" },
            enabled: s.dock_enabled,
            size: s.dock_size,
            magnification: s.dock_magnification,
            auto_hide: s.dock_auto_hide,
            glass: s.dock_glass,
            opacity: s.dock_opacity,
            blur: s.dock_blur,
            hide_taskbar: s.dock_hide_taskbar,
            visibility: s.dock_visibility,
            monitor: s.dock_monitor,
            show_start: s.dock_show_start,
            show_trash: s.dock_show_trash,
        }
    }
}

#[derive(Debug, Clone)]
pub enum DockItemKind {
    Start,
    App {
        id: String,
        target: String,

        hwnds: Vec<isize>,
        active: bool,
    },
    Trash {
        non_empty: bool,
    },
}

#[derive(Debug, Clone)]
pub struct DockItem {
    pub kind: DockItemKind,
    pub label: String,
    pub icon_key: String,
}

#[derive(Debug, Clone)]
pub struct DockSnapshot {
    pub config: DockConfig,
    pub items: Vec<DockItem>,
    pub divider_before: Vec<usize>,
    pub revision: u64,
}

#[derive(Debug, Clone)]
struct RunningApp {
    key: String,
    name: String,
    exe_path: String,
    hwnds: Vec<isize>,
    active: bool,
}

struct DockState {
    data_dir: Option<PathBuf>,
    app_handle: Option<AppHandle>,
    config: DockConfig,
    pins: Vec<DockPin>,
    running_order: Vec<String>,
    running_map: HashMap<String, RunningApp>,
    trash_non_empty: bool,
    items: Vec<DockItem>,
    divider_before: Vec<usize>,
    revision: u64,
}

impl Default for DockState {
    fn default() -> Self {
        Self {
            data_dir: None,
            app_handle: None,
            config: DockConfig {
                language: "id",
                enabled: false,
                size: DockSize::Auto,
                magnification: true,
                auto_hide: true,
                glass: DockGlass::Liquid,
                opacity: 68,
                blur: 70,
                hide_taskbar: true,
                visibility: DockVisibility::Smart,
                monitor: IslandMonitor::Primary,
                show_start: true,
                show_trash: true,
            },
            pins: Vec::new(),
            running_order: Vec::new(),
            running_map: HashMap::new(),
            trash_non_empty: false,
            items: Vec::new(),
            divider_before: Vec::new(),
            revision: 1,
        }
    }
}

static STATE: OnceLock<Mutex<DockState>> = OnceLock::new();
static POLL_STARTED: AtomicBool = AtomicBool::new(false);
static POLL_STOP: AtomicBool = AtomicBool::new(false);
static POLL_SIGNAL: OnceLock<(Mutex<bool>, Condvar)> = OnceLock::new();

fn state() -> &'static Mutex<DockState> {
    STATE.get_or_init(|| Mutex::new(DockState::default()))
}

fn poll_signal() -> &'static (Mutex<bool>, Condvar) {
    POLL_SIGNAL.get_or_init(|| (Mutex::new(false), Condvar::new()))
}

fn notify_poller() {
    let (lock, cv) = poll_signal();
    if let Ok(mut pending) = lock.lock() {
        *pending = true;
        cv.notify_all();
    }
}

pub fn request_refresh() {
    notify_poller();
}

pub fn wake() {
    #[cfg(windows)]
    crate::dock_view::wake();
}

/// Daftarkan folder data (`%LOCALAPPDATA%\id.gogojarvis.app`) dan muat daftar aplikasi tersemat.
pub fn init(data_dir: PathBuf) {
    #[cfg(windows)]
    {
        let _ = TASKBAR_MARKER.set(data_dir.join("dock-taskbar-hidden"));
        set_taskbar_hidden(false);
    }
    let pins = load_or_seed_pins(&data_dir);
    let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
    guard.data_dir = Some(data_dir);
    guard.pins = pins;
    rebuild_items(&mut guard);
}

#[cfg(windows)]
fn start_poller() {
    use std::time::{Duration, Instant};
    if POLL_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    POLL_STOP.store(false, Ordering::SeqCst);
    let spawned = std::thread::Builder::new()
        .name("jarvis-dock-poll".into())
        .spawn(|| {
            let (lock, cv) = poll_signal();
            let mut last_assert = Instant::now();
            let mut last_pin_sync = None;
            while !POLL_STOP.load(Ordering::Acquire) {
                let (enabled, hide_taskbar) = state()
                    .lock()
                    .map(|g| (g.config.enabled, g.config.hide_taskbar))
                    .unwrap_or((false, true));
                if enabled {
                    if last_pin_sync.map_or(true, |last: Instant| {
                        last.elapsed() >= Duration::from_secs(2)
                    }) {
                        import_taskbar_pins();
                        last_pin_sync = Some(Instant::now());
                    }
                    if refresh_live_state() {
                        wake();
                    }
                    if hide_taskbar && last_assert.elapsed() >= Duration::from_millis(1800) {
                        last_assert = Instant::now();
                        assert_taskbar_hidden_if_needed();
                    }
                }
                if !enabled {
                    last_pin_sync = None;
                }
                let wait_dur = if enabled {
                    Duration::from_millis(450)
                } else {
                    Duration::from_secs(30)
                };
                if let Ok(mut pending) = lock.lock() {
                    if !*pending && !POLL_STOP.load(Ordering::Acquire) {
                        let (guard, _) = cv
                            .wait_timeout(pending, wait_dur)
                            .unwrap_or_else(|e| e.into_inner());
                        pending = guard;
                    }
                    *pending = false;
                }
            }
            POLL_STARTED.store(false, Ordering::SeqCst);
        });
    if spawned.is_err() {
        POLL_STARTED.store(false, Ordering::SeqCst);
    }
}

/// Mulai pengelola Dock dan jalankan jendela native Windows bila tersedia.
pub fn start(app: &AppHandle, settings: &Settings) {
    {
        let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
        guard.app_handle = Some(app.clone());
        guard.config = DockConfig::from(settings);
        rebuild_items(&mut guard);
    }
    sync_taskbar();
    #[cfg(windows)]
    {
        refresh_live_state();
        start_poller();
        crate::dock_view::ensure_started();
    }
    wake();
}

/// Terapkan perubahan pengaturan Dock dan aktif/nonaktifkan taskbar Windows secara sinkron.
pub fn apply_settings(settings: &Settings) {
    let next = DockConfig::from(settings);
    let changed = {
        let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
        if guard.config == next {
            false
        } else {
            let item_toggles_changed = guard.config.show_start != next.show_start
                || guard.config.show_trash != next.show_trash;
            guard.config = next;
            if item_toggles_changed {
                rebuild_items(&mut guard);
            } else {
                guard.revision = REVISION_GEN.fetch_add(1, Ordering::Relaxed) + 1;
            }
            true
        }
    };
    sync_taskbar();
    if changed {
        notify_poller();
        wake();
    }
}

/// Tutup pengelola Dock dan pastikan taskbar Windows selalu pulih saat aplikasi keluar.
pub fn shutdown() {
    POLL_STOP.store(true, Ordering::SeqCst);
    notify_poller();
    #[cfg(windows)]
    crate::dock_view::stop();
    set_taskbar_hidden(false);
}

pub fn snapshot() -> DockSnapshot {
    let guard = state().lock().unwrap_or_else(|e| e.into_inner());
    DockSnapshot {
        config: guard.config,
        items: guard.items.clone(),
        divider_before: guard.divider_before.clone(),
        revision: guard.revision,
    }
}

pub fn refresh_live_state() -> bool {
    let apps = enumerate_running_apps();
    let non_empty = is_trash_non_empty();

    let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
    let mut changed = guard.trash_non_empty != non_empty;
    guard.trash_non_empty = non_empty;

    let mut new_map: HashMap<String, RunningApp> = HashMap::new();
    for app in apps {
        new_map.insert(app.key.clone(), app);
    }

    // Pertahankan urutan stabil untuk aplikasi berjalan yang belum tersemat.
    let old_order = std::mem::take(&mut guard.running_order);
    let mut next_order: Vec<String> = old_order
        .into_iter()
        .filter(|k| new_map.contains_key(k))
        .collect();
    let mut extras: Vec<String> = new_map
        .keys()
        .filter(|k| !next_order.contains(k))
        .cloned()
        .collect();
    extras.sort();
    next_order.extend(extras);

    if !running_maps_equal(&guard.running_map, &new_map) {
        changed = true;
    }
    guard.running_order = next_order;
    guard.running_map = new_map;
    if changed {
        rebuild_items(&mut guard);
    }
    changed
}

fn running_maps_equal(a: &HashMap<String, RunningApp>, b: &HashMap<String, RunningApp>) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.iter().all(|(k, va)| {
        b.get(k)
            .is_some_and(|vb| va.active == vb.active && va.hwnds == vb.hwnds && va.name == vb.name)
    })
}

fn is_explorer_target(target: &str, label: &str) -> bool {
    let stem = Path::new(target)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    ["explorer", "file explorer", "penjelajah file"]
        .iter()
        .any(|name| stem.eq_ignore_ascii_case(name) || label.eq_ignore_ascii_case(name))
}

fn pin_matches_running(pin: &DockPin, app: &RunningApp) -> bool {
    let target_l = pin.target.to_ascii_lowercase();
    let exe_l = app.exe_path.to_ascii_lowercase();
    if target_l == exe_l
        || pin
            .executable
            .as_ref()
            .is_some_and(|exe| exe.eq_ignore_ascii_case(&exe_l))
        || pin.id == app.key
    {
        return true;
    }
    let exe_stem = Path::new(&app.exe_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let target_stem = Path::new(&pin.target)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let pin_name = pin.name.trim().to_ascii_lowercase();
    if exe_stem.is_empty() {
        return false;
    }
    if target_stem == exe_stem || pin_name == exe_stem {
        return true;
    }
    let alias_match = match exe_stem.as_str() {
        "msedge" => pin_name.contains("edge"),
        "chrome" => pin_name.contains("chrome"),
        "firefox" => pin_name.contains("firefox"),
        "code" => pin_name.contains("visual studio code") || pin_name == "vs code",
        "explorer" => pin_name.contains("explorer"),
        "windowsterminal" | "wt" => pin_name.contains("terminal"),
        "systemsettings" => pin_name.contains("settings") || pin_name.contains("pengaturan"),
        _ => false,
    };
    if alias_match {
        return true;
    }
    let compact = |value: &str| {
        value
            .chars()
            .filter(|c| c.is_alphanumeric())
            .collect::<String>()
    };
    let exe_compact = compact(&exe_stem);
    let stable_name = pin_name.strip_suffix(" (beta)").unwrap_or(&pin_name);
    if !exe_compact.is_empty() && compact(stable_name) == exe_compact {
        return true;
    }
    (exe_stem.len() >= 4 && pin_name.contains(&exe_stem))
        || (pin_name.len() >= 4 && exe_stem.contains(&pin_name))
}

fn rebuild_items(state: &mut DockState) {
    let mut items = Vec::with_capacity(state.pins.len() + state.running_order.len() + 4);
    let mut matched_running: Vec<String> = Vec::new();

    if state.config.show_start {
        // Tombol Start Windows 11 di paling kiri seperti referensi.
        items.push(DockItem {
            kind: DockItemKind::Start,
            label: "Start".to_string(),
            icon_key: String::new(),
        });
    }

    for pin in &state.pins {
        let matched = state
            .running_order
            .iter()
            .filter_map(|k| state.running_map.get(k))
            .find(|app| !matched_running.contains(&app.key) && pin_matches_running(pin, app));
        let (hwnds, active) = if let Some(app) = matched {
            matched_running.push(app.key.clone());
            (app.hwnds.clone(), app.active)
        } else {
            (Vec::new(), false)
        };
        items.push(DockItem {
            kind: DockItemKind::App {
                id: pin.id.clone(),
                target: pin.target.clone(),

                hwnds,
                active,
            },
            label: pin.name.clone(),
            icon_key: pin.icon_key.clone(),
        });
    }

    let running_start = items.len();
    for key in &state.running_order {
        if matched_running.contains(key) {
            continue;
        }
        if let Some(app) = state.running_map.get(key) {
            items.push(DockItem {
                kind: DockItemKind::App {
                    id: app.key.clone(),
                    target: app.exe_path.clone(),

                    hwnds: app.hwnds.clone(),
                    active: app.active,
                },
                label: app.name.clone(),
                icon_key: app.exe_path.clone(),
            });
        }
    }

    let mut divider_before = Vec::new();
    let pin_start = usize::from(state.config.show_start);
    if running_start > pin_start && running_start < items.len() {
        divider_before.push(running_start);
    }
    let special_start = items.len();
    if special_start > 0 && state.config.show_trash {
        divider_before.push(special_start);
    }
    if state.config.show_trash {
        items.push(DockItem {
            kind: DockItemKind::Trash {
                non_empty: state.trash_non_empty,
            },
            label: "Recycle Bin".to_string(),
            icon_key: "shell:RecycleBinFolder".to_string(),
        });
    }

    state.items = items;
    state.divider_before = divider_before;
    state.revision = REVISION_GEN.fetch_add(1, Ordering::Relaxed) + 1;
}

/// Klik kiri pada item Dock. Mengembalikan `true` bila meluncurkan aplikasi baru (untuk animasi pantulan).
pub fn activate_item(index: usize) -> bool {
    let item = {
        let guard = state().lock().unwrap_or_else(|e| e.into_inner());
        guard.items.get(index).cloned()
    };
    let Some(item) = item else {
        return false;
    };
    activate_snapshot_item(item)
}

pub fn activate_snapshot_item(item: DockItem) -> bool {
    match item.kind {
        DockItemKind::Start => {
            open_start_menu();
            false
        }
        DockItemKind::App {
            target, hwnds, id, ..
        } => {
            let explorer = is_explorer_target(&target, &item.label);
            let mut hwnds: Vec<_> = hwnds
                .into_iter()
                .filter(|&hwnd| window_exists(hwnd))
                .collect();
            if explorer {
                let windows = explorer_windows();
                if !windows.is_empty() {
                    hwnds = windows;
                }
            }
            if hwnds.is_empty() {
                let pin = DockPin {
                    id,
                    name: item.label.clone(),
                    target: target.clone(),
                    icon_key: item.icon_key,
                    executable: shortcut_executable(Path::new(&target)),
                };
                hwnds = enumerate_running_apps()
                    .into_iter()
                    .filter(|app| pin_matches_running(&pin, app))
                    .flat_map(|app| app.hwnds)
                    .collect();
            }
            if hwnds.is_empty() {
                if let Err(e) = crate::hands::system::shell_open(&target) {
                    log::warn!("gagal membuka item dock “{}”: {e}", item.label);
                    return false;
                }
                request_refresh();
                return true;
            }
            focus_or_cycle_windows(&hwnds);
            request_refresh();
            false
        }
        DockItemKind::Trash { .. } => {
            if let Err(e) = crate::hands::system::shell_open("shell:RecycleBinFolder") {
                log::warn!("gagal membuka Recycle Bin: {e}");
            }
            false
        }
    }
}

pub fn launch_new_window(index: usize) -> bool {
    let item = {
        let guard = state().lock().unwrap_or_else(|e| e.into_inner());
        guard.items.get(index).cloned()
    };
    let Some(item) = item else {
        return false;
    };
    match item.kind {
        DockItemKind::App { target, .. } => {
            if let Err(e) = crate::hands::system::shell_open(&target) {
                log::warn!("gagal membuka jendela baru “{}”: {e}", item.label);
                return false;
            }
            true
        }
        _ => activate_item(index),
    }
}

pub fn close_app(index: usize) {
    let hwnds = {
        let guard = state().lock().unwrap_or_else(|e| e.into_inner());
        match guard.items.get(index) {
            Some(DockItem {
                kind: DockItemKind::App { hwnds, .. },
                ..
            }) => hwnds.clone(),
            _ => Vec::new(),
        }
    };
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
        for h in hwnds {
            // SAFETY: mengirim WM_CLOSE untuk menutup jendela secara sopan.
            unsafe {
                let _ = PostMessageW(h as HWND, WM_CLOSE, 0, 0);
            }
        }
    }
    #[cfg(not(windows))]
    let _ = hwnds;
}

pub fn minimize_app(index: usize) {
    let hwnds = {
        let guard = state().lock().unwrap_or_else(|e| e.into_inner());
        match guard.items.get(index) {
            Some(DockItem {
                kind: DockItemKind::App { hwnds, .. },
                ..
            }) => hwnds.clone(),
            _ => Vec::new(),
        }
    };
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_MINIMIZE};
        for h in hwnds {
            // SAFETY: meminimalkan jendela aplikasi yang dipilih di Dock.
            unsafe {
                let _ = ShowWindow(h as HWND, SW_MINIMIZE);
            }
        }
    }
    #[cfg(not(windows))]
    let _ = hwnds;
    request_refresh();
}

pub fn open_start_menu() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            keybd_event, KEYEVENTF_KEYUP, VK_LWIN,
        };
        // SAFETY: mensimulasikan ketukan tombol Win kiri untuk membuka Start Menu Windows.
        unsafe {
            keybd_event(VK_LWIN as u8, 0, 0, 0);
            keybd_event(VK_LWIN as u8, 0, KEYEVENTF_KEYUP, 0);
        }
    }
}

pub fn empty_trash(owner_hwnd: isize) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::HWND;
        use windows_sys::Win32::UI::Shell::SHEmptyRecycleBinW;
        // SAFETY: memanggil dialog konfirmasi native Windows untuk mengosongkan Recycle Bin.
        unsafe {
            let _ = SHEmptyRecycleBinW(owner_hwnd as HWND, std::ptr::null(), 0);
        }
        refresh_live_state();
        wake();
    }
    #[cfg(not(windows))]
    let _ = owner_hwnd;
}

pub fn open_dock_settings() {
    let app = {
        let guard = state().lock().unwrap_or_else(|e| e.into_inner());
        guard.app_handle.clone()
    };
    if let Some(app) = app {
        crate::windows::show_settings(&app);
    }
}

pub fn set_enabled_from_ui(enabled: bool) {
    let app = {
        let guard = state().lock().unwrap_or_else(|e| e.into_inner());
        guard.app_handle.clone()
    };
    let Some(app) = app else {
        set_taskbar_hidden(enabled);
        return;
    };
    let store = app.state::<SettingsStore>();
    match store.update(|s| s.dock_enabled = enabled) {
        Ok(saved) => {
            apply_settings(&saved);
            crate::tray::reflect_dock(&app);
            let _ = app.emit(SETTINGS_EVENT, &saved);
        }
        Err(e) => {
            log::warn!("gagal mengubah status dock: {e}");
        }
    }
}

// ------------------------------------------------ Pengelola Taskbar Windows (Kritis)

#[cfg(windows)]
fn taskbar_hwnds() -> Vec<windows_sys::Win32::Foundation::HWND> {
    use windows::core::w;
    use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowExW, FindWindowW};

    let mut out = Vec::new();
    // SAFETY: literal UTF-16 statis berakhiran nol; handle dipakai segera di thread ini.
    unsafe {
        let primary = FindWindowW(w!("Shell_TrayWnd").as_ptr(), std::ptr::null());
        if !primary.is_null() {
            out.push(primary);
        }
        let sec_class = w!("Shell_SecondaryTrayWnd").as_ptr();
        let mut after = std::ptr::null_mut();
        loop {
            let h = FindWindowExW(std::ptr::null_mut(), after, sec_class, std::ptr::null());
            if h.is_null() {
                break;
            }
            out.push(h);
            after = h;
        }
    }
    out
}

pub fn sync_taskbar() {
    let state = state().lock().unwrap_or_else(|e| e.into_inner());
    #[cfg(windows)]
    let native_ready = crate::dock_view::renderer_ready();
    #[cfg(not(windows))]
    let native_ready = false;
    set_taskbar_hidden(
        native_ready
            && !POLL_STOP.load(Ordering::Acquire)
            && state.config.enabled
            && state.config.hide_taskbar,
    );
}

/// Sembunyikan atau pulihkan taskbar Windows (beserta mode auto-hide AppBar agar ruang layar terpakai).
#[cfg(windows)]
pub fn set_taskbar_hidden(hide: bool) {
    use windows_sys::Win32::UI::Shell::{
        SHAppBarMessage, ABM_GETSTATE, ABM_SETSTATE, ABS_AUTOHIDE, APPBARDATA,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SetWindowPos, ShowWindow, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        SWP_NOZORDER, SW_HIDE,
    };

    let _gate = TASKBAR_GATE.lock().unwrap_or_else(|e| e.into_inner());
    let Some(marker) = TASKBAR_MARKER.get() else {
        return;
    };
    if !hide {
        if taskbar_hwnds().is_empty() {
            return;
        }
        if let Ok(saved) = std::fs::read_to_string(marker) {
            if let Ok(flags) = saved.trim().parse::<usize>() {
                ORIG_TASKBAR_FLAGS.store(flags, Ordering::SeqCst);
                TASKBAR_HIDDEN.store(true, Ordering::SeqCst);
            }
        }
        restore_taskbar_emergency();
        if let Err(e) = std::fs::remove_file(marker) {
            if e.kind() != std::io::ErrorKind::NotFound {
                log::warn!("Dock recovery marker: {e}");
            }
        }
        return;
    }
    let windows = taskbar_hwnds();
    if windows.is_empty() {
        return;
    }

    // SAFETY: APPBARDATA dan handle taskbar valid di Windows saat ini.
    unsafe {
        let mut abd: APPBARDATA = std::mem::zeroed();
        abd.cbSize = std::mem::size_of::<APPBARDATA>() as u32;
        if !TASKBAR_HIDDEN.load(Ordering::SeqCst) {
            let cur = SHAppBarMessage(ABM_GETSTATE, &mut abd);
            let recovery = (|| -> std::io::Result<()> {
                use std::io::Write;
                if let Some(parent) = marker.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let temp = marker.with_extension("tmp");
                let mut file = std::fs::File::create(&temp)?;
                write!(file, "{cur}")?;
                file.sync_all()?;
                std::fs::rename(temp, marker)
            })();
            if let Err(e) = recovery {
                log::warn!(
                    "Dock left taskbar visible because recovery state could not be saved: {e}"
                );
                return;
            }
            ORIG_TASKBAR_FLAGS.store(cur, Ordering::SeqCst);
            TASKBAR_HIDDEN.store(true, Ordering::SeqCst);
        }
        abd.lParam = ABS_AUTOHIDE as isize;
        let _ = SHAppBarMessage(ABM_SETSTATE, &mut abd);

        for hwnd in windows {
            let _ = ShowWindow(hwnd, SW_HIDE);
            let _ = SetWindowPos(
                hwnd,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }
}

#[cfg(not(windows))]
pub fn set_taskbar_hidden(hide: bool) {
    TASKBAR_HIDDEN_FALLBACK.store(hide, Ordering::Relaxed);
}

/// Pastikan taskbar Windows tetap tersembunyi bila explorer.exe baru dimulai ulang saat Dock aktif.
#[cfg(windows)]
pub fn assert_taskbar_hidden_if_needed() {
    use windows_sys::Win32::UI::WindowsAndMessaging::IsWindowVisible;
    if TASKBAR_HIDDEN.load(Ordering::Relaxed)
        && !POLL_STOP.load(Ordering::Acquire)
        && taskbar_hwnds()
            .iter()
            .any(|&hwnd| unsafe { IsWindowVisible(hwnd) != 0 })
    {
        let guard = state().lock().unwrap_or_else(|e| e.into_inner());
        if guard.config.enabled && guard.config.hide_taskbar {
            set_taskbar_hidden(true);
        }
    }
}

/// Pemulihan taskbar darurat tanpa alokasi heap dan tanpa mutex:
/// aman dipanggil dari panic hook, SEH crash handler, Shutdown, dan saat mematikan Dock.
#[cfg(windows)]
pub fn restore_taskbar_emergency() {
    use windows::core::w;
    use windows_sys::Win32::UI::Shell::{SHAppBarMessage, ABM_SETSTATE, APPBARDATA};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowExW, FindWindowW, SetWindowPos, ShowWindow, SWP_FRAMECHANGED, SWP_NOACTIVATE,
        SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SW_SHOW,
    };

    if !TASKBAR_HIDDEN.swap(false, Ordering::SeqCst) {
        return;
    }
    // SAFETY: bebas alokasi dan bebas kunci; menggunakan literal UTF-16 statis.
    unsafe {
        let mut abd: APPBARDATA = std::mem::zeroed();
        abd.cbSize = std::mem::size_of::<APPBARDATA>() as u32;
        abd.lParam = ORIG_TASKBAR_FLAGS.load(Ordering::SeqCst) as isize;
        let _ = SHAppBarMessage(ABM_SETSTATE, &mut abd);

        let primary = FindWindowW(w!("Shell_TrayWnd").as_ptr(), std::ptr::null());
        if !primary.is_null() {
            let _ = ShowWindow(primary, SW_SHOW);
            let _ = SetWindowPos(
                primary,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
        let sec_class = w!("Shell_SecondaryTrayWnd").as_ptr();
        let mut after = std::ptr::null_mut();
        for _ in 0..16 {
            let h = FindWindowExW(std::ptr::null_mut(), after, sec_class, std::ptr::null());
            if h.is_null() {
                break;
            }
            let _ = ShowWindow(h, SW_SHOW);
            let _ = SetWindowPos(
                h,
                std::ptr::null_mut(),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
            after = h;
        }
    }
}

#[cfg(not(windows))]
pub fn restore_taskbar_emergency() {
    TASKBAR_HIDDEN_FALLBACK.store(false, Ordering::Relaxed);
}

// ------------------------------------------------ Enumerasi Jendela & Pembantu OS

#[cfg(windows)]
fn enumerate_running_apps() -> Vec<RunningApp> {
    use std::ffi::c_void;
    use windows_sys::Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM, RECT};
    use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, GetForegroundWindow, GetWindow, GetWindowLongPtrW,
        GetWindowRect, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
        IsWindowVisible, GWL_EXSTYLE, GW_OWNER, WS_EX_APPWINDOW, WS_EX_TOOLWINDOW,
    };

    struct Collected {
        hwnd: HWND,
        pid: u32,
        title: String,
    }

    unsafe extern "system" fn collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;
        if (ex & WS_EX_TOOLWINDOW) != 0 && (ex & WS_EX_APPWINDOW) == 0 {
            return 1;
        }
        if !GetWindow(hwnd, GW_OWNER).is_null() && (ex & WS_EX_APPWINDOW) == 0 {
            return 1;
        }
        let mut cloaked: u32 = 0;
        let rc = DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED as u32,
            (&mut cloaked as *mut u32).cast::<c_void>(),
            std::mem::size_of::<u32>() as u32,
        );
        if rc == 0 && cloaked != 0 {
            return 1;
        }
        let mut rect = RECT {
            left: 0,
            top: 0,
            right: 0,
            bottom: 0,
        };
        if GetWindowRect(hwnd, &mut rect) == 0
            || (rect.right - rect.left) < 40
            || (rect.bottom - rect.top) < 40
        {
            return 1;
        }
        let mut class = [0u16; 64];
        let cn = GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32);
        let class_name = String::from_utf16_lossy(&class[..cn.max(0) as usize]);
        if matches!(
            class_name.as_str(),
            "Progman"
                | "WorkerW"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
                | "Windows.UI.Core.CoreWindow"
                | "ApplicationFrameWindow"
                | "GogoJarvisIsland"
                | "GogoJarvisDockIcons"
                | "GogoJarvisDockBackdrop"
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
        if title.trim().is_empty() {
            return 1;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 {
            return 1;
        }
        let out = &mut *(lparam as *mut Vec<Collected>);
        out.push(Collected { hwnd, pid, title });
        1
    }

    let mut list: Vec<Collected> = Vec::new();
    let fg: isize;
    // SAFETY: EnumWindows hanya mengakses `list` milik stack ini sampai selesai.
    unsafe {
        EnumWindows(Some(collect), &mut list as *mut Vec<Collected> as LPARAM);
        fg = GetForegroundWindow() as isize;
    }

    let mut by_key: HashMap<String, RunningApp> = HashMap::new();

    for item in list {
        // SAFETY: OpenProcess hanya membaca path exe lalu ditutup.
        let exe_path = unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, item.pid);
            if h.is_null() {
                continue;
            }
            let mut buf = [0u16; 520];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, buf.as_mut_ptr(), &mut len);
            CloseHandle(h);
            if ok == 0 {
                continue;
            }
            String::from_utf16_lossy(&buf[..len as usize])
        };
        let key = exe_path.to_ascii_lowercase();
        let friendly = friendly_app_label(&exe_path, &item.title);
        let hwnd_val = item.hwnd as isize;
        let entry = by_key.entry(key.clone()).or_insert_with(|| RunningApp {
            key,
            name: friendly,
            exe_path,
            hwnds: Vec::new(),
            active: false,
        });
        entry.hwnds.push(hwnd_val);
        if hwnd_val == fg {
            entry.active = true;
        }
    }

    by_key.into_values().collect()
}

#[cfg(not(windows))]
fn enumerate_running_apps() -> Vec<RunningApp> {
    Vec::new()
}

#[cfg(windows)]
fn explorer_windows() -> Vec<isize> {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetClassNameW, IsWindowVisible,
    };
    unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> BOOL {
        if IsWindowVisible(hwnd) != 0 {
            let mut name = [0u16; 48];
            let len = GetClassNameW(hwnd, name.as_mut_ptr(), name.len() as i32).max(0) as usize;
            if matches!(
                String::from_utf16_lossy(&name[..len]).as_str(),
                "CabinetWClass" | "ExploreWClass"
            ) {
                (*(data as *mut Vec<isize>)).push(hwnd as isize);
            }
        }
        1
    }
    let mut windows = Vec::<isize>::new();
    // SAFETY: EnumWindows uses the vector only during synchronous enumeration.
    unsafe {
        EnumWindows(Some(collect), (&mut windows as *mut Vec<isize>) as LPARAM);
    }
    windows
}

#[cfg(not(windows))]
fn explorer_windows() -> Vec<isize> {
    Vec::new()
}

#[cfg(windows)]
fn window_exists(hwnd: isize) -> bool {
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::IsWindow(hwnd as _) != 0 }
}

#[cfg(not(windows))]
fn window_exists(_: isize) -> bool {
    false
}

#[cfg(windows)]
fn focus_or_cycle_windows(hwnds: &[isize]) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{keybd_event, KEYEVENTF_KEYUP};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, IsIconic, SetForegroundWindow, ShowWindow, SW_MINIMIZE, SW_RESTORE,
    };

    if hwnds.is_empty() {
        return;
    }
    // SAFETY: manipulasi fokus/minimize hanya untuk HWND jendela aplikasi nyata.
    unsafe {
        let fg = GetForegroundWindow() as isize;
        let target = if let Some(pos) = hwnds.iter().position(|&h| h == fg) {
            if hwnds.len() == 1 {
                let _ = ShowWindow(fg as HWND, SW_MINIMIZE);
                return;
            }
            hwnds[(pos + 1) % hwnds.len()]
        } else {
            hwnds[0]
        };
        let hwnd = target as HWND;
        if IsIconic(hwnd) != 0 {
            let _ = ShowWindow(hwnd, SW_RESTORE);
        }
        // Trik standar Windows agar SetForegroundWindow berhasil dari jendela non-aktif.
        keybd_event(0, 0, 0, 0);
        keybd_event(0, 0, KEYEVENTF_KEYUP, 0);
        let _ = SetForegroundWindow(hwnd);
    }
}

#[cfg(not(windows))]
fn focus_or_cycle_windows(_hwnds: &[isize]) {}

#[cfg(windows)]
fn is_trash_non_empty() -> bool {
    use windows_sys::Win32::UI::Shell::{SHQueryRecycleBinW, SHQUERYRBINFO};

    // SAFETY: struct diinisialisasi ukuran cbSize dengan nol di semua field lain.
    unsafe {
        let mut info: SHQUERYRBINFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<SHQUERYRBINFO>() as u32;
        SHQueryRecycleBinW(std::ptr::null(), &mut info) == 0 && info.i64NumItems > 0
    }
}

#[cfg(not(windows))]
fn is_trash_non_empty() -> bool {
    false
}

fn friendly_app_label(exe_path: &str, window_title: &str) -> String {
    let stem = Path::new(exe_path)
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .trim();
    match stem.to_ascii_lowercase().as_str() {
        "msedge" => "Microsoft Edge".into(),
        "chrome" => "Google Chrome".into(),
        "firefox" => "Firefox".into(),
        "code" => "Visual Studio Code".into(),
        "explorer" => "File Explorer".into(),
        "windowsterminal" | "wt" => "Terminal".into(),
        "notepad" => "Notepad".into(),
        "gogojarvis" => "GogoJarvis".into(),
        "" => window_title.chars().take(32).collect(),
        _ => {
            let mut chars = stem.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => window_title.to_string(),
            }
        }
    }
}

fn load_or_seed_pins(data_dir: &Path) -> Vec<DockPin> {
    let path = data_dir.join(DOCK_FILE);
    if let Ok(raw) = std::fs::read_to_string(&path) {
        if let Ok(pins) = serde_json::from_str::<Vec<DockPin>>(&raw) {
            if !pins.is_empty() {
                return pins;
            }
        }
    }
    let seeded = seed_default_pins();
    save_pins(data_dir, &seeded);
    seeded
}

fn save_pins(data_dir: &Path, pins: &[DockPin]) {
    if let Err(e) = std::fs::create_dir_all(data_dir) {
        log::warn!("gagal membuat folder dock: {e}");
        return;
    }
    let path = data_dir.join(DOCK_FILE);
    let tmp = path.with_extension("json.tmp");
    if let Ok(json) = serde_json::to_string_pretty(pins) {
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
}

fn taskbar_pin_rank(favorites: &[u8], filename: &str) -> Option<usize> {
    let needle: Vec<u8> = filename.encode_utf16().flat_map(u16::to_le_bytes).collect();
    if needle.is_empty() {
        return None;
    }
    favorites
        .windows(needle.len())
        .position(|bytes| bytes == needle)
}

#[cfg(windows)]
fn taskbar_favorites() -> Option<Vec<u8>> {
    use windows::core::w;
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{
        RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_BINARY,
    };
    let key = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Taskband");
    let name = w!("Favorites");
    let mut size = 0;
    let mut get = |data| unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_BINARY,
            std::ptr::null_mut(),
            data,
            &mut size,
        )
    };
    if get(std::ptr::null_mut()) != ERROR_SUCCESS {
        return None;
    }
    // Bound shell data before allocating. Retry the next scan if it changes mid-read.
    if size == 0 || size > 1024 * 1024 {
        return None;
    }
    let mut bytes = vec![0u8; size as usize];
    if unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_BINARY,
            std::ptr::null_mut(),
            bytes.as_mut_ptr().cast(),
            &mut size,
        )
    } != ERROR_SUCCESS
    {
        return None;
    }
    bytes.truncate(size as usize);
    Some(bytes)
}

#[cfg(not(windows))]
fn taskbar_favorites() -> Option<Vec<u8>> {
    None
}

#[cfg(windows)]
fn shortcut_executable(path: &Path) -> Option<String> {
    use std::os::windows::ffi::OsStrExt;
    use windows::core::{Interface, PCWSTR};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED, STGM_READ,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

    // SAFETY: COM objects and UTF-16 buffers stay on this thread; no shortcut is executed.
    unsafe {
        let initialized = CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok();
        let result = (|| {
            let link: IShellLinkW =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
            let wide: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
            link.cast::<IPersistFile>()
                .ok()?
                .Load(PCWSTR(wide.as_ptr()), STGM_READ)
                .ok()?;
            let mut target = [0u16; 1024];
            link.GetPath(&mut target, std::ptr::null_mut(), 0).ok()?;
            let end = target.iter().position(|&c| c == 0)?;
            let exe = String::from_utf16(&target[..end]).ok()?;
            Path::new(&exe)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("exe"))
                .then_some(exe)
        })();
        if initialized {
            CoUninitialize();
        }
        result
    }
}
#[cfg(not(windows))]
fn shortcut_executable(_: &Path) -> Option<String> {
    None
}

fn read_taskbar_shortcuts() -> Option<Vec<DockPin>> {
    let dir = PathBuf::from(std::env::var_os("APPDATA")?)
        .join("Microsoft")
        .join("Internet Explorer")
        .join("Quick Launch")
        .join("User Pinned")
        .join("TaskBar");
    let favorites = taskbar_favorites();
    let mut shortcuts = Vec::new();
    for entry in std::fs::read_dir(dir).ok()? {
        let path = entry.ok()?.path();
        if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("lnk"))
        {
            let rank = favorites
                .as_ref()
                .and_then(|bytes| taskbar_pin_rank(bytes, path.file_name()?.to_str()?));
            shortcuts.push((rank.unwrap_or(usize::MAX), path));
        }
    }
    shortcuts.sort();
    Some(
        shortcuts
            .into_iter()
            .filter_map(|(_, sc)| {
                let name = sc.file_stem()?.to_str()?.to_string();
                let target = sc.to_string_lossy().into_owned();
                Some(DockPin {
                    id: target.to_ascii_lowercase(),
                    name,
                    icon_key: target.clone(),
                    executable: shortcut_executable(&sc),
                    target,
                })
            })
            .collect(),
    )
}

/// Update the Explorer-owned pin list. An unavailable folder does not clear the last snapshot.
pub fn import_taskbar_pins() -> usize {
    let Some(found) = read_taskbar_shortcuts() else {
        return 0;
    };
    let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
    let count = found.len();
    if guard.pins != found {
        guard.pins = found;
        if let Some(dir) = guard.data_dir.as_ref() {
            save_pins(dir, &guard.pins);
        }
        rebuild_items(&mut guard);
        drop(guard);
        wake();
    }
    count
}

fn seed_default_pins() -> Vec<DockPin> {
    let mut pins = Vec::new();
    // Selalu sertakan File Explorer di posisi paling kiri seperti Finder di macOS.
    let explorer = r"C:\Windows\explorer.exe";
    if Path::new(explorer).is_file() {
        pins.push(DockPin {
            id: explorer.to_ascii_lowercase(),
            name: "File Explorer".into(),
            target: explorer.into(),
            icon_key: explorer.into(),
            executable: None,
        });
    }

    pins.extend(read_taskbar_shortcuts().unwrap_or_default());

    if pins.len() <= 1 {
        let edge = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe";
        if Path::new(edge).is_file() {
            pins.push(DockPin {
                id: edge.to_ascii_lowercase(),
                name: "Microsoft Edge".into(),
                target: edge.into(),
                icon_key: edge.into(),
                executable: None,
            });
        }
    }
    pins
}

#[cfg(test)]
mod tests {
    #[test]
    fn beta_shortcut_matches_existing_hyphenated_executable() {
        let pin = super::DockPin {
            id: "pin".into(),
            name: "T3 Code (Beta)".into(),
            target: "T3 Code (Beta).lnk".into(),
            icon_key: String::new(),
            executable: None,
        };
        let app = super::RunningApp {
            key: "app".into(),
            name: "T3 Code".into(),
            exe_path: "t3-code.exe".into(),
            hwnds: vec![1],
            active: false,
        };
        assert!(super::pin_matches_running(&pin, &app));
    }

    #[test]
    fn explorer_pin_order_uses_filename_positions() {
        let names: Vec<u8> = "Zulu.lnk\0Alpha.lnk"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        assert!(
            super::taskbar_pin_rank(&names, "Zulu.lnk")
                < super::taskbar_pin_rank(&names, "Alpha.lnk")
        );
        assert_eq!(super::taskbar_pin_rank(&names, "Missing.lnk"), None);
    }
    use super::*;

    #[test]
    fn rebuild_items_respects_show_start_and_show_trash() {
        let mut s = DockState::default();
        s.config.show_start = false;
        s.config.show_trash = false;
        rebuild_items(&mut s);
        assert!(!s
            .items
            .iter()
            .any(|it| matches!(it.kind, DockItemKind::Start)));
        assert!(!s
            .items
            .iter()
            .any(|it| matches!(it.kind, DockItemKind::Trash { .. })));

        s.config.show_start = true;
        s.config.show_trash = true;
        rebuild_items(&mut s);
        assert!(matches!(
            s.items.first().map(|it| &it.kind),
            Some(DockItemKind::Start)
        ));
        assert!(matches!(
            s.items.last().map(|it| &it.kind),
            Some(DockItemKind::Trash { .. })
        ));
    }

    #[test]
    fn friendly_label_maps_common_exes() {
        assert_eq!(
            friendly_app_label(
                r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
                ""
            ),
            "Microsoft Edge"
        );
        assert_eq!(friendly_app_label(r"C:\Tools\mytool.exe", ""), "Mytool");
    }

    #[test]
    fn pin_matches_lnk_aliases() {
        let pin = DockPin {
            id: "msedge".into(),
            name: "Microsoft Edge".into(),
            target: r"C:\Users\u\TaskBar\Microsoft Edge.lnk".into(),
            icon_key: r"C:\Users\u\TaskBar\Microsoft Edge.lnk".into(),
            executable: None,
        };
        let app = RunningApp {
            key: r"c:\program files (x86)\microsoft\edge\application\msedge.exe".into(),
            name: "Microsoft Edge".into(),
            exe_path: r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe".into(),
            hwnds: vec![101],
            active: true,
        };
        assert!(pin_matches_running(&pin, &app));
    }
}
