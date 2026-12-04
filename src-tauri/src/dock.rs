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
static ORIG_TASKBAR_AUTOHIDE: AtomicBool = AtomicBool::new(false);
static REVISION_GEN: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DockPin {
    pub id: String,
    pub name: String,
    pub target: String,
    pub icon_key: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DockConfig {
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
        pinned: bool,
        hwnds: Vec<isize>,
        active: bool,
    },
    TrayToggle,
    Downloads {
        path: String,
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
    downloads_path: String,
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
            downloads_path: "shell:Downloads".to_string(),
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
    let downloads = resolve_downloads_path();
    let pins = load_or_seed_pins(&data_dir);
    let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
    guard.data_dir = Some(data_dir);
    guard.downloads_path = downloads;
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
            while !POLL_STOP.load(Ordering::Acquire) {
                let (enabled, hide_taskbar) = state()
                    .lock()
                    .map(|g| (g.config.enabled, g.config.hide_taskbar))
                    .unwrap_or((false, true));
                if enabled {
                    if refresh_live_state() {
                        wake();
                    }
                    if hide_taskbar && last_assert.elapsed() >= Duration::from_millis(1800) {
                        last_assert = Instant::now();
                        assert_taskbar_hidden_if_needed();
                    }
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
    set_taskbar_hidden(settings.dock_enabled && settings.dock_hide_taskbar);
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
    set_taskbar_hidden(next.enabled && next.hide_taskbar);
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
    restore_taskbar_emergency();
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

fn pin_matches_running(pin: &DockPin, app: &RunningApp) -> bool {
    let target_l = pin.target.to_ascii_lowercase();
    let exe_l = app.exe_path.to_ascii_lowercase();
    if target_l == exe_l || pin.id == app.key {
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
                pinned: true,
                hwnds,
                active,
            },
            label: pin.name.clone(),
            icon_key: pin.icon_key.clone(),
        });
    }

    for key in &state.running_order {
        if matched_running.contains(key) {
            continue;
        }
        if let Some(app) = state.running_map.get(key) {
            items.push(DockItem {
                kind: DockItemKind::App {
                    id: app.key.clone(),
                    target: app.exe_path.clone(),
                    pinned: false,
                    hwnds: app.hwnds.clone(),
                    active: app.active,
                },
                label: app.name.clone(),
                icon_key: app.exe_path.clone(),
            });
        }
    }

    let mut divider_before = Vec::new();
    let special_start = items.len();
    if special_start > 0 {
        divider_before.push(special_start);
    }
    items.push(DockItem {
        kind: DockItemKind::TrayToggle,
        label: "Quick Utilities".to_string(),
        icon_key: String::new(),
    });
    items.push(DockItem {
        kind: DockItemKind::Downloads {
            path: state.downloads_path.clone(),
        },
        label: "Downloads".to_string(),
        icon_key: state.downloads_path.clone(),
    });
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
    match item.kind {
        DockItemKind::Start => {
            open_start_menu();
            false
        }
        DockItemKind::App { target, hwnds, .. } => {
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
        DockItemKind::TrayToggle => false,
        DockItemKind::Downloads { path } => {
            if let Err(e) = crate::hands::system::shell_open(&path) {
                log::warn!("gagal membuka folder Downloads: {e}");
            }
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

pub fn toggle_pin(index: usize) {
    let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
    let Some(item) = guard.items.get(index).cloned() else {
        return;
    };
    let DockItemKind::App {
        id, target, pinned, ..
    } = item.kind
    else {
        return;
    };
    if pinned {
        guard.pins.retain(|p| p.id != id);
    } else {
        guard.pins.push(DockPin {
            id,
            name: item.label,
            target: target.clone(),
            icon_key: target,
        });
    }
    if let Some(dir) = guard.data_dir.as_ref() {
        save_pins(dir, &guard.pins);
    }
    rebuild_items(&mut guard);
    drop(guard);
    wake();
}

pub fn move_pin(index: usize, delta: isize) {
    let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
    let Some(item) = guard.items.get(index).cloned() else {
        return;
    };
    let DockItemKind::App {
        id, pinned: true, ..
    } = item.kind
    else {
        return;
    };
    let Some(pos) = guard.pins.iter().position(|p| p.id == id) else {
        return;
    };
    let dest =
        (pos as isize + delta).clamp(0, guard.pins.len().saturating_sub(1) as isize) as usize;
    if pos == dest {
        return;
    }
    let pin = guard.pins.remove(pos);
    guard.pins.insert(dest, pin);
    if let Some(dir) = guard.data_dir.as_ref() {
        save_pins(dir, &guard.pins);
    }
    rebuild_items(&mut guard);
    drop(guard);
    wake();
}

pub fn reorder_pinned_slot(from_item_idx: usize, to_item_idx: usize) {
    let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
    if from_item_idx == to_item_idx {
        return;
    }
    let from_id = match guard.items.get(from_item_idx) {
        Some(DockItem {
            kind: DockItemKind::App {
                id, pinned: true, ..
            },
            ..
        }) => id.clone(),
        _ => return,
    };
    let to_id = match guard.items.get(to_item_idx) {
        Some(DockItem {
            kind: DockItemKind::App {
                id, pinned: true, ..
            },
            ..
        }) => id.clone(),
        _ => return,
    };
    let Some(pos_from) = guard.pins.iter().position(|p| p.id == from_id) else {
        return;
    };
    let Some(pos_to) = guard.pins.iter().position(|p| p.id == to_id) else {
        return;
    };
    let pin = guard.pins.remove(pos_from);
    guard.pins.insert(pos_to, pin);
    if let Some(dir) = guard.data_dir.as_ref() {
        save_pins(dir, &guard.pins);
    }
    rebuild_items(&mut guard);
    drop(guard);
    wake();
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

pub fn open_quick_settings() {
    #[cfg(windows)]
    send_win_combo(0x41);
}

pub fn open_notification_center() {
    #[cfg(windows)]
    send_win_combo(0x4E);
}

pub fn open_task_manager() {
    #[cfg(windows)]
    if let Err(e) = crate::hands::system::shell_open("taskmgr.exe") {
        log::warn!("gagal membuka Task Manager: {e}");
    }
}

#[cfg(windows)]
fn send_win_combo(vk: u8) {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{keybd_event, KEYEVENTF_KEYUP, VK_LWIN};
    // SAFETY: mengirim pintasan standar Windows (Win + A / Win + N).
    unsafe {
        keybd_event(VK_LWIN as u8, 0, 0, 0);
        keybd_event(vk, 0, 0, 0);
        keybd_event(vk, 0, KEYEVENTF_KEYUP, 0);
        keybd_event(VK_LWIN as u8, 0, KEYEVENTF_KEYUP, 0);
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

    if !hide {
        restore_taskbar_emergency();
        return;
    }

    // SAFETY: APPBARDATA dan handle taskbar valid di Windows saat ini.
    unsafe {
        let mut abd: APPBARDATA = std::mem::zeroed();
        abd.cbSize = std::mem::size_of::<APPBARDATA>() as u32;
        if !TASKBAR_HIDDEN.swap(true, Ordering::SeqCst) {
            let cur = SHAppBarMessage(ABM_GETSTATE, &mut abd);
            ORIG_TASKBAR_AUTOHIDE.store((cur & ABS_AUTOHIDE as usize) != 0, Ordering::SeqCst);
        }
        abd.lParam = ABS_AUTOHIDE as isize;
        let _ = SHAppBarMessage(ABM_SETSTATE, &mut abd);

        for hwnd in taskbar_hwnds() {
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
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsWindowVisible, ShowWindow, SW_HIDE};

    if !TASKBAR_HIDDEN.load(Ordering::Relaxed) {
        return;
    }
    // SAFETY: hanya menyembunyikan jendela taskbar standar yang sedang terlihat.
    unsafe {
        for hwnd in taskbar_hwnds() {
            if IsWindowVisible(hwnd) != 0 {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
    }
}

/// Pemulihan taskbar darurat tanpa alokasi heap dan tanpa mutex:
/// aman dipanggil dari panic hook, SEH crash handler, Shutdown, dan saat mematikan Dock.
#[cfg(windows)]
pub fn restore_taskbar_emergency() {
    use windows::core::w;
    use windows_sys::Win32::UI::Shell::{SHAppBarMessage, ABM_SETSTATE, ABS_AUTOHIDE, APPBARDATA};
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
        abd.lParam = if ORIG_TASKBAR_AUTOHIDE.load(Ordering::SeqCst) {
            ABS_AUTOHIDE as isize
        } else {
            0
        };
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

fn resolve_downloads_path() -> String {
    if let Some(home) = std::env::var_os("USERPROFILE") {
        let p = PathBuf::from(home).join("Downloads");
        if p.is_dir() {
            return p.to_string_lossy().into_owned();
        }
    }
    "shell:Downloads".to_string()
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

fn read_taskbar_shortcuts() -> Vec<DockPin> {
    let mut pins = Vec::new();
    if let Some(appdata) = std::env::var_os("APPDATA") {
        let dir = PathBuf::from(appdata)
            .join("Microsoft")
            .join("Internet Explorer")
            .join("Quick Launch")
            .join("User Pinned")
            .join("TaskBar");
        if let Ok(entries) = std::fs::read_dir(dir) {
            let mut shortcuts: Vec<PathBuf> = entries
                .filter_map(|e| e.ok().map(|x| x.path()))
                .filter(|p| {
                    p.extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
                })
                .collect();
            shortcuts.sort();
            for sc in shortcuts {
                let Some(stem) = sc.file_stem().and_then(|s| s.to_str()) else {
                    continue;
                };
                if stem.eq_ignore_ascii_case("File Explorer") {
                    continue;
                }
                let target = sc.to_string_lossy().into_owned();
                pins.push(DockPin {
                    id: target.to_ascii_lowercase(),
                    name: stem.to_string(),
                    target: target.clone(),
                    icon_key: target,
                });
            }
        }
    }
    pins
}

/// Impor pintasan tersemat dari taskbar Windows ke GogoDock tanpa menduplikasi entri yang sudah ada.
pub fn import_taskbar_pins() -> usize {
    let found = read_taskbar_shortcuts();
    if found.is_empty() {
        return 0;
    }
    let mut guard = state().lock().unwrap_or_else(|e| e.into_inner());
    let mut added = 0;
    for pin in found {
        let dup = guard
            .pins
            .iter()
            .any(|p| p.id == pin.id || p.name.eq_ignore_ascii_case(&pin.name));
        if !dup {
            guard.pins.push(pin);
            added += 1;
        }
    }
    if added > 0 {
        if let Some(dir) = guard.data_dir.as_ref() {
            save_pins(dir, &guard.pins);
        }
        rebuild_items(&mut guard);
        drop(guard);
        wake();
    }
    added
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
        });
    }

    pins.extend(read_taskbar_shortcuts());

    if pins.len() <= 1 {
        let edge = r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe";
        if Path::new(edge).is_file() {
            pins.push(DockPin {
                id: edge.to_ascii_lowercase(),
                name: "Microsoft Edge".into(),
                target: edge.into(),
                icon_key: edge.into(),
            });
        }
    }
    pins
}

#[cfg(test)]
mod tests {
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
        assert!(s
            .items
            .iter()
            .any(|it| matches!(it.kind, DockItemKind::TrayToggle)));
        assert!(s
            .items
            .iter()
            .any(|it| matches!(it.kind, DockItemKind::Downloads { .. })));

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
