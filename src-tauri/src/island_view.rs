//! Penggambar pulau native: jendela Win32 + DirectComposition + Direct2D/DirectWrite.
//!
//! - Satu thread dengan antrean pesan sendiri. Model diubah lewat `overlay::update`, lalu
//!   `wake()` mengirim pesan ke thread ini.
//! - Frame hanya digambar saat ukuran berubah, logo Jarvis bergerak, maskot berkedip,
//!   atau posisi lagu pada panel pemutar berubah.
//! - Saat siaga, padamkan frame di antara kedipan. Jendela yang diperbesar bisa menyisakan garis statis.
//! - Saat Jarvis aktif jendelanya tembus klik. Pemutar mini bisa diklik, dan region jendela
//!   dipotong seukuran pulau supaya area di sekitarnya tetap bisa diklik seperti biasa.

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

use chrono::{DateTime, Datelike, Local, Timelike, Weekday};
use windows::core::{w, Error, IUnknown, Interface, Ref, Result, BOOL, PCWSTR};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, POINTL, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED,
    D2D1_FIGURE_BEGIN_HOLLOW, D2D1_FIGURE_END_CLOSED, D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT,
    D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U,
};
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, IDXGIDevice, IDXGIFactory2, IDXGISurface, IDXGISwapChain1,
    DXGI_CREATE_FACTORY_FLAGS, DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};
use windows::Win32::Graphics::Gdi::{
    CombineRgn, CreateRectRgn, CreateSolidBrush, DeleteObject, EnumDisplayMonitors,
    GetMonitorInfoW, MonitorFromPoint, MonitorFromWindow, ScreenToClient, SetWindowRgn, HDC,
    HMONITOR, MONITORINFO, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, RGN_OR,
};
use windows::Win32::System::Com::{IDataObject, DVASPECT_CONTENT, FORMATETC, TYMED_HGLOBAL};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::{
    IDropTarget, IDropTarget_Impl, OleInitialize, OleUninitialize, RegisterDragDrop,
    ReleaseStgMedium, RevokeDragDrop, CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, TrackMouseEvent, TME_CANCEL, TME_LEAVE, TRACKMOUSEEVENT, VK_LBUTTON,
};
use windows::Win32::UI::Shell::{DragQueryFileW, HDROP};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_numerics::{Matrix3x2, Vector2};

use crate::assistant::AssistantState;
use crate::island::{self, Artwork, NowPlaying};
use crate::island_anim::{
    backdrop_alpha, collapsed_line_watch_px, drop_drag_zone_px, effective_island_fps,
    frame_interval_ms, frame_interval_us, idle_dimensions_with_privacy, line_hover_watch_px,
    lyric_curve, mini_max_text_width, mini_max_text_width_for, mini_right_layout, mini_width,
    mini_width_for, mode_with_hints, ms_until_next_minute, notch_top_inset, player_reveal,
    shape_corner_radius, shelf_target_height, split_bubble_bounds_px, split_bubble_dip_rect,
    split_left, split_secondary, stack_pages, target_y, update_line_width, wave,
    window_region_bounds_px, MiniRightLayout, Mode, PxRect, Smooth, SplitSecondary, SplitSide,
    StackPage, UiHints, WindowMode, BT_HUD_WIDTH, CALENDAR_WIDTH, COLLAPSED_LINE_HEIGHT,
    COLLAPSED_LINE_WIDTH, DROP_WIDTH, HUB_WIDTH, HUD_WIDTH, ISLAND_EAR, ISLAND_WIN_WIDTH,
    LYRIC_TRANSITION_SECS, MAC_TOP_STRIP_HEIGHT, MEETING_WIDTH, MINI_LEFT_PAD,
    MINI_LYRIC_MAX_WIDTH, MINI_LYRIC_WIDTH_OMEGA, MINI_MIN_WIDTH, NOTIFY_WIDTH, PLAYER_WIDTH,
    POMODORO_COMPACT_WIDTH, POMODORO_EXPANDED_WIDTH, SHELF_WIDTH, TIMER_COMPACT_WIDTH,
    TIMER_EXPANDED_WIDTH,
};
use crate::mascot::{self, Animator, Eyes, Glide, Inputs, Mood, Mouth, Place, Pose};
use crate::overlay::{
    self, AlarmRinging, HudKind, Model, NotificationBanner, PomodoroPhase, UpdateNotice, VolumeHud,
};
use crate::settings::{IslandMonitor, IslandStyle};

const WIN_W: f32 = ISLAND_WIN_WIDTH;
const WIN_H: f32 = 300.0;
const EAR: f32 = ISLAND_EAR;
const WM_MODEL: u32 = WM_APP + 1;
const WM_REPOSITION: u32 = WM_APP + 2;
const WM_WINDOW_MODE: u32 = WM_APP + 3;
const WM_CURSOR_LINE_ENTER: u32 = WM_APP + 4;
const WM_CURSOR_GAZE: u32 = WM_APP + 5;
const WM_CURSOR_LINE_LEAVE: u32 = WM_APP + 6;
const WM_DRAG_NEAR: u32 = WM_APP + 7;
const WM_DRAG_HOVER: u32 = WM_APP + 8;
const NEAR_ZONE: f32 = 360.0;
const FRAME_TIMER: usize = 1;
const WINDOW_MODE_FALLBACK_TIMER: usize = 2;
const GRAPHICS_RETRY_MS: u32 = 500;
const MINI_HEIGHT: f32 = 36.0;
const BATTERY_REFRESH_MS: u32 = 15_000;
const CARD_WIDTH: f32 = 452.0;
const COMPACT_TEXT_X: f32 = 46.0;
const CARD_TEXT_LEAD: f32 = 34.0;
const HIDDEN_PLACE: Place = Place {
    dx: 23.0,
    cy: 14.0,
    size: 22.0,
    alpha: 0.0,
};
const SLEEP_AFTER: std::time::Duration = std::time::Duration::from_secs(10 * 60);
const MOUSE_LEAVE: u32 = 0x02A3;
const WHEEL_DELTA_F: f32 = 120.0;

static HWND_RAW: AtomicIsize = AtomicIsize::new(0);
static WINDOW_MOVESIZE_ACTIVE: AtomicBool = AtomicBool::new(false);
static APP: OnceLock<tauri::AppHandle> = OnceLock::new();

/// Model berubah: minta thread penggambar menghitung ulang.
pub fn wake() {
    let raw = HWND_RAW.load(Ordering::SeqCst);
    if raw != 0 {
        // SAFETY: hanya mengirim pesan ke jendela milik thread penggambar.
        unsafe {
            let _ = PostMessageW(Some(HWND(raw as _)), WM_MODEL, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn start(app: tauri::AppHandle) {
    let _ = APP.set(app);
    std::thread::Builder::new()
        .name("pulau".into())
        .spawn(|| {
            if let Err(e) = run() {
                log::error!("pulau: gagal dimulai: {e}");
            }
        })
        .ok();
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum WatchMode {
    /// Tidur / tersembunyi / mode selain garis atau siaga-bangun: 0% CPU.
    Parked,
    /// Memantau tepi atas saat garis layar penuh tembus klik (`WS_EX_TRANSPARENT`).
    CollapsedLine(PxRect),
    /// Memantau kursor keluar saat garis sudah terbuka sebelum `TrackMouseEvent` aktif.
    CollapsedLineLeave(PxRect),
    /// Memantau kursor di sekitar pulau siaga yang sedang bangun untuk tatapan mata maskot.
    IdleGaze {
        center_x_px: i32,
        center_y_px: i32,
        radius_px: i32,
    },
}

struct WatchShared {
    mode: WatchMode,
    drag_zone: Option<PxRect>,
    follow_monitor: bool,
    stop: bool,
}

/// Pengamat kursor bersama: diam pada `Condvar` (0% CPU) ketika tak diperlukan.
struct CursorWatch {
    shared: Arc<(Mutex<WatchShared>, Condvar)>,
    thread: Option<std::thread::JoinHandle<()>>,
}

const DROP_DRAG_THRESHOLD_PX: i32 = 6;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct DropDragSample {
    pt: (i32, i32),
    lbutton_down: bool,
    window_moving_or_sizing: bool,
    hit_own_window: bool,
    start_hwnd: isize,
    start_rect: Option<[i32; 4]>,
    cur_start_rect: Option<[i32; 4]>,
    fg_hwnd: isize,
    fg_rect: Option<[i32; 4]>,
    cur_fg_rect: Option<[i32; 4]>,
}

/// Menjaga agar seretan jendela aplikasi (pindah/resize) tidak membuka Drop Shelf.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct DropDragTracker {
    was_down: bool,
    started_outside: bool,
    suppressed: bool,
    start_x: i32,
    start_y: i32,
    start_hwnd: isize,
    start_rect: Option<[i32; 4]>,
    fg_hwnd: isize,
    fg_rect: Option<[i32; 4]>,
}

impl DropDragTracker {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn step(&mut self, zone: Option<PxRect>, sample: DropDragSample) -> bool {
        if !sample.lbutton_down {
            self.reset();
            return false;
        }
        if !self.was_down {
            self.was_down = true;
            self.started_outside = zone.is_some_and(|z| !z.contains(sample.pt.0, sample.pt.1));
            self.start_x = sample.pt.0;
            self.start_y = sample.pt.1;
            self.start_hwnd = sample.start_hwnd;
            self.start_rect = sample.start_rect;
            self.fg_hwnd = sample.fg_hwnd;
            self.fg_rect = sample.fg_rect;
            self.suppressed = sample.window_moving_or_sizing || sample.hit_own_window;
            return false;
        }

        let start_moved = self.start_hwnd != 0
            && self.start_rect.is_some()
            && sample.cur_start_rect.is_some()
            && sample.cur_start_rect != self.start_rect;
        let fg_moved = self.fg_hwnd != 0
            && self.fg_rect.is_some()
            && sample.cur_fg_rect.is_some()
            && sample.cur_fg_rect != self.fg_rect;
        if sample.window_moving_or_sizing || start_moved || fg_moved {
            self.suppressed = true;
        }

        let moved_enough = (sample.pt.0 - self.start_x).abs() >= DROP_DRAG_THRESHOLD_PX
            || (sample.pt.1 - self.start_y).abs() >= DROP_DRAG_THRESHOLD_PX;
        self.started_outside
            && !self.suppressed
            && moved_enough
            && zone.is_some_and(|z| z.contains(sample.pt.0, sample.pt.1))
    }
}

fn window_rect_raw(hwnd_raw: isize) -> Option<[i32; 4]> {
    if hwnd_raw == 0 {
        return None;
    }
    let mut r = RECT::default();
    // SAFETY: hanya membaca batas persegi jendela Win32 milik handle non-nol.
    unsafe { GetWindowRect(HWND(hwnd_raw as _), &mut r) }
        .ok()
        .map(|()| [r.left, r.top, r.right, r.bottom])
}

fn root_window_at_point(pt: POINT) -> isize {
    // SAFETY: `WindowFromPoint` dan `GetAncestor` hanya membaca hierarki HWND OS tanpa blocking IPC.
    unsafe {
        let hit = WindowFromPoint(pt);
        if hit.is_invalid() {
            return 0;
        }
        let root = GetAncestor(hit, GA_ROOT);
        let hwnd = if root.is_invalid() { hit } else { root };
        hwnd.0 as isize
    }
}

fn is_window_movesize_active() -> bool {
    if WINDOW_MOVESIZE_ACTIVE.load(Ordering::Acquire) {
        return true;
    }
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `cbSize` terisi penuh; thread 0 menanyakan state foreground thread secara lokal.
    if unsafe { GetGUIThreadInfo(0, &mut info) }.is_ok() {
        return (info.flags.0 & GUI_INMOVESIZE.0) != 0 || !info.hwndMoveSize.is_invalid();
    }
    false
}

impl CursorWatch {
    fn start(hwnd: HWND) -> Self {
        let hwnd_raw = hwnd.0 as isize;
        let shared = Arc::new((
            Mutex::new(WatchShared {
                mode: WatchMode::Parked,
                drag_zone: None,
                follow_monitor: false,
                stop: false,
            }),
            Condvar::new(),
        ));
        let bg = Arc::clone(&shared);
        let thread = std::thread::Builder::new()
            .name("pulau-kursor".into())
            .spawn(move || Self::loop_bg(hwnd_raw, &bg))
            .ok();
        Self { shared, thread }
    }

    fn set(&self, mode: WatchMode) {
        if let Ok(mut guard) = self.shared.0.lock() {
            if guard.mode != mode {
                guard.mode = mode;
                self.shared.1.notify_all();
            }
        }
    }

    fn set_drag_and_follow(&self, drag_zone: Option<PxRect>, follow_monitor: bool) {
        if let Ok(mut guard) = self.shared.0.lock() {
            if guard.drag_zone != drag_zone || guard.follow_monitor != follow_monitor {
                guard.drag_zone = drag_zone;
                guard.follow_monitor = follow_monitor;
                self.shared.1.notify_all();
            }
        }
    }

    fn loop_bg(hwnd_raw: isize, shared: &(Mutex<WatchShared>, Condvar)) {
        let mut last_pt = POINT::default();
        let mut in_strip = false;
        let mut sent_line_leave = false;
        let mut in_near = false;
        let mut was_drag_near = false;
        let mut drag_tracker = DropDragTracker::default();
        let mut last_monitor: isize = 0;
        let mut prev_mode = WatchMode::Parked;

        loop {
            let (mode, drag_zone, follow_monitor) = {
                let Ok(mut guard) = shared.0.lock() else {
                    return;
                };
                while !guard.stop
                    && matches!(guard.mode, WatchMode::Parked)
                    && guard.drag_zone.is_none()
                    && !guard.follow_monitor
                {
                    in_strip = false;
                    sent_line_leave = false;
                    in_near = false;
                    drag_tracker.reset();
                    if was_drag_near {
                        was_drag_near = false;
                        // SAFETY: post asinkron ke jendela overlay milik thread UI.
                        unsafe {
                            let _ = PostMessageW(
                                Some(HWND(hwnd_raw as _)),
                                WM_DRAG_NEAR,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                    }
                    prev_mode = WatchMode::Parked;
                    guard = match shared.1.wait(guard) {
                        Ok(g) => g,
                        Err(e) => e.into_inner(),
                    };
                }
                if guard.stop {
                    return;
                }
                (guard.mode, guard.drag_zone, guard.follow_monitor)
            };

            if mode != prev_mode {
                prev_mode = mode;
                in_strip = false;
                sent_line_leave = false;
                in_near = false;
                last_pt = POINT {
                    x: i32::MIN,
                    y: i32::MIN,
                };
            }

            let mut pt = POINT::default();
            // SAFETY: struct `POINT` valid di stack; hanya membaca koordinat kursor & status mouse global.
            if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                let lbutton_down = unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON.0)) } < 0;
                let window_moving = lbutton_down && is_window_movesize_active();
                let mut sample = DropDragSample {
                    pt: (pt.x, pt.y),
                    lbutton_down,
                    window_moving_or_sizing: window_moving,
                    ..Default::default()
                };
                if lbutton_down && !drag_tracker.was_down {
                    let hit = root_window_at_point(pt);
                    sample.hit_own_window = hit != 0 && hit == hwnd_raw;
                    sample.start_hwnd = if sample.hit_own_window { 0 } else { hit };
                    sample.start_rect = window_rect_raw(sample.start_hwnd);
                    // SAFETY: hanya membaca HWND foreground saat awal tekan kiri.
                    let fg = unsafe { GetForegroundWindow() }.0 as isize;
                    sample.fg_hwnd = if fg == hwnd_raw { 0 } else { fg };
                    sample.fg_rect = window_rect_raw(sample.fg_hwnd);
                } else if lbutton_down {
                    sample.cur_start_rect = window_rect_raw(drag_tracker.start_hwnd);
                    sample.cur_fg_rect = window_rect_raw(drag_tracker.fg_hwnd);
                }

                let drag_inside = drag_tracker.step(drag_zone, sample);
                if drag_inside != was_drag_near {
                    was_drag_near = drag_inside;
                    // SAFETY: post asinkron status drag ke thread overlay.
                    unsafe {
                        let _ = PostMessageW(
                            Some(HWND(hwnd_raw as _)),
                            WM_DRAG_NEAR,
                            WPARAM(usize::from(drag_inside)),
                            LPARAM(0),
                        );
                    }
                }

                if follow_monitor {
                    // SAFETY: `pt` koordinat layar valid.
                    let mon = unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST) }.0 as isize;
                    if mon != 0 && mon != last_monitor {
                        let first = last_monitor == 0;
                        last_monitor = mon;
                        if !first {
                            // SAFETY: minta thread UI memindahkan pulau ke monitor aktif.
                            unsafe {
                                let _ = PostMessageW(
                                    Some(HWND(hwnd_raw as _)),
                                    WM_REPOSITION,
                                    WPARAM(0),
                                    LPARAM(0),
                                );
                            }
                        }
                    }
                } else {
                    last_monitor = 0;
                }

                match mode {
                    WatchMode::Parked => {}
                    WatchMode::CollapsedLine(rect) => {
                        let inside = rect.contains(pt.x, pt.y);
                        if inside && !in_strip {
                            in_strip = true;
                            // SAFETY: post asinkron ke jendela overlay milik thread `pulau`.
                            unsafe {
                                let _ = PostMessageW(
                                    Some(HWND(hwnd_raw as _)),
                                    WM_CURSOR_LINE_ENTER,
                                    WPARAM(0),
                                    LPARAM(0),
                                );
                            }
                        } else if !inside {
                            in_strip = false;
                        }
                    }
                    WatchMode::CollapsedLineLeave(rect) => {
                        let inside = rect.contains(pt.x, pt.y);
                        if !inside && !sent_line_leave {
                            sent_line_leave = true;
                            // SAFETY: post asinkron ke jendela overlay milik thread `pulau`.
                            unsafe {
                                let _ = PostMessageW(
                                    Some(HWND(hwnd_raw as _)),
                                    WM_CURSOR_LINE_LEAVE,
                                    WPARAM(0),
                                    LPARAM(0),
                                );
                            }
                        } else if inside {
                            sent_line_leave = false;
                        }
                    }
                    WatchMode::IdleGaze {
                        center_x_px,
                        center_y_px,
                        radius_px,
                    } => {
                        let moved = (pt.x - last_pt.x).abs() >= 2 || (pt.y - last_pt.y).abs() >= 2;
                        if moved {
                            last_pt = pt;
                            let dx = i64::from(pt.x - center_x_px);
                            let dy = i64::from(pt.y - center_y_px);
                            let r = i64::from(radius_px.max(1));
                            let inside = dx * dx + dy * dy <= r * r;
                            if inside || in_near {
                                in_near = inside;
                                // SAFETY: post asinkron ke jendela overlay; koordinat penuh di WPARAM/LPARAM.
                                unsafe {
                                    let _ = PostMessageW(
                                        Some(HWND(hwnd_raw as _)),
                                        WM_CURSOR_GAZE,
                                        WPARAM(pt.x as isize as usize),
                                        LPARAM(pt.y as isize),
                                    );
                                }
                            }
                        }
                    }
                }
            }

            let interval = match mode {
                WatchMode::IdleGaze { .. } => Duration::from_millis(50),
                WatchMode::CollapsedLine(_) | WatchMode::CollapsedLineLeave(_) => {
                    Duration::from_millis(60)
                }
                WatchMode::Parked if drag_zone.is_some() => Duration::from_millis(75),
                WatchMode::Parked if follow_monitor => Duration::from_millis(140),
                WatchMode::Parked => continue,
            };
            if let Ok(guard) = shared.0.lock() {
                if !guard.stop
                    && guard.mode == mode
                    && guard.drag_zone == drag_zone
                    && guard.follow_monitor == follow_monitor
                {
                    let _ = shared.1.wait_timeout(guard, interval);
                }
            }
        }
    }
}

impl Drop for CursorWatch {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.shared.0.lock() {
            guard.stop = true;
            self.shared.1.notify_all();
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

#[windows::core::implement(IDropTarget)]
struct DropTarget {
    hwnd: HWND,
    accepts_files: AtomicBool,
}

fn dropped_paths(data: &IDataObject) -> Vec<PathBuf> {
    let fmt = FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };
    // SAFETY: `GetData` mengembalikan `STGMEDIUM` HGLOBAL yang dilepas via `ReleaseStgMedium`.
    let mut medium = match unsafe { data.GetData(&fmt) } {
        Ok(m) => m,
        Err(_) => return Vec::new(),
    };
    // SAFETY: `CF_HDROP` menyimpan handle `HDROP` di `medium.u.hGlobal`.
    unsafe {
        let hdrop = HDROP(medium.u.hGlobal.0);
        let count = DragQueryFileW(hdrop, 0xFFFF_FFFF, None);
        let mut out = Vec::with_capacity((count as usize).min(24));
        for i in 0..count.min(24) {
            let len = DragQueryFileW(hdrop, i, None);
            if len == 0 {
                continue;
            }
            let mut buf = vec![0u16; len as usize + 1];
            let got = DragQueryFileW(hdrop, i, Some(&mut buf));
            if got > 0 {
                out.push(PathBuf::from(OsString::from_wide(&buf[..got as usize])));
            }
        }
        ReleaseStgMedium(&mut medium);
        out
    }
}

impl IDropTarget_Impl for DropTarget_Impl {
    fn DragEnter(
        &self,
        pdataobj: Ref<'_, IDataObject>,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> Result<()> {
        let has_files = pdataobj
            .as_ref()
            .is_some_and(|d| !dropped_paths(d).is_empty());
        self.accepts_files.store(has_files, Ordering::Relaxed);
        // SAFETY: `pdweffect` disediakan oleh loop OLE selama valid.
        unsafe {
            if !pdweffect.is_null() {
                *pdweffect = if has_files {
                    DROPEFFECT_COPY
                } else {
                    DROPEFFECT_NONE
                };
            }
            let _ = PostMessageW(
                Some(self.hwnd),
                WM_DRAG_HOVER,
                WPARAM(usize::from(has_files)),
                LPARAM(0),
            );
        }
        Ok(())
    }

    fn DragOver(
        &self,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> Result<()> {
        let ok = self.accepts_files.load(Ordering::Relaxed);
        // SAFETY: `pdweffect` disuplai OLE.
        unsafe {
            if !pdweffect.is_null() {
                *pdweffect = if ok { DROPEFFECT_COPY } else { DROPEFFECT_NONE };
            }
        }
        Ok(())
    }

    fn DragLeave(&self) -> Result<()> {
        self.accepts_files.store(false, Ordering::Relaxed);
        // SAFETY: beritahu thread overlay bahwa kursor drag keluar.
        unsafe {
            let _ = PostMessageW(Some(self.hwnd), WM_DRAG_HOVER, WPARAM(0), LPARAM(0));
        }
        Ok(())
    }

    fn Drop(
        &self,
        pdataobj: Ref<'_, IDataObject>,
        _grfkeystate: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        pdweffect: *mut DROPEFFECT,
    ) -> Result<()> {
        let paths = pdataobj.as_ref().map(dropped_paths).unwrap_or_default();
        self.accepts_files.store(false, Ordering::Relaxed);
        // SAFETY: `pdweffect` disuplai OLE; post ke thread UI untuk menutup status hover drag.
        unsafe {
            if !pdweffect.is_null() {
                *pdweffect = if paths.is_empty() {
                    DROPEFFECT_NONE
                } else {
                    DROPEFFECT_COPY
                };
            }
            let _ = PostMessageW(Some(self.hwnd), WM_DRAG_HOVER, WPARAM(0), LPARAM(0));
        }
        if !paths.is_empty() {
            let items = crate::shelf::build_shelf_items(&paths);
            if !items.is_empty() {
                overlay::add_shelf_items(items);
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------- warna & animasi

fn rgba(hex: u32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((hex >> 16) & 0xff) as f32 / 255.0,
        g: ((hex >> 8) & 0xff) as f32 / 255.0,
        b: (hex & 0xff) as f32 / 255.0,
        a,
    }
}

const ISL: u32 = 0x03050a;
const ISL_COLORREF: COLORREF = COLORREF(0x000A0503);
const WHITE: u32 = 0xffffff;
/// Aksen Cobalt merek & maskot Gogo-Sprout.
const COBALT: u32 = mascot::COBALT;
const COBALT_PILL: u32 = mascot::COBALT_DEEP;
const APPLE_GREEN: u32 = 0x30D158;
const APPLE_AMBER: u32 = 0xFF9F0A;
const APPLE_RED: u32 = 0xFF453A;
const APPLE_YELLOW: u32 = 0xFFD60A;
const APPLE_BLUE: u32 = 0x6298EA;
const APPLE_SKY: u32 = 0x93C5FD;
const SIGNAL_RED: u32 = APPLE_RED;

// ---------------------------------------------------------------- tampilan

struct Gfx {
    swap: IDXGISwapChain1,
    dc: ID2D1DeviceContext,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    _dcomp: IDCompositionDevice,
    dw: IDWriteFactory,
    dpi: u32,
    cover: Option<(Arc<Artwork>, ID2D1Bitmap1)>,
    /// Ikon aplikasi untuk banner notifikasi yang sedang tampil.
    notify_icon: Option<(Arc<Artwork>, ID2D1Bitmap1)>,
    mini_label: Option<MiniLabel>,
    shape: Option<IslandShape>,
}

struct IslandShape {
    size: (IslandStyle, f32, f32, f32, bool, bool),
    geometry: ID2D1PathGeometry,
    rim: Option<ID2D1PathGeometry>,
}

struct FrameTimer {
    handle: windows_sys::Win32::Foundation::HANDLE,
    armed_until: Option<Instant>,
    fallback_ms: u32,
}

impl FrameTimer {
    fn new() -> Self {
        use windows_sys::Win32::System::Threading::{
            CreateWaitableTimerExW, CreateWaitableTimerW, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
            TIMER_ALL_ACCESS,
        };
        // SAFETY: pembuatan timer waitable milik thread penggambar tanpa nama global.
        let mut handle = unsafe {
            CreateWaitableTimerExW(
                std::ptr::null(),
                std::ptr::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS,
            )
        };
        if handle.is_null() {
            // Fallback untuk Windows lama yang belum mendukung HIGH_RESOLUTION.
            // SAFETY: argumen null dan flag default valid.
            handle = unsafe { CreateWaitableTimerW(std::ptr::null(), 0, std::ptr::null()) };
        }
        Self {
            handle,
            armed_until: None,
            fallback_ms: 0,
        }
    }

    fn wait_handle(&self) -> Option<windows_sys::Win32::Foundation::HANDLE> {
        (!self.handle.is_null() && self.armed_until.is_some()).then_some(self.handle)
    }

    fn is_due(&self, now: Instant) -> bool {
        self.armed_until.is_some_and(|due| now >= due)
    }

    fn cancel(&mut self, hwnd: HWND) {
        if !self.handle.is_null() {
            if self.armed_until.take().is_some() {
                // SAFETY: handle waitable timer masih hidup selama View aktif.
                unsafe {
                    windows_sys::Win32::System::Threading::CancelWaitableTimer(self.handle);
                }
            }
            return;
        }
        if self.fallback_ms != 0 {
            // SAFETY: timer milik jendela ini.
            unsafe {
                let _ = KillTimer(Some(hwnd), FRAME_TIMER);
            }
            self.fallback_ms = 0;
        }
        self.armed_until = None;
    }

    fn arm_until(&mut self, hwnd: HWND, due: Instant, now: Instant) {
        if !self.handle.is_null() {
            let wait_us = due
                .saturating_duration_since(now)
                .as_micros()
                .clamp(100, (i64::MAX / 10) as u128) as i64;
            // Nilai negatif = selang relatif dalam kelipatan 100 nanodetik.
            let due_100ns = -(wait_us * 10);
            // SAFETY: handle valid dan `due_100ns` berada di stack.
            let ok = unsafe {
                windows_sys::Win32::System::Threading::SetWaitableTimer(
                    self.handle,
                    &due_100ns,
                    0,
                    None,
                    std::ptr::null(),
                    0,
                )
            } != 0;
            if ok {
                self.armed_until = Some(due);
                return;
            }
        }
        let ms = due
            .saturating_duration_since(now)
            .as_millis()
            .clamp(10, u32::MAX as u128) as u32;
        if ms != self.fallback_ms {
            // SAFETY: timer fallback milik jendela ini.
            unsafe {
                SetTimer(Some(hwnd), FRAME_TIMER, ms, None);
            }
            self.fallback_ms = ms;
        }
        self.armed_until = Some(due);
    }
}

impl Drop for FrameTimer {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: handle waitable timer dimiliki eksklusif oleh FrameTimer.
            unsafe {
                windows_sys::Win32::Foundation::CloseHandle(self.handle);
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StackOrigin {
    Hub,
    Player,
}

struct View {
    hwnd: HWND,
    strip_hwnd: HWND,
    strip_shown: bool,
    strip_rect: Option<(i32, i32, i32, i32)>,
    strip_alpha: u8,
    gfx: Option<Gfx>,
    scene: Scene,
    opacity: Smooth,
    outgoing: Vec<FadingScene>,
    w: Smooth,
    h: Smooth,
    r: Smooth,
    /// Geser vertikal: 0 = tampil, negatif = masih/sudah naik ke luar layar.
    y: Smooth,
    shown: bool,
    hover: bool,
    window_mode: WindowMode,
    line_hover: bool,
    idle_hover: bool,
    hub_pinned: bool,
    timer_focus: bool,
    pomodoro_focus: bool,
    meeting_focus: bool,
    stack_page: u8,
    stack_origin: StackOrigin,
    pomo_quote: Option<(&'static str, Instant)>,
    pomo_quote_seq: usize,
    inline_vol: Option<(u8, bool, Instant)>,
    lyric_track_key: String,
    lyric_prev_idx: Option<usize>,
    lyric_line_idx: Option<usize>,
    lyric_prev_cur: Option<String>,
    lyric_prev_next_idx: Option<usize>,
    lyric_prev_next: Option<String>,
    lyric_cur_cached: Option<String>,
    lyric_next_idx_cached: Option<usize>,
    lyric_next_cached: Option<String>,
    lyric_dir: f32,
    lyric_anim_started: Option<Instant>,
    split_hover: bool,
    /// Melindungi fokus hasil klik gelembung Split dari `MOUSE_LEAVE` sesaat saat transisi lebar.
    split_focus_until: Option<Instant>,
    show_output_menu: bool,
    lyrics_enabled: bool,
    reduce_motion: bool,
    hw_sampler: crate::hw_monitor::HwSampler,
    hw_snapshot: crate::hw_monitor::HwSnapshot,
    hw_sampled_at: Option<Instant>,
    output_devices: Vec<crate::audio_out::AudioDevice>,
    shelf_scroll: f32,
    shelf_max_scroll: f32,
    drag_near: bool,
    drag_files_over: bool,
    prev_battery: Option<BatteryInfo>,
    low_battery_warned: bool,
    wheel: WheelAccumulator,
    hover_btn: Option<HitAction>,
    tracking: bool,
    started: Instant,
    last_frame: Instant,
    frame_timer: FrameTimer,
    frame_anchor: Option<Instant>,
    region_pixels: Option<(i32, i32, i32, i32)>,
    region_split_pixels: Option<(i32, i32, i32, i32)>,
    region_split_left_pixels: Option<(i32, i32, i32, i32)>,
    idle_since: Instant,
    gaze: [Smooth; 2],
    /// Maskot Gogo (Gogo-Sprout): satu objek untuk semua mode (pose + letak yang meluncur).
    mascot: Animator,
    place: Glide,
    pose: Pose,
    place_now: Place,
    /// Kapan pose maskot boleh dimajukan lagi (menurut setelan fps).
    mascot_due: Instant,
    hit: PlayerHit,
    painted_notify_id: Option<u64>,
    pressed_notify_id: Option<u64>,
    pressed_notify_close: bool,
    painted_alarm_id: Option<crate::alarm::RingSessionId>,
    pressed_alarm_id: Option<crate::alarm::RingSessionId>,
    pressed_mode: Option<Mode>,
    /// Tombol mouse ditekan di atas kartu "Update tersedia".
    pressed_update: bool,
    /// Tombol kiri ditekan di pulau (bukan di jendela lain lalu dilepas di sini).
    pressed_here: bool,
    transparent: bool,
    applied_hide_from_capture: bool,
    capture_affinity_warned: bool,
    current_monitor: isize,
    cursor_watch: CursorWatch,
}

struct Scene {
    model: Model,
    mode: Mode,
    player_open: Smooth,
    text: AssistantLayouts,
    /// Hitung mundur menunggu jawaban dimulai kapan (kunci: balasan + detik).
    wait_key: String,
    wait_since: Instant,
    /// Lagu terakhir diterima (untuk memperkirakan posisi progres).
    media_at: Instant,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BatteryInfo {
    percent: Option<u8>,
    plugged_in: bool,
    charging: bool,
}

impl BatteryInfo {
    fn display(self) -> (String, u32) {
        let txt = self.percent.map_or_else(
            || if self.plugged_in { "AC" } else { "--" }.to_string(),
            |p| format!("{p}%"),
        );
        let col = if self.percent.is_some_and(|p| p <= 20) {
            APPLE_AMBER
        } else {
            APPLE_GREEN
        };
        (txt, col)
    }
}

fn read_battery_status() -> Option<BatteryInfo> {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
    // SAFETY: `SYSTEM_POWER_STATUS` adalah struct POD Win32 murni.
    let mut st: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    // SAFETY: pointer valid ke `st`.
    if unsafe { GetSystemPowerStatus(&mut st) } == 0 {
        return None;
    }
    // Bit 128 menandakan perangkat tidak memiliki baterai (PC desktop tanpa baterai).
    if (st.BatteryFlag & 128) != 0 && st.BatteryLifePercent == 255 {
        return None;
    }
    let percent = (st.BatteryLifePercent <= 100).then_some(st.BatteryLifePercent);
    let plugged_in = st.ACLineStatus == 1;
    let charging = st.BatteryFlag != 255 && (st.BatteryFlag & 8) != 0;
    Some(BatteryInfo {
        percent,
        plugged_in,
        charging,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum WheelAction {
    #[default]
    None,
    Pomodoro,
    Stack,
    Volume,
}

#[derive(Debug, Default, Clone, Copy)]
struct WheelAccumulator {
    action: WheelAction,
    accum: i32,
}

impl WheelAccumulator {
    fn take_notches(&mut self, action: WheelAction, delta: i32) -> i32 {
        if self.action != action {
            self.action = action;
            self.accum = 0;
        }
        self.accum += delta;
        let notches = self.accum / 120;
        if notches != 0 {
            self.accum %= 120;
        }
        notches
    }
}

fn combine_interval(a: u32, b: u32) -> u32 {
    match (a, b) {
        (0, x) | (x, 0) => x,
        (x, y) => x.min(y),
    }
}

static POMO_PRESET_SEQ: AtomicU64 = AtomicU64::new(0);

fn lyric_ease(started: Option<Instant>, now: Instant) -> f32 {
    let Some(t0) = started else {
        return 1.0;
    };
    let raw =
        (now.saturating_duration_since(t0).as_secs_f32() / LYRIC_TRANSITION_SECS).clamp(0.0, 1.0);
    lyric_curve(raw)
}

#[derive(Clone, Copy)]
struct SceneFrame {
    width: f32,
    time: f32,
    opacity: f32,
    player_reveal: f32,
    media_position: u64,
    clock_now: DateTime<Local>,
    battery: Option<BatteryInfo>,
    hover_btn: Option<HitAction>,
    show_output_menu: bool,
    lyrics_enabled: bool,
    shelf_scroll: f32,
    drag_ready: bool,
    drag_files_over: bool,
    stack_page: u8,
    reduce_motion: bool,
    pomo_quote: Option<&'static str>,
    inline_vol: Option<(u8, bool)>,
    lyric_ease: f32,
    lyric_dir: f32,
}

struct FadingScene {
    scene: Scene,
    frame: SceneFrame,
    opacity: Smooth,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HitAction {
    MediaPrev,
    MediaToggle,
    MediaNext,
    OutputMenu,
    OutputCycle,
    PlayerLyricsToggle,
    HubMic,
    HubTalk,
    HubSettings,
    HubGogo,
    StackDot(u8),
    PomodoroStart,
    PomodoroSelectPreset(u8),
    PomodoroToggleDnd,
    PomodoroToggleSound,
    PomodoroAdd5m,
    PomodoroToggle,
    PomodoroSkip,
    PomodoroStop,
    PomodoroGogoPoke,
    HubTimerStart,
    HubStopwatchStart,
    HubShelfOpen,
    PrivacyClose,
    TimerToggle,
    TimerPlus1m,
    TimerStop,
    SplitBubble,
    ShelfClear,
    ShelfClose,
    ShelfAsk(usize),
    ShelfDel(usize),
    AlarmStop,
    NotifyClose,
    UpdateInstall,
    UpdateLater,
    DownloadRetry,
    InviteUnmute,
    MeetingToggleSysMic,
    MeetingOpenHub,
    CardMicPrivacy,
    CardRetry,
    CardMakeCommand,
}

#[derive(Default)]
struct PlayerHit {
    /// Tombol bundar `(cx, cy, ukuran, aksi)` dalam DIP.
    buttons: Vec<(f32, f32, f32, HitAction)>,
    /// Area tombol persegi panjang `(rect, aksi)` dalam DIP.
    rects: Vec<(D2D_RECT_F, HitAction)>,
    seek_area: Option<(D2D_RECT_F, u64)>,
    stack_bar_rect: Option<D2D_RECT_F>,
    pomo_adjust_rect: Option<D2D_RECT_F>,
    split_rect: Option<D2D_RECT_F>,
    shelf_viewport: Option<(D2D_RECT_F, f32)>,
}

fn run() -> Result<()> {
    // SAFETY: semua panggilan Win32/OLE di bawah memakai jendela milik thread ini.
    unsafe {
        let ole_ok = OleInitialize(None).is_ok();
        let instance = GetModuleHandleW(None)?;
        let class = w!("GogoJarvisIsland");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: class,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        RegisterClassW(&wc);
        let strip_brush = CreateSolidBrush(ISL_COLORREF);
        let strip_class = w!("GogoJarvisIslandStrip");
        let strip_wc = WNDCLASSW {
            lpfnWndProc: Some(strip_wndproc),
            hInstance: instance.into(),
            lpszClassName: strip_class,
            hbrBackground: strip_brush,
            ..Default::default()
        };
        RegisterClassW(&strip_wc);
        let strip_hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED,
            strip_class,
            w!("GogoJarvisStrip"),
            WS_POPUP,
            0,
            0,
            100,
            10,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        let _ = SetLayeredWindowAttributes(strip_hwnd, Default::default(), 255, LWA_ALPHA);

        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW
                | WS_EX_TOPMOST
                | WS_EX_NOACTIVATE
                | WS_EX_NOREDIRECTIONBITMAP
                | WS_EX_TRANSPARENT
                | WS_EX_LAYERED,
            class,
            w!("GogoJarvis"),
            WS_POPUP,
            0,
            0,
            WIN_W as i32,
            WIN_H as i32,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        let drop_target: IDropTarget = DropTarget {
            hwnd,
            accepts_files: AtomicBool::new(false),
        }
        .into();
        let drop_registered = ole_ok && RegisterDragDrop(hwnd, &drop_target).is_ok();
        let now = Instant::now();
        let initial_mon = resolve_monitor(IslandMonitor::Primary);
        let view = Box::new(View {
            hwnd,
            strip_hwnd,
            strip_shown: false,
            strip_rect: None,
            strip_alpha: 255,
            gfx: None,
            scene: Scene {
                model: Model::default(),
                mode: Mode::None,
                player_open: Smooth::new(0.0),
                text: AssistantLayouts::default(),
                wait_key: String::new(),
                wait_since: now,
                media_at: now,
            },
            opacity: Smooth::new(0.0),
            outgoing: Vec::new(),
            w: Smooth::new(140.0),
            h: Smooth::new(36.0),
            r: Smooth::new(18.0),
            y: Smooth::new(-60.0),
            shown: false,
            hover: false,
            window_mode: window_mode_on_monitor(initial_mon),
            line_hover: false,
            idle_hover: false,
            hub_pinned: false,
            timer_focus: false,
            pomodoro_focus: false,
            meeting_focus: false,
            stack_page: 0,
            stack_origin: StackOrigin::Hub,
            pomo_quote: None,
            pomo_quote_seq: 0,
            inline_vol: None,
            lyric_track_key: String::new(),
            lyric_prev_idx: None,
            lyric_line_idx: None,
            lyric_prev_cur: None,
            lyric_prev_next_idx: None,
            lyric_prev_next: None,
            lyric_cur_cached: None,
            lyric_next_idx_cached: None,
            lyric_next_cached: None,
            lyric_dir: 1.0,
            lyric_anim_started: None,
            split_hover: false,
            split_focus_until: None,
            show_output_menu: false,
            lyrics_enabled: true,
            reduce_motion: false,
            hw_sampler: crate::hw_monitor::HwSampler::new(),
            hw_snapshot: crate::hw_monitor::HwSnapshot::default(),
            hw_sampled_at: None,
            output_devices: Vec::new(),
            shelf_scroll: 0.0,
            shelf_max_scroll: 0.0,
            drag_near: false,
            drag_files_over: false,
            prev_battery: read_battery_status(),
            low_battery_warned: false,
            wheel: WheelAccumulator::default(),
            hover_btn: None,
            tracking: false,
            started: now,
            last_frame: now,
            frame_timer: FrameTimer::new(),
            frame_anchor: None,
            region_pixels: None,
            region_split_pixels: None,
            region_split_left_pixels: None,
            idle_since: now,
            gaze: [Smooth::new(0.0); 2],
            mascot: Animator::new(now),
            place: Glide::new(HIDDEN_PLACE, now),
            pose: mascot::preset(Mood::Idle),
            place_now: HIDDEN_PLACE,
            mascot_due: now,
            hit: PlayerHit::default(),
            painted_notify_id: None,
            pressed_notify_id: None,
            pressed_notify_close: false,
            painted_alarm_id: None,
            pressed_alarm_id: None,
            pressed_mode: None,
            pressed_update: false,
            pressed_here: false,
            transparent: true,
            applied_hide_from_capture: false,
            capture_affinity_warned: false,
            current_monitor: initial_mon.0 as isize,
            cursor_watch: CursorWatch::start(hwnd),
        });
        // Jendela berlapis yang benar-benar tembus klik saat WS_EX_TRANSPARENT; isinya
        // tetap dari DirectComposition (alfa 255 = tidak mengubah apa pun).
        SetLayeredWindowAttributes(hwnd, Default::default(), 255, LWA_ALPHA)?;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(view) as isize);
        HWND_RAW.store(hwnd.0 as isize, Ordering::SeqCst);
        // Model mungkin sudah berubah sebelum jendela siap.
        let _ = PostMessageW(Some(hwnd), WM_MODEL, WPARAM(0), LPARAM(0));

        let hooks = [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_MOVESIZESTART, EVENT_SYSTEM_MOVESIZEEND),
            (EVENT_OBJECT_STATECHANGE, EVENT_OBJECT_LOCATIONCHANGE),
        ]
        .map(|(first, last)| {
            SetWinEventHook(
                first,
                last,
                None,
                Some(on_window_event),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        });
        if hooks.iter().any(|hook| hook.is_invalid()) {
            log::warn!("pulau: sebagian notifikasi keadaan jendela tidak dapat dipasang");
        }
        // Selalu pasang fallback periodik ringan agar pulau tidak pernah macet tersembunyi
        // bila aplikasi elevated atau overlay keluar tanpa memicu WinEvent foreground.
        SetTimer(Some(hwnd), WINDOW_MODE_FALLBACK_TIMER, 1500, None);
        let _ = PostMessageW(Some(hwnd), WM_WINDOW_MODE, WPARAM(0), LPARAM(0));
        let mut msg = MSG::default();
        'msg_loop: loop {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    break 'msg_loop;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let wait_handle = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut View)
                .as_mut()
                .and_then(|v| {
                    if v.frame_timer.is_due(Instant::now()) {
                        v.on_waitable_timer();
                    }
                    v.frame_timer.wait_handle()
                });
            let (count, ptr) = match wait_handle.as_ref() {
                Some(h) => (1, h as *const _),
                None => (0, std::ptr::null()),
            };
            let res = windows_sys::Win32::UI::WindowsAndMessaging::MsgWaitForMultipleObjectsEx(
                count,
                ptr,
                windows_sys::Win32::System::Threading::INFINITE,
                windows_sys::Win32::UI::WindowsAndMessaging::QS_ALLINPUT,
                windows_sys::Win32::UI::WindowsAndMessaging::MWMO_INPUTAVAILABLE,
            );
            if res == windows_sys::Win32::Foundation::WAIT_FAILED {
                break 'msg_loop;
            }
            if count == 1 && res == windows_sys::Win32::Foundation::WAIT_OBJECT_0 {
                if let Some(v) = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut View).as_mut() {
                    v.on_waitable_timer();
                }
            }
        }
        HWND_RAW.store(0, Ordering::SeqCst);
        if drop_registered {
            let _ = RevokeDragDrop(hwnd);
        }
        let raw = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        if raw != 0 {
            drop(Box::from_raw(raw as *mut View));
        }
        let _ = DestroyWindow(strip_hwnd);
        if !strip_brush.is_invalid() {
            let _ = DeleteObject(strip_brush.into());
        }
        for hook in hooks.into_iter().filter(|hook| !hook.is_invalid()) {
            let _ = UnhookWinEvent(hook);
        }
        if ole_ok {
            OleUninitialize();
        }
    }
    Ok(())
}

unsafe extern "system" fn on_window_event(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    object: i32,
    child: i32,
    _thread: u32,
    _time: u32,
) {
    if event == EVENT_SYSTEM_MOVESIZESTART {
        WINDOW_MOVESIZE_ACTIVE.store(true, Ordering::Release);
        let raw = HWND_RAW.load(Ordering::SeqCst);
        if raw != 0 {
            // SAFETY: callback di thread pesan pulau; batalkan status drag_near saat jendela mulai digeser.
            unsafe {
                let _ = PostMessageW(Some(HWND(raw as _)), WM_DRAG_NEAR, WPARAM(0), LPARAM(0));
            }
        }
        return;
    }
    if event == EVENT_SYSTEM_MOVESIZEEND {
        WINDOW_MOVESIZE_ACTIVE.store(false, Ordering::Release);
    } else if event != EVENT_SYSTEM_FOREGROUND
        && (object != OBJID_WINDOW.0 || child != 0 || hwnd != unsafe { GetForegroundWindow() })
    {
        return;
    }
    let raw = HWND_RAW.load(Ordering::SeqCst);
    if raw != 0 {
        // SAFETY: callback berada di thread pesan pulau; hanya meminta pengecekan ulang.
        unsafe {
            let _ = PostMessageW(Some(HWND(raw as _)), WM_WINDOW_MODE, WPARAM(0), LPARAM(0));
        }
    }
}

fn is_window_cloaked(hwnd: HWND) -> bool {
    use windows_sys::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
    let mut cloaked: u32 = 0;
    // SAFETY: `cloaked` adalah u32 lokal berukuran tepat 4 byte sesuai `DWMWA_CLOAKED`.
    let hr = unsafe {
        DwmGetWindowAttribute(
            hwnd.0 as _,
            DWMWA_CLOAKED as u32,
            std::ptr::addr_of_mut!(cloaked).cast(),
            std::mem::size_of::<u32>() as u32,
        )
    };
    hr == 0 && cloaked != 0
}

fn is_shell_desktop_window(hwnd: HWND) -> bool {
    let mut class = [0u16; 64];
    // SAFETY: membaca nama kelas jendela Windows ke buffer stack valid.
    let len = unsafe { GetClassNameW(hwnd, &mut class) };
    if len <= 0 {
        return false;
    }
    let name = String::from_utf16_lossy(&class[..len as usize]);
    matches!(
        name.as_str(),
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    )
}

fn resolve_monitor(choice: IslandMonitor) -> HMONITOR {
    // SAFETY: hanya membaca handle monitor Windows via MonitorFromPoint / EnumDisplayMonitors.
    unsafe {
        let primary = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
        match choice {
            IslandMonitor::Primary => primary,
            IslandMonitor::FollowCursor => {
                let mut pt = POINT::default();
                if GetCursorPos(&mut pt).is_ok() {
                    MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)
                } else {
                    primary
                }
            }
            IslandMonitor::Secondary => {
                struct Pick {
                    primary: HMONITOR,
                    found: Option<HMONITOR>,
                }
                unsafe extern "system" fn cb(
                    hmon: HMONITOR,
                    _hdc: HDC,
                    _rc: *mut RECT,
                    data: LPARAM,
                ) -> windows::core::BOOL {
                    let pick = unsafe { &mut *(data.0 as *mut Pick) };
                    let mut info = MONITORINFO {
                        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                        ..Default::default()
                    };
                    if unsafe { GetMonitorInfoW(hmon, &mut info).as_bool() }
                        && (info.dwFlags & MONITORINFOF_PRIMARY) == 0
                        && hmon != pick.primary
                    {
                        pick.found = Some(hmon);
                        return windows::core::BOOL(0);
                    }
                    windows::core::BOOL(1)
                }
                let mut pick = Pick {
                    primary,
                    found: None,
                };
                let _ = EnumDisplayMonitors(
                    None,
                    None,
                    Some(cb),
                    LPARAM(&mut pick as *mut Pick as isize),
                );
                pick.found.unwrap_or(primary)
            }
        }
    }
}

fn window_mode_on_monitor(monitor: HMONITOR) -> WindowMode {
    // SAFETY: hanya membaca jendela foreground dan geometri monitor Windows.
    unsafe {
        let foreground = GetForegroundWindow();
        let self_raw = HWND_RAW.load(Ordering::Relaxed);
        if foreground.is_invalid()
            || !IsWindowVisible(foreground).as_bool()
            || (GetWindowLongPtrW(foreground, GWL_EXSTYLE) & WS_EX_TOOLWINDOW.0 as isize) != 0
            || (self_raw != 0 && foreground.0 as isize == self_raw)
            || foreground == GetDesktopWindow()
            || foreground == GetShellWindow()
            || IsIconic(foreground).as_bool()
            || MonitorFromWindow(foreground, MONITOR_DEFAULTTONEAREST) != monitor
            || is_shell_desktop_window(foreground)
            || is_window_cloaked(foreground)
        {
            return WindowMode::Desktop;
        }
        if island::fullscreen_busy() {
            return WindowMode::Fullscreen;
        }
        if IsZoomed(foreground).as_bool() {
            return WindowMode::Maximized;
        }
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut bounds = RECT::default();
        if GetMonitorInfoW(monitor, &mut info).as_bool()
            && GetWindowRect(foreground, &mut bounds).is_ok()
        {
            let screen = info.rcMonitor;
            if bounds.left <= screen.left
                && bounds.top <= screen.top
                && bounds.right >= screen.right
                && bounds.bottom >= screen.bottom
            {
                return WindowMode::Fullscreen;
            }
        }
        WindowMode::Normal
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RepositionKind {
    DpiChanged,
    DisplayChanged,
}

fn should_drop_graphics_on_reposition(
    kind: RepositionKind,
    current_gfx_dpi: Option<u32>,
    new_dpi: u32,
    prev_monitor: isize,
    new_monitor: isize,
) -> bool {
    match kind {
        RepositionKind::DisplayChanged => current_gfx_dpi.is_some(),
        RepositionKind::DpiChanged => {
            current_gfx_dpi.is_some_and(|dpi| dpi != new_dpi)
                || (prev_monitor != 0 && prev_monitor != new_monitor && current_gfx_dpi.is_some())
        }
    }
}

fn target_window_rect(
    monitor_left: i32,
    monitor_top: i32,
    monitor_right: i32,
    dpi: u32,
) -> (i32, i32, i32, i32) {
    let scale = dpi.max(96) as f32 / 96.0;
    let (pw, ph) = ((WIN_W * scale) as i32, (WIN_H * scale) as i32);
    let x = monitor_left + ((monitor_right - monitor_left) - pw) / 2;
    (x, monitor_top, pw, ph)
}

unsafe extern "system" fn strip_wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SetWindowPos dapat mengirim WM_DPICHANGED saat posisi sedang diperbarui.
    if msg == WM_DISPLAYCHANGE {
        // SAFETY: mengirim pesan internal ke antrean jendela milik thread ini.
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_REPOSITION, WPARAM(1), LPARAM(0));
        }
        return LRESULT(0);
    }
    if msg == WM_DPICHANGED {
        // SAFETY: mengirim pesan internal ke antrean jendela milik thread ini.
        unsafe {
            let _ = PostMessageW(Some(hwnd), WM_REPOSITION, WPARAM(0), LPARAM(0));
        }
        return LRESULT(0);
    }
    if !matches!(
        msg,
        WM_MODEL
            | WM_REPOSITION
            | WM_WINDOW_MODE
            | WM_CURSOR_LINE_ENTER
            | WM_CURSOR_GAZE
            | WM_CURSOR_LINE_LEAVE
            | WM_DRAG_NEAR
            | WM_DRAG_HOVER
            | WM_TIMER
            | WM_POWERBROADCAST
            | WM_SETTINGCHANGE
            | WM_MOUSEACTIVATE
            | WM_MOUSEMOVE
            | WM_MOUSEWHEEL
            | WM_SETCURSOR
            | MOUSE_LEAVE
            | WM_LBUTTONDOWN
            | WM_LBUTTONUP
    ) {
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    }
    // SAFETY: GWLP_USERDATA berisi Box<View> milik jendela ini (atau 0 saat dibuat).
    let view = unsafe { (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut View).as_mut() };
    let Some(view) = view else {
        return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
    };
    match msg {
        WM_MODEL => {
            view.on_model();
            LRESULT(0)
        }
        WM_REPOSITION => {
            let kind = if wp.0 != 0 {
                RepositionKind::DisplayChanged
            } else {
                RepositionKind::DpiChanged
            };
            view.on_reposition(kind);
            LRESULT(0)
        }
        WM_WINDOW_MODE => {
            view.refresh_window_mode();
            LRESULT(0)
        }
        WM_CURSOR_LINE_ENTER => {
            if view.scene.mode == Mode::CollapsedLine && !view.line_hover {
                view.line_hover = true;
                view.on_model();
            }
            LRESULT(0)
        }
        WM_CURSOR_LINE_LEAVE => {
            if view.line_hover && !view.tracking {
                let mut pt = POINT::default();
                let mut wr = RECT::default();
                // SAFETY: struct `POINT` dan `RECT` valid di stack; `hwnd` milik thread ini.
                let still_inside = unsafe {
                    GetCursorPos(&mut pt).is_ok() && GetWindowRect(hwnd, &mut wr).is_ok()
                } && view.line_hover_watch_bounds(wr).contains(pt.x, pt.y);
                if still_inside {
                    view.sync_cursor_watch();
                } else {
                    view.line_hover = false;
                    view.hover = false;
                    view.timer_focus = false;
                    view.hover_btn = None;
                    view.idle_hover = false;
                    view.on_model();
                }
            }
            LRESULT(0)
        }
        WM_CURSOR_GAZE => {
            if !view.tracking && view.scene.mode == Mode::Idle && view.mascot.mood() != Mood::Sleep
            {
                let mut wr = RECT::default();
                // SAFETY: `hwnd` adalah jendela aktif thread ini.
                if unsafe { GetWindowRect(hwnd, &mut wr) }.is_ok() {
                    let scale = view.scale();
                    let sx = wp.0 as isize as i32;
                    let sy = lp.0 as i32;
                    view.gaze_for_window_dip(
                        (sx - wr.left) as f32 / scale,
                        (sy - wr.top) as f32 / scale,
                    );
                }
            }
            LRESULT(0)
        }
        WM_DRAG_NEAR => {
            let near = wp.0 != 0 && !is_window_movesize_active();
            if view.drag_near != near {
                view.drag_near = near;
                if !near {
                    view.drag_files_over = false;
                }
                view.on_model();
            }
            LRESULT(0)
        }
        WM_DRAG_HOVER => {
            let over = wp.0 != 0;
            if view.drag_files_over != over {
                view.drag_files_over = over;
                view.schedule_anim();
            }
            LRESULT(0)
        }
        WM_TIMER if wp.0 == FRAME_TIMER => {
            view.on_waitable_timer();
            LRESULT(0)
        }
        WM_TIMER if wp.0 == WINDOW_MODE_FALLBACK_TIMER => {
            view.refresh_window_mode();
            if view.shown && view.scene.mode != Mode::None {
                view.ensure_topmost();
            }
            LRESULT(0)
        }
        WM_POWERBROADCAST => {
            if matches!(wp.0 as u32, PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND) {
                view.on_power_resume();
            } else {
                view.check_battery_events();
                view.frame();
            }
            LRESULT(1)
        }
        WM_SETTINGCHANGE => LRESULT(0),
        // Klik di pulau tidak boleh merebut fokus dari aplikasi yang sedang dipakai.
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_MOUSEMOVE => {
            if !view.tracking {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: hwnd,
                    dwHoverTime: 0,
                };
                // SAFETY: struktur lengkap untuk jendela ini.
                view.tracking = unsafe { TrackMouseEvent(&mut tme) }.is_ok();
                if view.tracking {
                    view.sync_cursor_watch();
                }
            }
            let scale = view.scale();
            let x = (lp.0 & 0xffff) as i16 as f32 / scale;
            let y = ((lp.0 >> 16) & 0xffff) as i16 as f32 / scale;
            let ly = y - view.y.value;
            view.pointer_moved(x, y);
            let inside_main = view.is_inside_main(x, ly);
            if view.split_focus_until.is_some()
                && !view.w.moving()
                && !view.h.moving()
                && inside_main
            {
                view.split_focus_until = None;
            }
            if view.scene.mode == Mode::CollapsedLine {
                view.line_hover = true;
                view.on_model();
            } else if matches!(view.scene.mode, Mode::Idle | Mode::Hub) {
                if view.mascot.mood() == Mood::Sleep {
                    // Kursor mendekat: bangun.
                    view.idle_since = Instant::now();
                    view.mascot.set_mood(Mood::Idle, Instant::now());
                    view.mascot_due = Instant::now();
                    view.sync_cursor_watch();
                    view.schedule_anim();
                }
                view.gaze_for_window_dip(x, y);
            } else if should_expand_main_on_hover(view.scene.mode, view.split_hover, inside_main) {
                match view.scene.mode {
                    Mode::Mini => {
                        view.hover = true;
                        view.on_model();
                    }
                    m if m.is_timer_or_sw() && !view.timer_focus => {
                        view.timer_focus = true;
                        view.on_model();
                    }
                    m if m.is_pomodoro() && !view.pomodoro_focus => {
                        view.pomodoro_focus = true;
                        view.on_model();
                    }
                    _ => {}
                }
            }
            LRESULT(0)
        }
        WM_MOUSEWHEEL => {
            let delta = ((wp.0 >> 16) as i16) as i32;
            let mut pt = POINT {
                x: (lp.0 & 0xffff) as i16 as i32,
                y: ((lp.0 >> 16) & 0xffff) as i16 as i32,
            };
            // SAFETY: `hwnd` milik thread ini; konversi koordinat layar ke client.
            let _ = unsafe { ScreenToClient(hwnd, &mut pt) };
            let scale = view.scale();
            view.mouse_wheel(pt.x as f32 / scale, pt.y as f32 / scale, delta);
            LRESULT(0)
        }
        MOUSE_LEAVE => {
            view.tracking = false;
            view.pressed_notify_id = None;
            view.pressed_notify_close = false;
            view.pressed_alarm_id = None;
            view.pressed_mode = None;
            view.pressed_update = false;
            view.pressed_here = false;
            view.split_hover = false;
            if view.scene.mode == Mode::Idle {
                view.gaze_from_cursor_screen();
            }
            let split_protected = view
                .split_focus_until
                .is_some_and(|until| Instant::now() < until);
            if !split_protected && view.clear_leave_focus() {
                view.on_model();
            }
            if view.hover_btn.is_some() || view.idle_hover {
                view.hover_btn = None;
                view.idle_hover = false;
                view.on_model();
            }
            LRESULT(0)
        }
        // Kursor tangan saat di atas tombol interaktif.
        WM_SETCURSOR => {
            if view.hover_btn.is_some() && (lp.0 & 0xffff) == 1 {
                // SAFETY: kursor sistem bawaan, tidak perlu dilepas.
                unsafe {
                    if let Ok(cursor) = LoadCursorW(None, IDC_HAND) {
                        SetCursor(Some(cursor));
                    }
                }
                return LRESULT(1);
            }
            unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
        }
        WM_LBUTTONDOWN => {
            let scale = view.scale();
            let x = (lp.0 & 0xffff) as i16 as f32 / scale;
            let y = ((lp.0 >> 16) & 0xffff) as i16 as f32 / scale;
            view.press(x, y);
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            let scale = view.scale();
            let x = (lp.0 & 0xffff) as i16 as f32 / scale;
            let y = ((lp.0 >> 16) & 0xffff) as i16 as f32 / scale;
            view.click(x, y);
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

impl View {
    fn scale(&self) -> f32 {
        self.gfx
            .as_ref()
            .map_or_else(|| self.window_dpi(), |g| g.dpi) as f32
            / 96.0
    }

    fn window_dpi(&self) -> u32 {
        // SAFETY: jendela milik thread ini.
        unsafe { GetDpiForWindow(self.hwnd) }.max(96)
    }

    fn update_gaze(&mut self, target: [f32; 2]) {
        if self.gaze.map(|axis| axis.target) != target {
            for (axis, value) in self.gaze.iter_mut().zip(target) {
                axis.target = value;
            }
            self.schedule_anim();
        }
    }

    fn gaze_for_window_dip(&mut self, x: f32, y: f32) {
        if self.scene.mode != Mode::Idle {
            return;
        }
        let show_batt = self.scene.model.battery && read_battery_status().is_some();
        let (cam, mic) = if self.scene.model.privacy_enabled {
            (
                self.scene.model.privacy.visible_cam(),
                self.scene.model.privacy.visible_mic(),
            )
        } else {
            (false, false)
        };
        let (w, _, _) = idle_dimensions_with_privacy(self.scene.model.clock, show_batt, cam, mic);
        let (mx, my) = (
            (WIN_W - w) / 2.0 + self.place_now.dx,
            self.y.value + self.notch_inset() + self.place_now.cy,
        );
        let dx = x - mx;
        let dy = y - my;
        if dx * dx + dy * dy > NEAR_ZONE * NEAR_ZONE {
            self.update_gaze([0.0; 2]);
        } else {
            self.update_gaze([(dx / 9.0).clamp(-5.0, 5.0), (dy / 5.0).clamp(-2.0, 2.0)]);
        }
    }

    fn gaze_from_cursor_screen(&mut self) {
        if self.mascot.mood() == Mood::Sleep {
            self.update_gaze([0.0; 2]);
            return;
        }
        let mut pt = POINT::default();
        let mut wr = RECT::default();
        // SAFETY: struct `POINT` dan `RECT` valid di stack; `self.hwnd` valid.
        let ok =
            unsafe { GetCursorPos(&mut pt).is_ok() && GetWindowRect(self.hwnd, &mut wr).is_ok() };
        if ok {
            let s = self.scale();
            self.gaze_for_window_dip((pt.x - wr.left) as f32 / s, (pt.y - wr.top) as f32 / s);
        } else {
            self.update_gaze([0.0; 2]);
        }
    }

    fn expected_region_bounds(&self) -> (i32, i32, i32, i32) {
        window_region_bounds_px(
            self.scene.model.style,
            self.scene.mode,
            self.line_hover,
            self.w.value,
            self.h.value,
            self.y.value,
            self.scale(),
        )
    }

    fn line_hover_watch_bounds(&self, wr: RECT) -> PxRect {
        let region_bounds = self
            .region_pixels
            .unwrap_or_else(|| self.expected_region_bounds());
        line_hover_watch_px(
            self.scene.model.style,
            wr.left,
            wr.top,
            region_bounds,
            self.scale(),
        )
    }

    fn sync_cursor_watch(&self) {
        if !self.shown || self.scene.mode == Mode::None {
            self.cursor_watch.set(WatchMode::Parked);
            self.cursor_watch.set_drag_and_follow(None, false);
            return;
        }
        let mut wr = RECT::default();
        // SAFETY: `self.hwnd` valid di thread ini.
        if unsafe { GetWindowRect(self.hwnd, &mut wr) }.is_err() {
            self.cursor_watch.set(WatchMode::Parked);
            self.cursor_watch.set_drag_and_follow(None, false);
            return;
        }
        let s = self.scale();
        let follow = self.scene.model.monitor == IslandMonitor::FollowCursor;
        let drag_zone = (self.scene.model.shelf_enabled
            && self.window_mode != WindowMode::Fullscreen)
            .then(|| drop_drag_zone_px(wr.left, wr.top, s));
        self.cursor_watch.set_drag_and_follow(drag_zone, follow);

        if self.line_hover && !self.tracking {
            self.cursor_watch.set(WatchMode::CollapsedLineLeave(
                self.line_hover_watch_bounds(wr),
            ));
            return;
        }
        match self.scene.mode {
            Mode::CollapsedLine => {
                self.cursor_watch
                    .set(WatchMode::CollapsedLine(collapsed_line_watch_px(
                        self.scene.model.style,
                        wr.left,
                        wr.top,
                        s,
                    )));
            }
            Mode::Idle if self.mascot.target_mood() != Mood::Sleep => {
                let cx = WIN_W / 2.0;
                let inset = notch_top_inset(self.scene.model.style, self.h.target);
                let cy = target_y(self.scene.model.style, Mode::Idle, self.h.target)
                    + inset
                    + self.h.target / 2.0;
                self.cursor_watch.set(WatchMode::IdleGaze {
                    center_x_px: wr.left + (cx * s).round() as i32,
                    center_y_px: wr.top + (cy * s).round() as i32,
                    radius_px: (NEAR_ZONE * s).ceil() as i32,
                });
            }
            _ => self.cursor_watch.set(WatchMode::Parked),
        }
    }

    fn refresh_window_mode(&mut self) {
        let mon = if self.current_monitor != 0 {
            HMONITOR(self.current_monitor as _)
        } else {
            resolve_monitor(self.scene.model.monitor)
        };
        let mode = window_mode_on_monitor(mon);
        if self.window_mode != mode {
            if matches!(self.window_mode, WindowMode::Desktop | WindowMode::Normal)
                || matches!(mode, WindowMode::Desktop | WindowMode::Normal)
            {
                self.line_hover = false;
                self.hover = false;
                self.timer_focus = false;
                self.pomodoro_focus = false;
                self.meeting_focus = false;
                self.stack_page = 0;
            }
            self.window_mode = mode;
            self.on_model();
        }
    }

    fn on_model(&mut self) {
        let now = Instant::now();
        let model = overlay::snapshot();
        if model.reduce_motion != self.reduce_motion {
            self.reduce_motion = model.reduce_motion;
            self.schedule_anim();
        }
        if model.hide_from_capture != self.applied_hide_from_capture {
            self.set_capture_hidden(model.hide_from_capture);
        } else {
            self.capture_affinity_warned = false;
        }
        let was = self.scene.mode;
        let can_reveal = self.window_mode.shows_line(model.effective_visibility());
        if !can_reveal {
            self.line_hover = false;
        }
        if self.scene.model.monitor != model.monitor && self.shown {
            self.position_on_target_monitor();
        }
        if model.shelf.len() != self.scene.model.shelf.len() {
            self.shelf_scroll = self.shelf_scroll.min(self.shelf_max_scroll);
        }
        let hints = UiHints {
            media_hover: self.hover,
            idle_hover: self.idle_hover,
            line_hover: self.line_hover,
            hub_pinned: self.hub_pinned,
            timer_focus: self.timer_focus,
            pomodoro_focus: self.pomodoro_focus,
            meeting_focus: self.meeting_focus,
            shelf_drag: self.drag_near,
            lyrics_hidden: !self.lyrics_enabled,
        };
        let mode = mode_with_hints(&model, hints, self.window_mode);
        if mode == Mode::Hub {
            self.stack_origin = StackOrigin::Hub;
        } else if mode.is_media() {
            self.stack_origin = StackOrigin::Player;
        }
        if !mode.is_media() {
            self.hover = false;
            self.show_output_menu = false;
        }
        if !mode.is_timer_or_sw() {
            self.timer_focus = false;
        }
        if !mode.is_pomodoro() {
            self.pomodoro_focus = false;
        }
        if mode != Mode::Meeting {
            self.meeting_focus = false;
        }
        let pages = stack_pages(&model);
        if !matches!(mode, Mode::Hub | Mode::Player)
            || !pages.iter().any(|&p| stack_page_id(p) == self.stack_page)
        {
            self.stack_page = 0;
        }
        if mode != Mode::Shelf {
            self.shelf_scroll = 0.0;
            self.drag_files_over = false;
        }
        let media_at = if model.media == self.scene.model.media {
            self.scene.media_at
        } else {
            now
        };
        let style_changed = self.scene.model.style != model.style;
        let next_key = mode.scene_key(model.assistant.state);
        if next_key == was.scene_key(self.scene.model.assistant.state) && !style_changed {
            self.scene.model = model;
            self.scene.mode = mode;
            self.scene.player_open.target = mode.player_target();
            self.scene.media_at = media_at;
            if mode == Mode::CollapsedLine && self.shown && !style_changed {
                return;
            }
        } else {
            let old_battery = if self.scene.model.battery {
                read_battery_status()
            } else {
                None
            };
            let frame = self.scene_frame(now, Local::now(), old_battery);
            let old = std::mem::replace(
                &mut self.scene,
                Scene {
                    model,
                    mode,
                    player_open: Smooth::new(mode.player_target()),
                    text: AssistantLayouts::default(),
                    media_at,
                    wait_key: String::new(),
                    wait_since: now,
                },
            );
            // Ambil kembali opacity terakhir jika segera kembali ke tampilan sebelumnya.
            let resume = self
                .outgoing
                .iter()
                .position(|old| {
                    old.scene.mode.scene_key(old.scene.model.assistant.state) == next_key
                })
                .map(|index| self.outgoing.remove(index));
            if was != Mode::None && self.opacity.value > 0.0 {
                let mut opacity = self.opacity;
                opacity.target = 0.0;
                self.outgoing.push(FadingScene {
                    scene: old,
                    frame,
                    opacity,
                });
            }
            self.opacity = Smooth::new(resume.as_ref().map_or(0.0, |old| old.opacity.value));
            self.opacity.target = if mode == Mode::None { 0.0 } else { 1.0 };
            if let Some(earlier) = resume {
                self.scene.text = earlier.scene.text;
                self.scene.wait_key = earlier.scene.wait_key;
                self.scene.wait_since = earlier.scene.wait_since;
            }
        }
        if mode == Mode::Idle && was != Mode::Idle {
            self.idle_since = now;
            self.gaze = [Smooth::new(0.0); 2];
        }

        if mode == Mode::None {
            // Naik kembali ke luar layar, lalu jendela disembunyikan (lihat frame()).
            self.target_size(self.w.value, self.h.value, self.r.value);
            self.y.target = target_y(self.scene.model.style, Mode::None, self.h.value);
        } else {
            if !self.shown {
                self.appear();
            } else if mode != was || mode == Mode::CollapsedLine {
                self.ensure_topmost();
            }
            self.y.target = target_y(self.scene.model.style, mode, self.h.value);
        }
        let card_interactive =
            mode == Mode::Card && self.scene.model.assistant.card_action.is_some();
        let click_through = matches!(
            mode,
            Mode::CollapsedLine | Mode::Compact | Mode::Card | Mode::HudPeek | Mode::UpdateLine
        ) && !card_interactive
            && !self.drag_near
            && !(can_reveal && self.line_hover);
        self.set_click_through(mode == Mode::None || click_through);
        if mode != Mode::None && (self.region_pixels.is_none() || self.line_hover) {
            self.region();
        }
        self.retarget_mascot(was, now);
        self.sync_cursor_watch();
        self.schedule_anim();
    }

    /// Letak dan suasana maskot untuk mode sekarang. Maskot satu objek: berpindah mode
    /// berarti meluncur ke letak baru sambil berganti ekspresi, bukan diganti.
    fn retarget_mascot(&mut self, was: Mode, now: Instant) {
        let before = (self.place.target(), self.mascot.target_mood());
        let model = &self.scene.model;
        let mode = self.scene.mode;
        let show_batt = model.battery && read_battery_status().is_some();
        let (cam, mic) = if model.privacy_enabled {
            (model.privacy.visible_cam(), model.privacy.visible_mic())
        } else {
            (false, false)
        };
        let place = match mode {
            Mode::Idle => idle_place(model.clock, show_batt, cam, mic),
            Mode::Hub if self.stack_page == 0 => {
                let has_priv = model.privacy_enabled && model.privacy.any_visible();
                Place {
                    dx: 30.0,
                    cy: if has_priv { 66.0 } else { 68.0 },
                    size: 22.0,
                    alpha: 1.0,
                }
            }
            Mode::Compact | Mode::Greet | Mode::VoiceInvite | Mode::Meeting => Place {
                dx: 24.0,
                cy: MINI_HEIGHT / 2.0,
                size: 28.0,
                alpha: 1.0,
            },
            Mode::Card => Place {
                dx: 28.0,
                cy: 44.0,
                size: 24.0,
                alpha: 1.0,
            },
            _ => Place {
                alpha: 0.0,
                ..self.place.target()
            },
        };
        if was == Mode::None || self.place_now.alpha <= 0.01 && place.alpha > 0.0 {
            // Muncul dari luar layar / dari mode tanpa maskot: langsung di tempatnya.
            self.place.jump(
                Place {
                    alpha: 0.0,
                    ..place
                },
                now,
            );
        }
        self.place.set(place, now);

        let a = &model.assistant;
        let expressive = model.mascot_expressive;
        let mood = match mode {
            Mode::Compact => Mood::Listen,
            Mode::Card => match a.state {
                AssistantState::Thinking => Mood::Think,
                AssistantState::Listening => Mood::Listen,
                _ if expressive && mascot::is_thanks(&a.partial) => Mood::Thanks,
                _ if expressive && mascot::is_apology(&a.reply) => Mood::Oops,
                _ => Mood::Speak,
            },
            Mode::Greet | Mode::VoiceInvite | Mode::Hub | Mode::Meeting => Mood::Idle,
            _ => self.resting_mood(),
        };
        let fresh = !matches!(was, Mode::Compact | Mode::Card | Mode::Greet);
        if mode == Mode::Greet && was != Mode::Greet {
            self.mascot.greet_then(Mood::Idle, now);
        } else if mode == Mode::Compact && fresh {
            // Dipanggil (wake word/pintasan): sapa singkat lalu mendengar.
            self.mascot.greet_then(Mood::Listen, now);
        } else {
            self.mascot.set_mood(mood, now);
        }
        // Hanya perubahan maskot yang memajukan pose seketika; pembaruan isi biasa
        // (teks, lagu) tetap menunggu jadwal fps maskot.
        if mode == Mode::Greet && was != Mode::Greet
            || mode == Mode::Compact && fresh
            || before != (self.place.target(), self.mascot.target_mood())
        {
            self.mascot_due = now;
        }
    }

    /// Suasana siaga: tidur kalau lama tak disentuh, sayu kalau larut malam.
    fn resting_mood(&self) -> Mood {
        if !self.scene.model.mascot_expressive {
            return Mood::Idle;
        }
        // Hanya periode siaga yang sedang berjalan yang dihitung: kembali ke Idle setelah
        // lagu/notifikasi berarti mulai segar lagi (idle_since di-reset di on_model).
        if self.scene.mode == Mode::Idle && self.idle_since.elapsed() >= SLEEP_AFTER {
            Mood::Sleep
        } else if mascot::is_late(Local::now().hour()) {
            Mood::Late
        } else {
            Mood::Idle
        }
    }

    fn ensure_topmost(&self) {
        // SAFETY: menjaga z-order `HWND_TOPMOST` tanpa merebut fokus atau mengubah posisi/ukuran.
        unsafe {
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
            if self.strip_shown {
                let _ = SetWindowPos(
                    self.strip_hwnd,
                    Some(self.hwnd),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }

    fn sync_strip(&mut self) {
        let style = self.scene.model.style;
        let mode = self.scene.mode;
        let show = self.shown
            && style == IslandStyle::Notch
            && mode != Mode::None
            && mode != Mode::CollapsedLine
            && self.y.value > -MAC_TOP_STRIP_HEIGHT + 1.0;
        if !show {
            if self.strip_shown {
                // SAFETY: `self.strip_hwnd` milik thread ini.
                unsafe {
                    let _ = ShowWindow(self.strip_hwnd, SW_HIDE);
                }
                self.strip_shown = false;
            }
            return;
        }
        let mon = resolve_monitor(self.scene.model.monitor);
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: `info` valid untuk `GetMonitorInfoW`.
        if !unsafe { GetMonitorInfoW(mon, &mut info).as_bool() } {
            return;
        }
        let rc = info.rcMonitor;
        let scale = self.scale();
        let strip_h_px = (MAC_TOP_STRIP_HEIGHT * scale).round().max(1.0) as i32;
        let rect = (rc.left, rc.top, (rc.right - rc.left).max(1), strip_h_px);
        let slide = (1.0 + self.y.value / (self.h.value + MAC_TOP_STRIP_HEIGHT)).clamp(0.0, 1.0);
        let alpha = (backdrop_alpha(self.h.value) * slide * 255.0).round() as u8;
        // SAFETY: `self.strip_hwnd` dan `self.hwnd` milik thread ini.
        unsafe {
            if alpha != self.strip_alpha {
                let _ = SetLayeredWindowAttributes(
                    self.strip_hwnd,
                    Default::default(),
                    alpha,
                    LWA_ALPHA,
                );
                self.strip_alpha = alpha;
            }
            if self.strip_rect != Some(rect) || !self.strip_shown {
                let flags = SWP_NOACTIVATE
                    | if self.strip_shown {
                        SET_WINDOW_POS_FLAGS(0)
                    } else {
                        SWP_SHOWWINDOW
                    };
                let _ = SetWindowPos(
                    self.strip_hwnd,
                    Some(self.hwnd),
                    rect.0,
                    rect.1,
                    rect.2,
                    rect.3,
                    flags,
                );
                self.strip_rect = Some(rect);
                self.strip_shown = true;
            }
        }
    }

    /// Tampilkan jendela di monitor target, mulai dari luar layar (turun).
    fn appear(&mut self) {
        self.position_on_target_monitor();
        self.y = Smooth::new(-(self.h.value + 30.0));
        self.region();
        // SAFETY: jendela milik thread ini.
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
        self.ensure_topmost();
        self.shown = true;
    }

    fn hw_monitor_open(&self) -> bool {
        self.shown
            && matches!(self.scene.mode, Mode::Hub | Mode::Player)
            && self.stack_page == 4
            && self.scene.model.hw_monitor_enabled
    }

    fn on_power_resume(&mut self) {
        let now = Instant::now();
        self.last_frame = now;
        self.mascot_due = now;
        self.frame_anchor = None;
        self.frame_timer.cancel(self.hwnd);
        // Reset DXGI/DirectComposition setelah sleep agar swapchain/output tidak macet
        // jika GPU reset atau monitor eksternal dicabut saat komputer tidur.
        self.drop_graphics();
        self.hit = PlayerHit::default();
        self.position_on_target_monitor();
        self.refresh_window_mode();
        self.sync_cursor_watch();
        self.check_battery_events();
        self.frame();
    }

    fn on_reposition(&mut self, kind: RepositionKind) {
        if kind == RepositionKind::DisplayChanged {
            if self.gfx.is_some() {
                self.drop_graphics();
                self.hit = PlayerHit::default();
            }
            if let Some(app) = APP.get() {
                if let Some(win) = tauri::Manager::get_webview_window(app, crate::windows::SETTINGS)
                {
                    let _ = tauri::Emitter::emit(&win, "display://changed", ());
                }
            }
        }
        if self.shown {
            self.position_on_target_monitor();
            self.schedule_anim();
        } else {
            let prev_monitor = self.current_monitor;
            let next_monitor = resolve_monitor(self.scene.model.monitor).0 as isize;
            self.current_monitor = next_monitor;
            let dpi = self.window_dpi();
            if should_drop_graphics_on_reposition(
                kind,
                self.gfx.as_ref().map(|g| g.dpi),
                dpi,
                prev_monitor,
                next_monitor,
            ) {
                self.drop_graphics();
                self.hit = PlayerHit::default();
            }
            self.sync_cursor_watch();
        }
        self.refresh_window_mode();
    }

    fn position_on_target_monitor(&mut self) {
        let prev_monitor = self.current_monitor;
        match self.place_on_target_monitor() {
            Ok((dpi, mon)) => {
                let next_monitor = mon.0 as isize;
                self.current_monitor = next_monitor;
                if should_drop_graphics_on_reposition(
                    RepositionKind::DpiChanged,
                    self.gfx.as_ref().map(|g| g.dpi),
                    dpi,
                    prev_monitor,
                    next_monitor,
                ) {
                    self.drop_graphics();
                    self.hit = PlayerHit::default();
                }
                self.sync_cursor_watch();
            }
            Err(e) => log::warn!("pulau: gagal memosisikan jendela di monitor target: {e}"),
        }
    }

    fn place_on_target_monitor(&self) -> Result<(u32, HMONITOR)> {
        // SAFETY: jendela milik thread ini.
        unsafe {
            let mon = resolve_monitor(self.scene.model.monitor);
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if !GetMonitorInfoW(mon, &mut info).as_bool() {
                return Err(Error::from_thread());
            }
            let rc = info.rcMonitor;
            if MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST) != mon {
                SetWindowPos(
                    self.hwnd,
                    Some(HWND_TOPMOST),
                    rc.left,
                    rc.top,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOACTIVATE,
                )?;
            }
            let dpi = self.window_dpi();
            let (x, y, pw, ph) = target_window_rect(rc.left, rc.top, rc.right, dpi);
            SetWindowPos(self.hwnd, Some(HWND_TOPMOST), x, y, pw, ph, SWP_NOACTIVATE)?;
            Ok((dpi, mon))
        }
    }

    fn set_click_through(&mut self, on: bool) {
        if on == self.transparent {
            return;
        }
        self.transparent = on;
        // SAFETY: hanya mengubah satu bit gaya jendela milik thread ini.
        unsafe {
            if on && self.tracking {
                let mut tme = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE | TME_CANCEL,
                    hwndTrack: self.hwnd,
                    dwHoverTime: 0,
                };
                let _ = TrackMouseEvent(&mut tme);
                self.tracking = false;
            }
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            let bit = WS_EX_TRANSPARENT.0 as isize;
            SetWindowLongPtrW(
                self.hwnd,
                GWL_EXSTYLE,
                if on { ex | bit } else { ex & !bit },
            );
            let _ = SetWindowPos(
                self.hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
            );
        }
    }

    fn set_capture_hidden(&mut self, hide: bool) {
        let affinity = if hide {
            WDA_EXCLUDEFROMCAPTURE
        } else {
            WDA_NONE
        };
        // SAFETY: `self.hwnd` dan `self.strip_hwnd` jendela tingkat atas milik thread ini.
        let strip_res = unsafe { SetWindowDisplayAffinity(self.strip_hwnd, affinity) };
        if let Err(e) = strip_res {
            log::warn!("pulau: SetWindowDisplayAffinity strip({hide}): {e}");
        }
        match unsafe { SetWindowDisplayAffinity(self.hwnd, affinity) } {
            Ok(()) => {
                self.applied_hide_from_capture = hide;
                self.capture_affinity_warned = false;
            }
            Err(e) => {
                log::warn!("pulau: SetWindowDisplayAffinity({hide}): {e}");
                if !self.capture_affinity_warned {
                    if let Some(app) = APP.get() {
                        let msg = crate::i18n::text(
                            self.scene.model.language,
                            "island_capture_hide_failed",
                        );
                        let mut delivered = false;
                        if let Some(win) =
                            tauri::Manager::get_webview_window(app, crate::windows::SETTINGS)
                        {
                            if win.is_visible().unwrap_or(false)
                                && tauri::Emitter::emit(&win, "settings://toast", msg).is_ok()
                            {
                                delivered = true;
                            }
                        }
                        if crate::assistant::say_if_completely_idle(app, msg) {
                            delivered = true;
                        }
                        if delivered {
                            self.capture_affinity_warned = true;
                        }
                    }
                }
            }
        }
    }

    fn effective_fps(&self) -> u8 {
        effective_island_fps(self.scene.model.mascot_fps)
    }

    fn frame_period(&self) -> Duration {
        Duration::from_micros(u64::from(frame_interval_us(self.effective_fps())))
    }

    fn on_waitable_timer(&mut self) {
        self.frame_timer.armed_until = None;
        self.frame();
    }

    /// Jadwalkan frame animasi segera, tetap dibatasi sesuai FPS Dynamic Island.
    fn schedule_anim(&mut self) {
        let now = Instant::now();
        if self.frame_anchor.is_some() && self.frame_timer.armed_until.is_some() {
            return;
        }
        let period = self.frame_period();
        let due = if now.saturating_duration_since(self.last_frame) >= period {
            self.last_frame = now;
            now
        } else {
            self.last_frame + period
        };
        self.frame_anchor = Some(due);
        self.frame_timer.arm_until(self.hwnd, due, now);
    }

    /// Jadwalkan frame animasi berikutnya menjaga irama tepat tanpa drift.
    fn schedule_next_frame(&mut self, now: Instant) {
        let period = self.frame_period();
        let base = self.frame_anchor.unwrap_or(now);
        let mut due = base + period;
        if due <= now {
            due = now + period;
        }
        self.frame_anchor = Some(due);
        self.frame_timer.arm_until(self.hwnd, due, now);
    }

    /// Matikan timer atau jadwalkan bangun lagi setelah jeda statis `ms`.
    fn schedule_delay(&mut self, ms: u32, now: Instant) {
        self.frame_anchor = None;
        if ms == 0 {
            self.frame_timer.cancel(self.hwnd);
        } else {
            let due = now + Duration::from_millis(u64::from(ms));
            self.frame_timer.arm_until(self.hwnd, due, now);
        }
    }

    fn frame(&mut self) {
        let mode = self.scene.mode;
        if mode == Mode::None && !self.shown {
            self.schedule_delay(0, Instant::now());
            return;
        }
        let now = Instant::now();
        if self.pomo_quote.is_some_and(|(_, until)| until <= now) {
            self.pomo_quote = None;
        }
        if self.inline_vol.is_some_and(|(_, _, until)| until <= now) {
            self.inline_vol = None;
        }
        if self.split_focus_until.is_some_and(|until| now >= until) {
            self.split_focus_until = None;
            if !self.tracking && self.clear_leave_focus() {
                self.on_model();
                return;
            }
        }
        if self.lyric_anim_started.is_some_and(|t0| {
            now.saturating_duration_since(t0).as_secs_f32() >= LYRIC_TRANSITION_SECS
        }) {
            self.lyric_anim_started = None;
        }
        if let Some(next_phase) = overlay::tick_pomodoro(now, APP.get()) {
            let msg = if next_phase == PomodoroPhase::Focus {
                "Lanjut fokus!"
            } else {
                "Waktunya istirahat!"
            };
            self.pomo_quote = Some((msg, now + Duration::from_secs(3)));
            self.on_model();
            return;
        }
        if mode == Mode::HudPeek
            && self
                .scene
                .model
                .volume_hud
                .as_ref()
                .map_or(true, |h| h.until <= now)
        {
            overlay::clear_expired_volume_hud(now);
            self.on_model();
            return;
        }
        if mode == Mode::Greet
            && self
                .scene
                .model
                .greeting
                .as_ref()
                .map_or(true, |g| g.until <= now)
        {
            overlay::clear_expired_greeting(now);
            self.on_model();
            return;
        }
        let dt = now.duration_since(self.last_frame).as_secs_f32().min(0.1);
        self.last_frame = now;

        let clock_now = Local::now();
        self.check_battery_events();
        let battery = if self.scene.model.battery {
            read_battery_status()
        } else {
            None
        };
        let show_battery = battery.is_some();
        let (cam_priv, mic_priv) = if self.scene.model.privacy_enabled {
            (
                self.scene.model.privacy.visible_cam(),
                self.scene.model.privacy.visible_mic(),
            )
        } else {
            (false, false)
        };

        match mode {
            Mode::CollapsedLine => {
                self.target_size(COLLAPSED_LINE_WIDTH, COLLAPSED_LINE_HEIGHT, 2.0)
            }
            Mode::Idle => {
                let (w, h, r) = idle_dimensions_with_privacy(
                    self.scene.model.clock,
                    show_battery,
                    cam_priv,
                    mic_priv,
                );
                self.target_size(w, h, r);
                let place = idle_place(self.scene.model.clock, show_battery, cam_priv, mic_priv);
                if self.place.target().alpha > 0.0 && place != self.place.target() {
                    self.place.set(place, now);
                    self.mascot_due = now;
                }
            }
            Mode::Hub => {
                let base_h = match self.stack_page {
                    1 => 162.0,
                    4 => 122.0,
                    _ => 114.0,
                };
                let hub_h = if cam_priv || mic_priv {
                    base_h + 34.0
                } else {
                    base_h
                };
                self.target_size(HUB_WIDTH, hub_h, 26.0);
            }
            Mode::Compact => self.target_size(self.scene.compact_width(), MINI_HEIGHT, 18.0),
            Mode::Greet => {
                let width = self.greet_width();
                self.target_size(width, MINI_HEIGHT, 18.0)
            }
            Mode::Card => self.target_size(CARD_WIDTH, self.h.target, 28.0),
            Mode::Timer | Mode::Stopwatch => {
                if self.hover || self.timer_focus {
                    self.target_size(TIMER_EXPANDED_WIDTH, 108.0, 28.0)
                } else {
                    self.target_size(TIMER_COMPACT_WIDTH, MINI_HEIGHT, 18.0)
                }
            }
            Mode::Pomodoro => {
                if self.hover || self.pomodoro_focus {
                    self.target_size(POMODORO_EXPANDED_WIDTH, 162.0, 28.0)
                } else {
                    self.target_size(POMODORO_COMPACT_WIDTH, MINI_HEIGHT, 18.0)
                }
            }
            Mode::Calendar => self.target_size(CALENDAR_WIDTH, MINI_HEIGHT, 18.0),
            Mode::Meeting => self.target_size(MEETING_WIDTH, MINI_HEIGHT, 18.0),
            Mode::VoiceInvite => {
                let muted = self
                    .scene
                    .model
                    .voice_invite
                    .as_ref()
                    .is_some_and(|v| v.mic_muted);
                self.target_size(if muted { 272.0 } else { 230.0 }, MINI_HEIGHT, 18.0)
            }
            Mode::HudPeek => {
                let is_bt = self
                    .scene
                    .model
                    .volume_hud
                    .as_ref()
                    .is_some_and(|h| matches!(h.kind, HudKind::Bluetooth { .. }));
                if is_bt {
                    self.target_size(BT_HUD_WIDTH, 56.0, 28.0);
                } else {
                    self.target_size(HUD_WIDTH, 36.0, 18.0);
                }
            }
            Mode::Alarm | Mode::Notify | Mode::UpdateCard => {
                self.target_size(NOTIFY_WIDTH, self.h.target.clamp(92.0, 178.0), 26.0)
            }
            Mode::UpdateLine => {
                let width = self
                    .scene
                    .model
                    .update
                    .as_ref()
                    .map_or(300.0, update_line_width);
                self.target_size(width, MINI_HEIGHT, 18.0)
            }
            Mode::Mini => {
                let media_pos = self.scene.position_at(now);
                let width = self
                    .measure_mini_width(clock_now, show_battery, media_pos)
                    .unwrap_or(MINI_MIN_WIDTH);
                self.target_size(width, MINI_HEIGHT, 18.0);
            }
            Mode::Player => {
                if self.stack_page > 0 {
                    let h = match self.stack_page {
                        1 => 162.0,
                        4 => 122.0,
                        _ => 114.0,
                    };
                    self.target_size(PLAYER_WIDTH, h, 26.0);
                } else {
                    let is_yt = self
                        .scene
                        .model
                        .media
                        .as_ref()
                        .is_some_and(|m| m.source.to_ascii_lowercase().contains("youtube"));
                    let show_lyrics =
                        self.lyrics_enabled && !is_yt && self.scene.model.lyrics.is_some();
                    let base_h = if show_lyrics { 216.0 } else { 164.0 };
                    let extra_out = if self.show_output_menu { 34.0 } else { 0.0 };
                    self.target_size(PLAYER_WIDTH, base_h + extra_out, 30.0);
                }
            }
            Mode::Shelf => {
                if self.drag_near {
                    self.target_size(DROP_WIDTH, 108.0, 26.0);
                } else {
                    self.target_size(
                        SHELF_WIDTH,
                        shelf_target_height(self.scene.model.shelf.len()),
                        26.0,
                    );
                }
            }
            Mode::None => {}
        }
        let mini_lyric_resize = mode == Mode::Mini
            && !self.opacity.moving()
            && self.lyrics_enabled
            && self.scene.model.lyrics.is_some()
            && !self
                .scene
                .model
                .media
                .as_ref()
                .is_some_and(|m| m.source.to_ascii_lowercase().contains("youtube"));
        if self.reduce_motion {
            self.w.snap(self.w.target);
            for s in [&mut self.h, &mut self.r, &mut self.y] {
                s.snap(s.target);
            }
            self.opacity.snap(self.opacity.target);
            self.scene.player_open.snap(self.scene.player_open.target);
            self.outgoing.clear();
            for axis in &mut self.gaze {
                axis.snap(axis.target);
            }
            self.place_now = self.place.target();
        } else {
            if mini_lyric_resize {
                self.w
                    .step_critically_damped(dt, MINI_LYRIC_WIDTH_OMEGA, 0.25, 0.6);
            } else {
                self.w.step_with(dt, self.scene.model.physics);
            }
            for s in [&mut self.h, &mut self.r, &mut self.y] {
                s.step_with(dt, self.scene.model.physics);
            }
            self.opacity.step_to(dt, 0.01);
            self.scene.player_open.step_to(dt, 0.01);
            for previous in &mut self.outgoing {
                previous.opacity.step_to(dt, 0.01);
            }
            self.outgoing
                .retain(|previous| previous.opacity.value > 0.0);
            for axis in &mut self.gaze {
                axis.step_to(dt, 0.05);
            }
        }
        if mode == Mode::None && !self.y.moving() {
            // Sudah naik ke luar layar: sembunyikan dan berhenti menggambar.
            // SAFETY: jendela milik thread ini.
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.shown = false;
            self.sync_strip();
            self.hw_sampler.reset();
            self.hw_sampled_at = None;
            self.sync_cursor_watch();
            overlay::set_update_visible(false);
            self.painted_notify_id = None;
            self.pressed_notify_id = None;
            self.painted_alarm_id = None;
            self.pressed_alarm_id = None;
            self.pressed_mode = None;
            self.outgoing.clear();
            self.schedule_delay(0, now);
            return;
        }

        // Maskot dan seluruh UI pulau maju menurut setelan fps; di antara frame aktif,
        // pose terakhir dipakai ulang.
        if self.window_mode == WindowMode::Fullscreen {
            // Sapaan yang sedang memudar pun tidak boleh terlihat di atas layar penuh,
            // apa pun mode yang menggantikannya.
            self.outgoing.retain(|old| old.scene.mode != Mode::Greet);
        }
        let fps = self.effective_fps();
        let frame_ms = frame_interval_ms(fps);
        let period = self.frame_period();
        let was_target_mood = self.mascot.target_mood();
        let mascot_next = if now >= self.mascot_due
            || self.gaze.iter().any(Smooth::moving)
            || (mode == Mode::Idle && self.resting_mood() != self.mascot.target_mood())
        {
            let next = self.step_mascot(now);
            if next == 0 {
                self.mascot_due = now;
            } else if next <= frame_ms {
                // Beri toleransi 2 ms agar jitter kecil tidak menunda update pose satu frame penuh.
                self.mascot_due = now + period.saturating_sub(Duration::from_millis(2));
            } else {
                self.mascot_due = now + Duration::from_millis(u64::from(next));
            }
            next
        } else {
            self.mascot_due
                .saturating_duration_since(now)
                .as_millis()
                .max(1) as u32
        };
        if self.mascot.target_mood() != was_target_mood {
            self.sync_cursor_watch();
        }
        self.sync_lyric_transition(now);
        if self.hw_monitor_open() {
            if self
                .hw_sampled_at
                .is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_millis(950))
            {
                self.hw_snapshot = self.hw_sampler.sample();
                self.hw_sampled_at = Some(now);
            }
        } else if self.hw_sampled_at.is_some() {
            self.hw_sampler.reset();
            self.hw_sampled_at = None;
        }
        let frame = self.scene_frame(now, clock_now, battery);
        match self.draw(frame) {
            Ok(Some(height)) => self.h.target = height,
            Ok(None) => {}
            Err(e) => {
                log::warn!("pulau: gagal menggambar: {e}");
                self.sync_strip();
                overlay::set_update_visible(false);
                self.drop_graphics();
                self.hit = PlayerHit::default();
                self.schedule_delay(GRAPHICS_RETRY_MS, now);
                return;
            }
        }
        self.sync_strip();
        overlay::set_update_visible(
            self.shown && matches!(self.scene.mode, Mode::UpdateCard | Mode::UpdateLine),
        );

        // Berapa sering frame berikutnya diperlukan; 0 = semuanya diam.
        let media_playing =
            mode.is_media() && self.scene.model.media.as_ref().is_some_and(|m| m.playing);
        let sw_running = mode == Mode::Stopwatch
            && self.scene.model.stopwatch.active
            && !self.scene.model.stopwatch.paused;
        let busy = [self.w, self.h, self.r, self.y, self.opacity]
            .iter()
            .any(Smooth::moving)
            || self.scene.player_open.moving()
            || self.gaze.iter().any(Smooth::moving)
            || self.place.moving(now)
            || !self.outgoing.is_empty()
            || lyric_ease(self.lyric_anim_started, now) < 1.0;
        let verifying = self
            .scene
            .model
            .download
            .as_ref()
            .is_some_and(|d| d.phase == crate::overlay::DownloadPhase::Verifying);
        let pomo_anim = !self.reduce_motion
            && self.scene.model.pomodoro.active
            && !self.scene.model.pomodoro.paused
            && (mode == Mode::Pomodoro
                || (matches!(mode, Mode::Hub | Mode::Player) && self.stack_page == 1));
        if busy
            || mode == Mode::Card
            || mode == Mode::Alarm
            || verifying
            || media_playing
            || pomo_anim
            || (mascot_next > 0 && mascot_next <= frame_ms)
        {
            self.schedule_next_frame(now);
        } else {
            let status_refresh = self.status_interval(clock_now);
            let page_timer_ms = if matches!(mode, Mode::Hub | Mode::Player) {
                match self.stack_page {
                    1 if self.scene.model.pomodoro.active && !self.scene.model.pomodoro.paused => {
                        1000
                    }
                    2 if self.scene.model.stopwatch.active
                        && !self.scene.model.stopwatch.paused =>
                    {
                        100
                    }
                    2 if self
                        .scene
                        .model
                        .timer
                        .as_ref()
                        .is_some_and(|t| t.paused_left.is_none()) =>
                    {
                        1000
                    }
                    4 if self.scene.model.hw_monitor_enabled => 1000,
                    _ => 0,
                }
            } else {
                0
            };
            let next = match mode {
                Mode::Greet => self.scene.model.greeting.as_ref().map_or(0, |g| {
                    g.until
                        .saturating_duration_since(now)
                        .as_millis()
                        .clamp(16, 2000) as u32
                }),
                Mode::Idle | Mode::Hub => {
                    let sleep_in = if mode == Mode::Idle
                        && self.scene.model.mascot_expressive
                        && self.mascot.mood() != Mood::Sleep
                    {
                        SLEEP_AFTER
                            .saturating_sub(self.idle_since.elapsed())
                            .as_millis()
                            .clamp(1, u32::MAX as u128) as u32
                    } else {
                        0
                    };
                    [status_refresh, sleep_in]
                        .into_iter()
                        .filter(|&ms| ms > 0)
                        .min()
                        .unwrap_or(0)
                }
                Mode::Notify => self.clock_interval(clock_now),
                Mode::Mini => {
                    let media_ms = self.mini_interval(status_refresh, frame.media_position);
                    let pomo_ms =
                        if self.scene.model.pomodoro.active && !self.scene.model.pomodoro.paused {
                            1000
                        } else {
                            0
                        };
                    combine_interval(media_ms, pomo_ms)
                }
                Mode::HudPeek => self.scene.model.volume_hud.as_ref().map_or(0, |h| {
                    h.until
                        .saturating_duration_since(now)
                        .as_millis()
                        .clamp(16, 2000) as u32
                }),
                Mode::Timer => 1000,
                Mode::Stopwatch => {
                    let sw_ms = if sw_running { 100 } else { status_refresh };
                    let pomo_ms =
                        if self.scene.model.pomodoro.active && !self.scene.model.pomodoro.paused {
                            1000
                        } else {
                            0
                        };
                    combine_interval(sw_ms, pomo_ms)
                }
                Mode::Pomodoro => {
                    let pomo_ms =
                        if self.scene.model.pomodoro.active && !self.scene.model.pomodoro.paused {
                            1000
                        } else {
                            status_refresh
                        };
                    let split_sec_ms = if (self.scene.model.stopwatch.active
                        && !self.scene.model.stopwatch.paused)
                        || self
                            .scene
                            .model
                            .timer
                            .as_ref()
                            .is_some_and(|t| t.paused_left.is_none())
                    {
                        1000
                    } else {
                        0
                    };
                    combine_interval(pomo_ms, split_sec_ms)
                }
                Mode::Calendar => 15_000,
                Mode::UpdateCard => self.clock_interval(clock_now),
                Mode::Player => {
                    combine_interval(self.player_interval(frame.media_position), status_refresh)
                }
                _ => 0,
            };
            let quote_ms = self.pomo_quote.map_or(0, |(_, until)| {
                until
                    .saturating_duration_since(now)
                    .as_millis()
                    .clamp(16, 3000) as u32
            });
            let vol_ms = self.inline_vol.map_or(0, |(_, _, until)| {
                until
                    .saturating_duration_since(now)
                    .as_millis()
                    .clamp(16, 2000) as u32
            });
            let split_focus_ms = self.split_focus_until.map_or(0, |until| {
                until
                    .saturating_duration_since(now)
                    .as_millis()
                    .clamp(16, 6000) as u32
            });
            let next = [
                next,
                mascot_next,
                page_timer_ms,
                quote_ms,
                vol_ms,
                split_focus_ms,
            ]
            .into_iter()
            .filter(|&ms| ms > 0)
            .min()
            .unwrap_or(0);
            self.schedule_delay(next, now);
        }
    }

    /// Majukan maskot satu frame; kembalikan selang frame berikutnya yang ia butuhkan.
    fn step_mascot(&mut self, now: Instant) -> u32 {
        let fps = self.effective_fps();
        let expressive = self.scene.model.mascot_expressive;
        if self.scene.mode == Mode::Idle {
            let want = self.resting_mood();
            if want != self.mascot.target_mood() {
                self.mascot.set_mood(want, now);
            }
        }
        let listening = self.mascot.target_mood() == Mood::Listen;
        let level = if listening {
            mascot::mic_level()
        } else {
            mascot::speaker_level()
        };
        let (pose, next) = self.mascot.update(
            now,
            Inputs {
                gaze: (self.gaze[0].value * 1.4, self.gaze[1].value * 2.0),
                level,
                expressive,
                fps: u32::from(fps),
            },
        );
        self.pose = pose;
        self.place_now = self.place.at(now);
        let gliding = if self.place.moving(now) {
            frame_interval_ms(fps)
        } else {
            0
        };
        if gliding == 0 && self.place.target().alpha <= 0.0 {
            // Maskot tidak tampil (lagu, notifikasi, dll.): jangan minta frame untuk kedip.
            return 0;
        }
        match (next, gliding) {
            (0, g) => g,
            (n, 0) => n,
            (n, g) => n.min(g),
        }
    }

    fn greet_width(&mut self) -> f32 {
        let Some(text) = self.scene.model.greeting.as_ref().map(|g| g.text.clone()) else {
            return 200.0;
        };
        let Ok(g) = self.ensure_gfx() else {
            return 200.0;
        };
        let style = LayoutStyle {
            size: 14.0,
            weight: DWRITE_FONT_WEIGHT_NORMAL,
            width: 360.0,
            wrap: false,
        };
        Text::new(&g.dw, &text, &style).map_or(200.0, |t| {
            (COMPACT_TEXT_X + t.w + 18.0).ceil().clamp(140.0, 400.0)
        })
    }

    fn clock_interval(&self, now: DateTime<Local>) -> u32 {
        if !self.scene.model.clock {
            return 0;
        }
        ms_until_next_minute(now.second(), now.timestamp_subsec_millis())
    }

    fn status_interval(&self, now: DateTime<Local>) -> u32 {
        let clk = self.clock_interval(now);
        let batt = if self.scene.model.battery {
            BATTERY_REFRESH_MS
        } else {
            0
        };
        match (clk, batt) {
            (0, b) => b,
            (c, 0) => c,
            (c, b) => c.min(b),
        }
    }

    fn lyric_interval(&self, position: u64) -> u32 {
        let Some(media) = self.scene.model.media.as_ref().filter(|m| m.playing) else {
            return 0;
        };
        let Some(lyrics) = self.scene.model.lyrics.as_ref() else {
            return 0;
        };
        if media.duration_ms > 0 && position >= media.duration_ms {
            return 0;
        }
        let next_idx = lyrics.lines.partition_point(|l| l.time_ms <= position);
        let min_ms = frame_interval_ms(self.effective_fps());
        lyrics.lines.get(next_idx).map_or(0, |l| {
            l.time_ms
                .saturating_sub(position)
                .clamp(u64::from(min_ms), 5000) as u32
        })
    }

    fn mini_interval(&self, status_refresh: u32, position: u64) -> u32 {
        match (status_refresh, self.lyric_interval(position)) {
            (0, l) => l,
            (s, 0) => s,
            (s, l) => s.min(l),
        }
    }

    fn player_interval(&self, position: u64) -> u32 {
        let min_ms = frame_interval_ms(self.effective_fps());
        match (
            self.scene.timeline_interval(position, min_ms),
            self.lyric_interval(position),
        ) {
            (0, l) => l,
            (t, 0) => t,
            (t, l) => t.min(l),
        }
    }

    fn target_size(&mut self, w: f32, h: f32, r: f32) {
        self.w.target = w;
        self.h.target = h;
        self.r.target = r;
    }

    fn clear_leave_focus(&mut self) -> bool {
        let changed = self.hover
            || self.line_hover
            || self.timer_focus
            || self.pomodoro_focus
            || self.meeting_focus
            || self.hub_pinned
            || self.stack_page != 0;
        self.hover = false;
        self.line_hover = false;
        self.timer_focus = false;
        self.pomodoro_focus = false;
        self.meeting_focus = false;
        self.hub_pinned = false;
        self.stack_page = 0;
        changed
    }

    fn active_split(&self) -> Option<SplitSecondary> {
        if self.line_hover {
            return None;
        }
        let compact_now = match self.scene.mode {
            Mode::Mini => true,
            Mode::Pomodoro => !self.hover && !self.pomodoro_focus,
            Mode::Timer | Mode::Stopwatch => !self.hover && !self.timer_focus,
            _ => false,
        };
        compact_now
            .then(|| split_secondary(&self.scene.model, self.scene.mode, self.window_mode))
            .flatten()
    }

    fn active_split_left(&self) -> Option<SplitSecondary> {
        if self.line_hover || self.hover || self.hub_pinned {
            return None;
        }
        split_left(&self.scene.model, self.scene.mode, self.window_mode)
    }

    /// Potong region jendela seukuran pulau (+ gelembung Split bila aktif): di luar itu klik
    /// tembus ke jendela di bawahnya.
    fn region(&mut self) {
        let bounds = self.expected_region_bounds();
        let split_bounds = self.active_split().map(|sec| {
            let both_priv = sec == SplitSecondary::Privacy
                && self.scene.model.privacy_enabled
                && self.scene.model.privacy.visible_cam()
                && self.scene.model.privacy.visible_mic();
            split_bubble_bounds_px(
                SplitSide::Right,
                self.scene.model.style,
                self.w.value,
                self.y.value,
                both_priv,
                self.scale(),
            )
        });
        let split_left_bounds = self.active_split_left().map(|_| {
            split_bubble_bounds_px(
                SplitSide::Left,
                self.scene.model.style,
                self.w.value,
                self.y.value,
                false,
                self.scale(),
            )
        });
        if self.region_pixels == Some(bounds)
            && self.region_split_pixels == split_bounds
            && self.region_split_left_pixels == split_left_bounds
        {
            return;
        }
        // SAFETY: Windows mengambil alih region hanya jika SetWindowRgn sukses.
        unsafe {
            let rgn = CreateRectRgn(bounds.0, bounds.1, bounds.2, bounds.3);
            if !rgn.is_invalid() {
                for sb in [split_bounds, split_left_bounds].into_iter().flatten() {
                    let bubble = CreateRectRgn(sb.0, sb.1, sb.2, sb.3);
                    if !bubble.is_invalid() {
                        let _ = CombineRgn(Some(rgn), Some(rgn), Some(bubble), RGN_OR);
                        let _ = DeleteObject(bubble.into());
                    }
                }
                if SetWindowRgn(self.hwnd, Some(rgn), false) != 0 {
                    self.region_pixels = Some(bounds);
                    self.region_split_pixels = split_bounds;
                    self.region_split_left_pixels = split_left_bounds;
                    if self.line_hover && !self.tracking {
                        self.sync_cursor_watch();
                    }
                } else {
                    let _ = DeleteObject(rgn.into());
                }
            }
        }
    }

    fn notch_inset(&self) -> f32 {
        notch_top_inset(self.scene.model.style, self.h.value)
    }

    fn is_inside_main(&self, x: f32, ly: f32) -> bool {
        let x0 = (WIN_W - self.w.value) / 2.0;
        (0.0..=self.h.value + self.notch_inset()).contains(&ly)
            && (x0..=x0 + self.w.value).contains(&x)
    }

    fn point_in_rect(x: f32, y: f32, r: D2D_RECT_F) -> bool {
        (r.left..=r.right).contains(&x) && (r.top..=r.bottom).contains(&y)
    }

    fn hit_test(&self, x: f32, local_y: f32) -> Option<HitAction> {
        let scene_y = local_y - self.notch_inset();
        for &(bx, by, s, action) in &self.hit.buttons {
            let rad = s / 2.0;
            let dx = x - (bx + rad);
            let dy = scene_y - (by + rad);
            if dx * dx + dy * dy <= rad * rad {
                return Some(action);
            }
        }
        for &(r, action) in &self.hit.rects {
            if Self::point_in_rect(x, scene_y, r) {
                return Some(action);
            }
        }
        if self
            .hit
            .split_rect
            .is_some_and(|r| Self::point_in_rect(x, local_y, r))
        {
            return Some(HitAction::SplitBubble);
        }
        None
    }

    /// Perbarui status hover; gambar ulang hanya bila berubah.
    fn pointer_moved(&mut self, x: f32, y: f32) {
        let ly = y - self.y.value;
        let btn = self.hit_test(x, ly);
        let split_hover = btn == Some(HitAction::SplitBubble);
        let idle = matches!(self.scene.mode, Mode::Idle | Mode::Hub);
        let changed_btn = btn != self.hover_btn || split_hover != self.split_hover;
        self.hover_btn = btn;
        self.split_hover = split_hover;
        if idle != self.idle_hover {
            self.idle_hover = idle;
            self.on_model();
        } else if changed_btn {
            self.schedule_anim();
        }
    }

    fn press(&mut self, x: f32, y: f32) {
        self.pressed_here = true;
        self.pressed_mode = Some(self.scene.mode);
        let ly = y - self.y.value;
        let inside_main = self.is_inside_main(x, ly);
        let inside_split = self
            .hit
            .split_rect
            .is_some_and(|r| Self::point_in_rect(x, ly, r));
        let inside = inside_main || inside_split;
        self.pressed_notify_id = if self.scene.mode == Mode::Notify && inside_main {
            self.painted_notify_id
        } else {
            None
        };
        self.pressed_notify_close = self.pressed_notify_id.is_some()
            && self.hit_test(x, ly) == Some(HitAction::NotifyClose);
        self.pressed_alarm_id = if self.scene.mode == Mode::Alarm
            && self.hit_test(x, ly) == Some(HitAction::AlarmStop)
        {
            self.painted_alarm_id
        } else {
            None
        };
        self.pressed_update = self.scene.mode == Mode::UpdateCard && inside;
    }

    fn click(&mut self, x: f32, y: f32) {
        let pressed = self.pressed_notify_id.take();
        let pressed_close = std::mem::take(&mut self.pressed_notify_close);
        let pressed_alarm = self.pressed_alarm_id.take();
        let pressed_mode = self.pressed_mode.take();
        let pressed_update = std::mem::take(&mut self.pressed_update);
        if !std::mem::take(&mut self.pressed_here) || pressed_mode != Some(self.scene.mode) {
            return;
        }
        let ly = y - self.y.value;
        let action = self.hit_test(x, ly);
        if self.scene.mode == Mode::Alarm {
            if let Some(id) = pressed_alarm
                .filter(|&id| Some(id) == self.painted_alarm_id)
                .filter(|_| action == Some(HitAction::AlarmStop))
            {
                overlay::stop_alarm_ringing(id);
            }
            return;
        }
        if self.scene.mode == Mode::UpdateCard {
            if pressed_update && self.is_inside_main(x, ly) {
                let kind = match action {
                    Some(HitAction::UpdateInstall) => "install",
                    Some(HitAction::UpdateLater) => "later",
                    _ => "close",
                };
                crate::updater::island_action(kind);
            }
            return;
        }
        if self.scene.mode == Mode::Notify {
            if let Some(id) = pressed
                .filter(|&id| Some(id) == self.painted_notify_id)
                .filter(|_| self.is_inside_main(x, ly))
            {
                if !pressed_close && action != Some(HitAction::NotifyClose) {
                    if let Some(notif) = self.scene.model.notification.as_ref() {
                        let app_name = notif.app.clone();
                        let pid = notif.primary_id.clone();
                        if !pid.is_empty() || !app_name.is_empty() {
                            tauri::async_runtime::spawn_blocking(move || {
                                crate::hands::system::focus_or_launch_app(&app_name, &pid);
                            });
                        }
                    }
                }
                overlay::dismiss_notification(id);
            }
            return;
        }
        if pressed.is_some() || pressed_alarm.is_some() || pressed_update {
            return;
        }
        if let Some(act) = action {
            self.run_action(act);
            return;
        }
        if self.scene.mode == Mode::Idle || self.scene.mode == Mode::Hub {
            if self.scene.model.mascot_expressive {
                self.idle_since = Instant::now();
                self.mascot.poke(Instant::now());
                self.mascot_due = Instant::now();
                self.sync_cursor_watch();
                self.schedule_anim();
            }
            return;
        }
        if self.scene.mode == Mode::Player {
            if let Some((r, duration)) = self.hit.seek_area {
                let scene_y = ly - self.notch_inset();
                if Self::point_in_rect(x, scene_y, r) {
                    let fraction = (x - r.left) / (r.right - r.left).max(1.0);
                    let position = (duration as f64 * f64::from(fraction)) as u64;
                    tauri::async_runtime::spawn_blocking(move || {
                        if let Err(e) = island::seek(position) {
                            log::warn!("pulau: {e}");
                        }
                    });
                }
            }
        }
    }

    fn run_action(&mut self, act: HitAction) {
        match act {
            HitAction::MediaPrev => {
                if let Err(e) = island::media_control("prev".into()) {
                    log::warn!("pulau: {e}");
                }
            }
            HitAction::MediaToggle => {
                if let Err(e) = island::media_control("toggle".into()) {
                    log::warn!("pulau: {e}");
                } else {
                    overlay::toggled_locally();
                }
            }
            HitAction::MediaNext => {
                if let Err(e) = island::media_control("next".into()) {
                    log::warn!("pulau: {e}");
                }
            }
            HitAction::OutputMenu => {
                self.show_output_menu = !self.show_output_menu;
                if self.show_output_menu {
                    self.output_devices = crate::audio_out::list_render_devices();
                }
                self.on_model();
            }
            HitAction::HubMic => {
                if self.scene.model.jarvis_enabled {
                    let next = !self.scene.model.jarvis_mic_muted;
                    if let Some(app) = APP.get() {
                        let _ = crate::tray::set_muted(app, next);
                    }
                }
            }
            HitAction::HubTalk => {
                if self.scene.model.jarvis_enabled {
                    if let Some(app) = APP.get() {
                        crate::assistant::talk_from_island(app);
                    }
                    self.hub_pinned = false;
                    self.idle_hover = false;
                    self.on_model();
                }
            }
            HitAction::HubSettings => {
                if let Some(app) = APP.get() {
                    crate::windows::show_settings(app);
                }
                self.hub_pinned = false;
                self.idle_hover = false;
                self.on_model();
            }
            HitAction::HubGogo => {
                if self.scene.model.mascot_expressive {
                    self.idle_since = Instant::now();
                    self.mascot.poke(Instant::now());
                    self.mascot_due = Instant::now();
                    self.schedule_anim();
                }
            }
            HitAction::TimerToggle => {
                if let Some(id) = self.scene.model.timer.as_ref().and_then(|t| t.id) {
                    crate::alarm::toggle_pause_id(id);
                } else {
                    overlay::stopwatch_toggle();
                }
                self.on_model();
            }
            HitAction::TimerPlus1m => {
                if let Some(id) = self.scene.model.timer.as_ref().and_then(|t| t.id) {
                    crate::alarm::add_seconds_id(id, 60);
                } else {
                    // Saat mode Stopwatch, tombol tengah kedua memulai ulang dari 0.
                    overlay::stopwatch_start();
                }
                self.on_model();
            }
            HitAction::TimerStop => {
                if let Some(id) = self.scene.model.timer.as_ref().and_then(|t| t.id) {
                    let _ = crate::alarm::cancel_id(id);
                } else {
                    overlay::stopwatch_stop();
                }
                self.timer_focus = false;
                self.on_model();
            }
            HitAction::SplitBubble => match self.active_split() {
                Some(SplitSecondary::Pomodoro) => {
                    self.hover = false;
                    self.timer_focus = false;
                    self.meeting_focus = false;
                    self.pomodoro_focus = true;
                    self.split_focus_until = Some(Instant::now() + Duration::from_secs(6));
                    self.on_model();
                }
                Some(SplitSecondary::Timer) => {
                    self.hover = false;
                    self.pomodoro_focus = false;
                    self.meeting_focus = false;
                    self.timer_focus = true;
                    self.split_focus_until = Some(Instant::now() + Duration::from_secs(6));
                    self.on_model();
                }
                Some(SplitSecondary::Meeting) => {
                    self.hover = false;
                    self.hub_pinned = false;
                    self.pomodoro_focus = false;
                    self.timer_focus = false;
                    self.meeting_focus = true;
                    self.split_focus_until = Some(Instant::now() + Duration::from_secs(6));
                    self.on_model();
                }
                Some(SplitSecondary::Privacy) => {
                    self.hover = false;
                    self.hub_pinned = !self.hub_pinned;
                    self.split_focus_until = self
                        .hub_pinned
                        .then(|| Instant::now() + Duration::from_secs(6));
                    self.on_model();
                }
                Some(SplitSecondary::Download) | None => {}
            },
            HitAction::StackDot(idx) => {
                self.go_stack_page(i32::from(idx), false);
            }
            HitAction::PomodoroStart => {
                overlay::pomodoro_start(APP.get());
                if self.scene.mode == Mode::Hub {
                    self.hub_pinned = false;
                    self.pomodoro_focus = true;
                    self.stack_page = 0;
                }
                self.on_model();
            }
            HitAction::PomodoroSelectPreset(idx) => {
                let choice = match idx {
                    0 => crate::overlay::PomodoroPreset::Short15_3,
                    2 => crate::overlay::PomodoroPreset::Deep50_10,
                    _ => crate::overlay::PomodoroPreset::Classic25_5,
                };
                let preset = overlay::pomodoro_select_preset(choice).to_string();
                let seq = POMO_PRESET_SEQ.fetch_add(1, Ordering::AcqRel) + 1;
                if let Some(app) = APP.get().cloned() {
                    tauri::async_runtime::spawn_blocking(move || {
                        use tauri::Manager;
                        if POMO_PRESET_SEQ.load(Ordering::Acquire) != seq {
                            return;
                        }
                        let store = app.state::<crate::settings::SettingsStore>();
                        let _ = store.update(|s| {
                            if POMO_PRESET_SEQ.load(Ordering::Acquire) == seq {
                                s.pomodoro_preset = preset.clone();
                            }
                        });
                    });
                }
                self.on_model();
            }
            HitAction::PomodoroToggleDnd => {
                let dnd = overlay::pomodoro_toggle_dnd();
                if let Some(app) = APP.get().cloned() {
                    tauri::async_runtime::spawn_blocking(move || {
                        use tauri::Manager;
                        let store = app.state::<crate::settings::SettingsStore>();
                        let _ = store.update(|s| s.pomodoro_dnd = dnd);
                    });
                }
                self.on_model();
            }
            HitAction::PomodoroToggleSound => {
                let sound = overlay::pomodoro_toggle_sound();
                if let Some(app) = APP.get().cloned() {
                    tauri::async_runtime::spawn_blocking(move || {
                        use tauri::Manager;
                        let store = app.state::<crate::settings::SettingsStore>();
                        let _ = store.update(|s| s.pomodoro_sound = sound);
                    });
                }
                self.on_model();
            }
            HitAction::PomodoroAdd5m => {
                overlay::pomodoro_adjust_minutes(5);
                self.on_model();
            }
            HitAction::PomodoroToggle => {
                overlay::pomodoro_toggle_pause();
                self.on_model();
            }
            HitAction::PomodoroSkip => {
                let next_phase = overlay::pomodoro_skip(APP.get());
                let key = if next_phase == PomodoroPhase::Focus {
                    "isl_pomo_quote_focus_next"
                } else {
                    "isl_pomo_quote_break_next"
                };
                let msg = crate::i18n::text(self.scene.model.language, key);
                self.pomo_quote = Some((msg, Instant::now() + Duration::from_secs(3)));
                self.idle_since = Instant::now();
                self.mascot.poke(Instant::now());
                self.on_model();
            }
            HitAction::PomodoroStop => {
                overlay::pomodoro_stop();
                self.pomodoro_focus = false;
                self.on_model();
            }
            HitAction::PomodoroGogoPoke => {
                let now = Instant::now();
                let focus_keys = [
                    "isl_pomo_quote_f1",
                    "isl_pomo_quote_f2",
                    "isl_pomo_quote_f3",
                ];
                let break_keys = [
                    "isl_pomo_quote_b1",
                    "isl_pomo_quote_b2",
                    "isl_pomo_quote_b3",
                ];
                let pool = if self.scene.model.pomodoro.phase == PomodoroPhase::Focus {
                    focus_keys
                } else {
                    break_keys
                };
                let quote = crate::i18n::text(
                    self.scene.model.language,
                    pool[self.pomo_quote_seq % pool.len()],
                );
                self.pomo_quote_seq = self.pomo_quote_seq.wrapping_add(1);
                self.pomo_quote = Some((quote, now + Duration::from_secs(3)));
                if self.scene.model.mascot_expressive {
                    self.mascot.poke(now);
                    self.mascot_due = now;
                }
                self.schedule_anim();
            }
            HitAction::HubTimerStart => {
                if let Err(e) = crate::alarm::start_quick_timer(300, "Timer") {
                    log::warn!("pulau timer: {e}");
                    overlay::greet("Timer gagal dimulai");
                } else if matches!(self.scene.mode, Mode::Hub | Mode::Player) {
                    self.hover = false;
                    self.hub_pinned = false;
                    self.timer_focus = true;
                    self.stack_page = 0;
                }
                self.on_model();
            }
            HitAction::HubStopwatchStart => {
                overlay::stopwatch_start();
                if matches!(self.scene.mode, Mode::Hub | Mode::Player) {
                    self.hover = false;
                    self.hub_pinned = false;
                    self.timer_focus = true;
                    self.stack_page = 0;
                }
                self.on_model();
            }
            HitAction::HubShelfOpen => {
                self.stack_page = 0;
                self.hub_pinned = false;
                overlay::set_shelf_open(true);
                self.on_model();
            }
            HitAction::ShelfClear => {
                overlay::clear_shelf();
                self.shelf_scroll = 0.0;
                self.drag_near = false;
                self.on_model();
            }
            HitAction::ShelfClose => {
                overlay::set_shelf_open(false);
                self.drag_near = false;
                self.on_model();
            }
            HitAction::ShelfAsk(idx) => {
                if let Some(item) = self.scene.model.shelf.get(idx).cloned() {
                    if let Some(app) = APP.get() {
                        crate::assistant::ask_about_shelf_file(app, item.path, item.name);
                    }
                    overlay::set_shelf_open(false);
                    self.on_model();
                }
            }
            HitAction::ShelfDel(idx) => {
                overlay::remove_shelf_item(idx);
                self.on_model();
            }
            HitAction::PrivacyClose => {
                overlay::dismiss_privacy();
                self.on_model();
            }
            HitAction::DownloadRetry => {
                if let Some(app) = APP.get().cloned() {
                    tauri::async_runtime::spawn(async move {
                        let _ = crate::commands::retry_download(app).await;
                    });
                }
            }
            HitAction::InviteUnmute => {
                if let Some(app) = APP.get() {
                    let _ = crate::tray::set_muted(app, false);
                    let muted =
                        tauri::Manager::state::<crate::assistant::Assistant>(app).is_muted();
                    overlay::show_voice_invite(muted);
                    self.on_model();
                }
            }
            HitAction::MeetingToggleSysMic => {
                if let Some(app) = APP.get().cloned() {
                    let next = !self.scene.model.sys_mic_muted;
                    tauri::async_runtime::spawn_blocking(move || {
                        if let Err(e) = crate::meeting::set_system_mic_muted(app, next) {
                            log::warn!("smart call mic: {e}");
                        }
                    });
                }
            }
            HitAction::MeetingOpenHub => {
                self.meeting_focus = false;
                self.idle_hover = true;
                self.hub_pinned = true;
                self.on_model();
            }
            HitAction::OutputCycle => {
                let _ = crate::audio_out::cycle_output();
                self.output_devices = crate::audio_out::list_render_devices();
                self.on_model();
            }
            HitAction::PlayerLyricsToggle => {
                let is_yt = self
                    .scene
                    .model
                    .media
                    .as_ref()
                    .is_some_and(|m| m.source.to_ascii_lowercase().contains("youtube"));
                if !is_yt {
                    self.lyrics_enabled = !self.lyrics_enabled;
                    self.on_model();
                }
            }
            HitAction::CardMicPrivacy => {
                let _ = crate::commands::open_mic_privacy();
                if let Some(app) = APP.get() {
                    crate::assistant::cancel(app);
                }
            }
            HitAction::CardRetry => {
                if let Some(app) = APP.get() {
                    crate::assistant::talk_from_island(app);
                }
            }
            HitAction::CardMakeCommand => {
                let phrase = match &self.scene.model.assistant.card_action {
                    Some(crate::assistant::CardAction::Miss { phrase }) => Some(phrase.clone()),
                    _ => None,
                };
                if let Some(app) = APP.get() {
                    if let Some(phrase) = phrase {
                        crate::windows::show_settings_make_command(app, phrase);
                    } else {
                        crate::windows::show_settings(app);
                    }
                    crate::assistant::cancel(app);
                }
            }
            HitAction::AlarmStop
            | HitAction::NotifyClose
            | HitAction::UpdateInstall
            | HitAction::UpdateLater => {}
        }
    }

    fn go_stack_page(&mut self, raw_idx: i32, wrap: bool) {
        let pages = stack_pages(&self.scene.model);
        let len = pages.len().max(1) as i32;
        let pos = if wrap {
            raw_idx.rem_euclid(len) as usize
        } else {
            raw_idx.clamp(0, len - 1) as usize
        };
        let idx = stack_page_id(pages[pos]);
        if self.scene.mode == Mode::Shelf {
            overlay::set_shelf_open(false);
        }
        self.stack_page = idx;
        self.hit.pomo_adjust_rect = None;
        self.pomodoro_focus = false;
        self.timer_focus = false;
        self.meeting_focus = false;
        self.show_output_menu = false;
        if self.stack_origin == StackOrigin::Player && self.scene.model.media.is_some() {
            self.hover = true;
            self.hub_pinned = false;
        } else {
            self.hover = false;
            self.idle_hover = true;
            self.hub_pinned = true;
        }
        self.on_model();
        self.retarget_mascot(self.scene.mode, Instant::now());
        self.schedule_anim();
    }

    fn current_stack_idx(&self) -> Option<i32> {
        let logical = match self.scene.mode {
            Mode::Hub | Mode::Player => self.stack_page,
            Mode::Pomodoro => 1,
            Mode::Timer | Mode::Stopwatch => 2,
            Mode::Shelf => 3,
            _ => return None,
        };
        let pages = stack_pages(&self.scene.model);
        pages
            .iter()
            .position(|&p| stack_page_id(p) == logical)
            .map(|i| i as i32)
            .or(Some(0))
    }

    fn wheel_flip_stack(&mut self, delta: i32, cur: i32) {
        let notches = self.wheel.take_notches(WheelAction::Stack, delta);
        if notches != 0 {
            let step = if notches < 0 { 1 } else { -1 };
            self.go_stack_page(cur + step, false);
        }
    }

    fn mouse_wheel(&mut self, x: f32, y: f32, delta: i32) {
        let ly = y - self.y.value - self.notch_inset();
        if self
            .hit
            .pomo_adjust_rect
            .is_some_and(|r| Self::point_in_rect(x, ly, r))
        {
            let notches = self.wheel.take_notches(WheelAction::Pomodoro, delta);
            if notches != 0 {
                overlay::pomodoro_adjust_minutes(i64::from(notches));
                self.on_model();
            }
            return;
        }
        let over_stack_bar = self
            .hit
            .stack_bar_rect
            .is_some_and(|r| Self::point_in_rect(x, ly, r));
        if over_stack_bar {
            if let Some(cur) = self.current_stack_idx() {
                self.wheel_flip_stack(delta, cur);
                return;
            }
        }
        if self.scene.mode == Mode::Shelf {
            let max_s = self
                .hit
                .shelf_viewport
                .map_or(self.shelf_max_scroll, |(vp, content_h)| {
                    (content_h - (vp.bottom - vp.top)).max(0.0)
                });
            self.shelf_max_scroll = max_s;
            let step = (delta as f32 / WHEEL_DELTA_F) * 44.0;
            let next = (self.shelf_scroll - step).clamp(0.0, max_s);
            if (next - self.shelf_scroll).abs() > 0.1 {
                self.shelf_scroll = next;
                self.schedule_anim();
            }
            return;
        }
        if self.scene.mode == Mode::Player && self.stack_page == 0 {
            if let Some((r, duration)) = self.hit.seek_area {
                if Self::point_in_rect(x, ly, r) && duration > 0 {
                    let cur = self.scene.position_at(Instant::now());
                    let step_ms: i64 = if delta >= 0 { 5_000 } else { -5_000 };
                    let target = (cur as i64 + step_ms).clamp(0, duration as i64) as u64;
                    tauri::async_runtime::spawn_blocking(move || {
                        if let Err(e) = island::seek(target) {
                            log::warn!("pulau: {e}");
                        }
                    });
                    return;
                }
            }
        }
        if allows_master_volume_scroll(
            self.scene.mode,
            self.stack_page,
            self.scene.model.volume_hud.as_ref(),
        ) {
            let notches = self.wheel.take_notches(WheelAction::Volume, delta);
            if notches != 0 {
                let step = notches as f32 * 4.0;
                if self.scene.mode.is_media() {
                    crate::hud::suppress_volume_hud(Duration::from_millis(1800));
                    overlay::clear_volume_hud();
                }
                if let Some((pct, muted)) = crate::audio_out::adjust_master_volume(step) {
                    if self.scene.mode.is_media() {
                        self.inline_vol =
                            Some((pct, muted, Instant::now() + Duration::from_millis(1600)));
                        self.schedule_anim();
                    } else if self.scene.model.hardware_hud_enabled {
                        overlay::show_hud(HudKind::Volume {
                            percent: pct,
                            muted,
                        });
                    }
                }
            }
        }
    }

    fn check_battery_events(&mut self) {
        let cur = read_battery_status();
        if let (Some(prev), Some(now_b)) = (self.prev_battery, cur) {
            if self.scene.model.hardware_hud_enabled {
                if !prev.plugged_in && now_b.plugged_in {
                    overlay::show_charger_hud(now_b.percent.unwrap_or(100));
                }
                if now_b.plugged_in || now_b.percent.is_some_and(|p| p > 20) {
                    self.low_battery_warned = false;
                } else if !now_b.plugged_in
                    && now_b.percent.is_some_and(|p| p <= 15)
                    && !self.low_battery_warned
                {
                    self.low_battery_warned = true;
                    overlay::show_low_battery_hud(now_b.percent.unwrap_or(15));
                }
            }
        }
        self.prev_battery = cur;
    }

    fn ensure_gfx(&mut self) -> Result<&mut Gfx> {
        if self.gfx.is_none() {
            self.gfx = Some(Gfx::new(self.hwnd, self.window_dpi())?);
        }
        self.gfx.as_mut().ok_or_else(Error::empty)
    }

    fn measure_mini_width(
        &mut self,
        clock_now: DateTime<Local>,
        show_battery: bool,
        media_pos: u64,
    ) -> Option<f32> {
        self.scene.model.media.as_ref()?;
        if self.ensure_gfx().is_err() {
            return None;
        }
        let gfx = self.gfx.as_mut()?;
        let media = self.scene.model.media.as_ref()?;
        let is_yt = media.source.to_ascii_lowercase().contains("youtube");
        let active_lyric = if self.lyrics_enabled && !is_yt {
            self.scene
                .model
                .lyrics
                .as_ref()
                .and_then(|l| crate::lyrics::active_window(&l.lines, media_pos))
                .map(|(_, cur, _)| cur)
        } else {
            None
        };
        match gfx.prepare_mini_metrics(
            media,
            active_lyric,
            self.scene.model.clock,
            clock_now,
            show_battery,
            &mut self.scene.text,
        ) {
            Ok((w, _)) => Some(w),
            Err(_) => {
                self.drop_graphics();
                None
            }
        }
    }

    /// Gambar satu frame. Kartu mengembalikan tinggi kontennya.
    fn draw(&mut self, frame: SceneFrame) -> Result<Option<f32>> {
        self.ensure_gfx()?;
        // Samakan region dengan skala perangkat grafis sebelum menyajikan frame.
        self.region();
        self.draw_inner(frame)
    }

    fn drop_graphics(&mut self) {
        self.gfx = None;
        self.region_pixels = None;
        self.region_split_pixels = None;
        self.region_split_left_pixels = None;
        self.scene.text = AssistantLayouts::default();
        for previous in &mut self.outgoing {
            previous.scene.text = AssistantLayouts::default();
        }
    }

    fn sync_lyric_transition(&mut self, now: Instant) {
        let media = self
            .scene
            .model
            .media
            .as_ref()
            .filter(|_| self.scene.mode.is_media());
        let is_yt = media.is_some_and(|m| m.source.to_ascii_lowercase().contains("youtube"));
        let lyrics_active = self.lyrics_enabled && !is_yt;
        let track_key = media
            .filter(|_| lyrics_active)
            .and_then(|_| self.scene.model.lyrics.as_ref().map(|l| l.key.clone()))
            .unwrap_or_default();
        let active = if track_key.is_empty() {
            None
        } else {
            let pos = self.scene.position_at(now);
            self.scene
                .model
                .lyrics
                .as_ref()
                .and_then(|l| crate::lyrics::active_window_indexed(&l.lines, pos))
                .map(|(idx, _, cur, next)| {
                    let (next_idx, next_txt) = match next {
                        Some((ni, nt)) => (Some(ni), Some(nt.to_string())),
                        None => (None, None),
                    };
                    (idx, cur.to_string(), next_idx, next_txt)
                })
        };
        let (next_idx, cur_line, upcoming_idx, next_line) = match active {
            Some((idx, cur, ni, nt)) => (Some(idx), Some(cur), ni, nt),
            None => (None, None, None, None),
        };
        if track_key != self.lyric_track_key {
            self.lyric_track_key = track_key;
            self.lyric_prev_idx = None;
            self.lyric_line_idx = next_idx;
            self.lyric_prev_cur = None;
            self.lyric_prev_next_idx = None;
            self.lyric_prev_next = None;
            self.lyric_cur_cached = cur_line;
            self.lyric_next_idx_cached = upcoming_idx;
            self.lyric_next_cached = next_line;
            self.lyric_dir = 1.0;
            self.lyric_anim_started = None;
        } else if next_idx != self.lyric_line_idx || cur_line != self.lyric_cur_cached {
            self.lyric_dir = match (self.lyric_line_idx, next_idx) {
                (Some(old), Some(new)) if new < old => -1.0,
                _ => 1.0,
            };
            self.lyric_prev_idx = self.lyric_line_idx;
            self.lyric_prev_cur = self.lyric_cur_cached.take();
            self.lyric_prev_next_idx = self.lyric_next_idx_cached;
            self.lyric_prev_next = self.lyric_next_cached.take();
            self.lyric_line_idx = next_idx;
            self.lyric_cur_cached = cur_line;
            self.lyric_next_idx_cached = upcoming_idx;
            self.lyric_next_cached = next_line;
            self.lyric_anim_started = Some(now);
        }
    }

    fn scene_frame(
        &self,
        now: Instant,
        clock_now: DateTime<Local>,
        battery: Option<BatteryInfo>,
    ) -> SceneFrame {
        let pomo_quote = self
            .pomo_quote
            .and_then(|(txt, until)| (until > now).then_some(txt));
        let inline_vol = self
            .inline_vol
            .and_then(|(pct, muted, until)| (until > now).then_some((pct, muted)));
        SceneFrame {
            width: self.w.value,
            time: now.duration_since(self.started).as_secs_f32(),
            opacity: self.opacity.value,
            player_reveal: player_reveal(self.scene.player_open.value),
            media_position: self.scene.position_at(now),
            clock_now,
            battery,
            hover_btn: self.hover_btn,
            show_output_menu: self.show_output_menu,
            lyrics_enabled: self.lyrics_enabled,
            shelf_scroll: self.shelf_scroll,
            drag_ready: self.drag_near,
            drag_files_over: self.drag_files_over,
            stack_page: self.stack_page,
            reduce_motion: self.reduce_motion,
            pomo_quote,
            inline_vol,
            lyric_ease: lyric_ease(self.lyric_anim_started, now),
            lyric_dir: self.lyric_dir,
        }
    }

    fn draw_inner(&mut self, frame: SceneFrame) -> Result<Option<f32>> {
        let split = self.active_split();
        let split_left_sec = self.active_split_left();
        let split_right_active = split.is_some();
        let split_left_active = split_left_sec.is_some();
        let g = self.gfx.as_mut().ok_or_else(Error::empty)?;
        let dc = g.dc.clone();
        let p = Painter {
            dc: &dc,
            dw: &g.dw,
            cover: None,
            icon: None,
            opacity: 1.0,
        };
        let style = self.scene.model.style;
        let (w, h, r) = (self.w.value, self.h.value, self.r.value);
        let (pose, place) = (self.pose, self.place_now);
        let x0 = (WIN_W - w) / 2.0;
        let x1 = x0 + w;
        let inset = notch_top_inset(style, h);
        let size = (style, w, h, r, split_left_active, split_right_active);
        let (shape, rim) = match g.shape.as_ref().filter(|shape| shape.size == size) {
            Some(shape) => (shape.geometry.clone(), shape.rim.clone()),
            None => {
                let geometry =
                    p.island_shape(style, x0, x1, h, r, split_left_active, split_right_active)?;
                let rim =
                    p.island_rim(style, x0, x1, h, r, split_left_active, split_right_active)?;
                g.shape = Some(IslandShape {
                    size,
                    geometry: geometry.clone(),
                    rim: rim.clone(),
                });
                (geometry, rim)
            }
        };
        // Saat mengecil jadi garis, latar hitam memudar habis sehingga yang tersisa hanya
        // garis tipis (sama untuk Notch dan Capsule, sesuai mockup).
        let solid = backdrop_alpha(h);
        let backdrop = p.brush(ISL, solid)?;
        let border = if solid > 0.0 {
            let alpha = match style {
                IslandStyle::Capsule => 0.14 * solid,
                IslandStyle::Notch => 0.06 * solid,
            };
            p.brush(WHITE, alpha).ok()
        } else {
            None
        };
        // SAFETY: menggambar ke target milik swap chain jendela ini.
        unsafe {
            dc.BeginDraw();
            dc.Clear(Some(&rgba(0, 0.0)));
            dc.SetTransform(&Matrix3x2::translation(0.0, self.y.value));
        }
        // SAFETY: menggambar ke target milik swap chain jendela ini.
        unsafe {
            dc.FillGeometry(&shape, &backdrop, None);
            dc.SetTransform(&Matrix3x2::translation(0.0, self.y.value + inset));
            dc.PushAxisAlignedClip(
                &D2D_RECT_F {
                    left: x0,
                    top: 0.0,
                    right: x1,
                    bottom: h,
                },
                D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );
        }
        self.hit.buttons.clear();
        self.hit.rects.clear();
        self.hit.seek_area = None;
        self.hit.stack_bar_rect = None;
        self.hit.pomo_adjust_rect = None;
        self.hit.split_rect = None;
        self.hit.shelf_viewport = None;
        let draw = (|| -> Result<Option<f32>> {
            let mut ignored = PlayerHit::default();
            for previous in &mut self.outgoing {
                let frame = SceneFrame {
                    opacity: previous.opacity.value,
                    ..previous.frame
                };
                g.draw_scene(
                    &mut previous.scene,
                    frame,
                    PrevLyrics::default(),
                    &self.output_devices,
                    &self.hw_snapshot,
                    &mut ignored,
                )?;
            }
            let want = g.draw_scene(
                &mut self.scene,
                frame,
                PrevLyrics {
                    cur_idx: self.lyric_prev_idx,
                    cur: self.lyric_prev_cur.as_deref(),
                    next_idx: self.lyric_prev_next_idx,
                    next: self.lyric_prev_next.as_deref(),
                },
                &self.output_devices,
                &self.hw_snapshot,
                &mut self.hit,
            )?;
            if place.alpha > 0.01 {
                let p = Painter {
                    dc: &dc,
                    dw: &g.dw,
                    cover: None,
                    icon: None,
                    opacity: 1.0,
                };
                p.mascot(&pose, x0 + place.dx, place.cy, place.size, place.alpha)?;
            }
            Ok(want)
        })();
        self.shelf_max_scroll = self.hit.shelf_viewport.map_or(0.0, |(vp, content_h)| {
            (content_h - (vp.bottom - vp.top)).max(0.0)
        });
        // SAFETY: klip dibuka terlebih dahulu sebelum gelembung Split / border digambar.
        unsafe {
            dc.PopAxisAlignedClip();
            dc.SetTransform(&Matrix3x2::translation(0.0, self.y.value));
            if let Some(border) = border.as_ref() {
                let rim_geo = rim.as_ref().unwrap_or(&shape);
                dc.DrawGeometry(rim_geo, border, 1.0, None);
            }
        }
        if draw.is_ok() && solid > 0.1 {
            if let Some(sec) = split_left_sec {
                let sb = split_bubble_dip_rect(SplitSide::Left, style, w, 0.0, false);
                let br = (sb.bottom - sb.top) / 2.0;
                let sp = Painter {
                    dc: &dc,
                    dw: &g.dw,
                    cover: None,
                    icon: None,
                    opacity: self.opacity.value * solid,
                };
                sp.fill_round([sb.left, sb.top, sb.right, sb.bottom], br, ISL, 1.0)?;
                if style == IslandStyle::Capsule {
                    sp.stroke_round([sb.left, sb.top, sb.right, sb.bottom], br, WHITE, 0.14, 1.0)?;
                }
                sp.split_bubble(sec, &self.scene.model, sb, frame.time)?;
            }
            if let Some(sec) = split {
                let both_priv = sec == SplitSecondary::Privacy
                    && self.scene.model.privacy_enabled
                    && self.scene.model.privacy.visible_cam()
                    && self.scene.model.privacy.visible_mic();
                let sb = split_bubble_dip_rect(SplitSide::Right, style, w, 0.0, both_priv);
                let br = (sb.bottom - sb.top) / 2.0;
                let sp = Painter {
                    dc: &dc,
                    dw: &g.dw,
                    cover: None,
                    icon: None,
                    opacity: self.opacity.value * solid,
                };
                sp.fill_round([sb.left, sb.top, sb.right, sb.bottom], br, ISL, 1.0)?;
                if style == IslandStyle::Capsule || self.split_hover {
                    let border_a = if self.split_hover { 0.28 } else { 0.14 };
                    sp.stroke_round(
                        [sb.left, sb.top, sb.right, sb.bottom],
                        br,
                        WHITE,
                        border_a,
                        1.0,
                    )?;
                }
                sp.split_bubble(sec, &self.scene.model, sb, frame.time)?;
                self.hit.split_rect = Some(D2D_RECT_F {
                    left: sb.left,
                    top: sb.top,
                    right: sb.right,
                    bottom: sb.bottom,
                });
            }
        }
        // SAFETY: sesi gambar ditutup, lalu frame disajikan via DirectComposition swap chain.
        unsafe {
            dc.SetTransform(&Matrix3x2::identity());
            let end = dc.EndDraw(None, None);
            let want = draw?;
            end?;
            // DirectComposition + FLIP_SEQUENTIAL sudah dikomposisikan DWM tanpa tearing;
            // interval 0 mencegah tunggu VBlank ganda setelah waitable timer resolusi tinggi.
            g.swap.Present(0, DXGI_PRESENT(0)).ok()?;
            self.painted_notify_id = (self.scene.mode == Mode::Notify)
                .then(|| self.scene.model.notification.as_ref().map(|n| n.id))
                .flatten();
            self.painted_alarm_id = (self.scene.mode == Mode::Alarm)
                .then(|| self.scene.model.alarm_ringing.as_ref().map(|a| a.id))
                .flatten();
            if self.outgoing.is_empty() && self.scene.model.media.is_none() {
                g.cover = None;
                g.mini_label = None;
            }
            if self.scene.model.notification.is_none() && self.outgoing.is_empty() {
                g.notify_icon = None;
            }
            Ok(want)
        }
    }
}

impl Scene {
    fn compact_width(&self) -> f32 {
        if self.model.assistant.partial.trim().is_empty() {
            220.0
        } else {
            400.0
        }
    }

    fn position_at(&self, now: Instant) -> u64 {
        let Some(media) = self.model.media.as_ref().filter(|m| m.duration_ms > 0) else {
            return 0;
        };
        let elapsed = if media.playing {
            now.duration_since(self.media_at).as_millis() as u64
        } else {
            0
        };
        media
            .position_ms
            .saturating_add(elapsed)
            .min(media.duration_ms)
    }

    fn timeline_interval(&self, position: u64, min_ms: u32) -> u32 {
        let Some(media) = self
            .model
            .media
            .as_ref()
            .filter(|m| m.playing && m.duration_ms > 0)
        else {
            return 0;
        };
        if position >= media.duration_ms {
            return 0;
        }
        // Hitung ulang ketika indikator bergeser kira-kira satu DIP, atau detik berubah.
        (media.duration_ms / 300).clamp(u64::from(min_ms), 1000) as u32
    }
}

type LyricWindow<'a> = (usize, Option<&'a str>, &'a str, Option<(usize, &'a str)>);

#[derive(Clone, Copy, Default)]
struct PrevLyrics<'a> {
    cur_idx: Option<usize>,
    cur: Option<&'a str>,
    next_idx: Option<usize>,
    next: Option<&'a str>,
}

impl Gfx {
    #[allow(clippy::too_many_arguments)]
    fn draw_scene(
        &mut self,
        scene: &mut Scene,
        frame: SceneFrame,
        prev_lyrics: PrevLyrics<'_>,
        output_devices: &[crate::audio_out::AudioDevice],
        hw: &crate::hw_monitor::HwSnapshot,
        hit: &mut PlayerHit,
    ) -> Result<Option<f32>> {
        let reveal = frame.player_reveal;
        let notify_icon = scene
            .model
            .notification
            .as_ref()
            .and_then(|n| n.icon.clone())
            .filter(|_| scene.mode == Mode::Notify);
        self.load_notify_icon(notify_icon.as_ref());
        let media = scene.model.media.as_ref().filter(|_| scene.mode.is_media());
        let is_youtube = media.is_some_and(|m| m.source.to_ascii_lowercase().contains("youtube"));
        let lyrics_active = frame.lyrics_enabled && !is_youtube;
        let lyric_win =
            media.filter(|_| lyrics_active).and_then(|_| {
                scene.model.lyrics.as_ref().and_then(|l| {
                    crate::lyrics::active_window_indexed(&l.lines, frame.media_position)
                })
            });
        let mut mini_metrics = None;
        if let Some(media) = media {
            // Cover dipakai juga oleh mode ringkas (22 px).
            self.load_cover(media.artwork.as_ref());
            if reveal < 1.0 {
                let show_batt = frame.battery.filter(|_| scene.model.battery).is_some();
                mini_metrics = Some(self.prepare_mini_metrics(
                    media,
                    lyric_win.map(|(_, _, cur, _)| cur),
                    scene.model.clock,
                    frame.clock_now,
                    show_batt,
                    &mut scene.text,
                )?);
            }
        }
        let p = Painter {
            dc: &self.dc,
            dw: &self.dw,
            cover: self.cover.as_ref().map(|(_, bitmap)| bitmap),
            icon: self.notify_icon.as_ref().map(|(_, bitmap)| bitmap),
            opacity: frame.opacity,
        };
        let t = frame.time;
        match scene.mode {
            Mode::CollapsedLine => p.fill_round(
                [
                    (WIN_W - COLLAPSED_LINE_WIDTH) / 2.0 + 8.0,
                    1.0,
                    (WIN_W + COLLAPSED_LINE_WIDTH) / 2.0 - 8.0,
                    3.0,
                ],
                1.0,
                WHITE,
                0.28,
            )?,
            Mode::Idle => {
                let show_clock = scene.model.clock;
                let batt = frame.battery.filter(|_| scene.model.battery);
                let show_batt = batt.is_some();
                let (cam, mic) = if scene.model.privacy_enabled {
                    (
                        scene.model.privacy.visible_cam(),
                        scene.model.privacy.visible_mic(),
                    )
                } else {
                    (false, false)
                };
                if show_clock || show_batt || cam || mic {
                    let (w, h, _) = idle_dimensions_with_privacy(show_clock, show_batt, cam, mic);
                    let x0 = (WIN_W - w) / 2.0;
                    let x1 = (WIN_W + w) / 2.0;
                    let cy = h / 2.0;
                    let mut left_x = x0 + 38.0;
                    if cam {
                        p.icon_cam(left_x, cy, 0.72, APPLE_GREEN, 1.0)?;
                        left_x += 16.0;
                    }
                    if mic {
                        p.icon_mic(left_x, cy, 0.72, APPLE_AMBER, 1.0, false)?;
                    }
                    let mut cursor = x1 - 14.0;
                    if let Some(info) = batt {
                        let (pct_txt, col) = info.display();
                        let pct = &scene
                            .text
                            .battery_pct
                            .get(
                                &self.dw,
                                &pct_txt,
                                11.5,
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                42.0,
                                false,
                            )?
                            .text;
                        p.draw_text(pct, cursor - pct.w, (h - pct.h) / 2.0 - 0.5, col, 0.94)?;
                        if info.charging {
                            p.icon_bolt(cursor - pct.w - 7.0, cy, 4.2, col, 0.96)?;
                            cursor -= pct.w + 20.0;
                        } else {
                            cursor -= pct.w + 8.0;
                        }
                    }
                    if show_clock {
                        let now_txt = frame.clock_now.format("%H:%M").to_string();
                        let clk = &scene
                            .text
                            .clock
                            .get(
                                &self.dw,
                                &now_txt,
                                12.5,
                                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                68.0,
                                false,
                            )?
                            .text;
                        p.draw_text(clk, cursor - clk.w, (h - clk.h) / 2.0 - 0.5, WHITE, 0.94)?;
                    }
                }
            }
            Mode::Hub => p.hub(
                &scene.model,
                frame,
                frame.clock_now,
                frame.battery.filter(|_| scene.model.battery),
                hw,
                hit,
            )?,
            Mode::Alarm => {
                if let Some(alarm) = scene.model.alarm_ringing.clone() {
                    return p.alarm_card(&scene.model, &alarm, frame, hit).map(Some);
                }
            }
            Mode::Notify => {
                if let Some(notif) = scene.model.notification.clone() {
                    return p.notify(scene, &notif, frame, hit).map(Some);
                }
            }
            Mode::Compact => {
                let width = scene.compact_width();
                let x = (WIN_W - frame.width.min(width)) / 2.0;
                p.compact(scene, x, width, t)?;
            }
            Mode::Card => {
                let x = (WIN_W - frame.width.min(CARD_WIDTH)) / 2.0;
                return p
                    .card(
                        scene,
                        x,
                        t,
                        frame.clock_now,
                        frame.battery.filter(|_| scene.model.battery),
                        frame.hover_btn,
                        hit,
                    )
                    .map(Some);
            }
            Mode::Greet => {
                if let Some(g) = scene.model.greeting.as_ref() {
                    let x = (WIN_W - frame.width) / 2.0;
                    let text = &scene
                        .text
                        .heard
                        .get(
                            &self.dw,
                            &g.text,
                            14.0,
                            DWRITE_FONT_WEIGHT_NORMAL,
                            (frame.width - COMPACT_TEXT_X - 16.0).max(1.0),
                            false,
                        )?
                        .text;
                    p.draw_text(
                        text,
                        x + COMPACT_TEXT_X,
                        (MINI_HEIGHT - text.h) / 2.0,
                        WHITE,
                        1.0,
                    )?;
                }
            }
            Mode::Mini | Mode::Player => {
                let Some(media) = media.cloned() else {
                    return Ok(None);
                };
                let has_lyrics = lyrics_active && scene.model.lyrics.is_some();
                if reveal < 1.0 {
                    if let (Some((mini_w, mini_right)), Some(label)) =
                        (mini_metrics, self.mini_label.as_ref())
                    {
                        let live_mini_w = if scene.mode == Mode::Mini {
                            frame.width.max(MINI_MIN_WIDTH)
                        } else {
                            mini_w
                        };
                        let mini = Painter {
                            opacity: frame.opacity * (1.0 - reveal),
                            ..p
                        };
                        mini.mini(
                            &media,
                            label,
                            live_mini_w,
                            mini_right,
                            (
                                lyric_win.map(|(_, _, cur, _)| cur),
                                prev_lyrics.cur,
                                frame.lyric_ease,
                                frame.lyric_dir,
                            ),
                            frame.inline_vol,
                            &mut scene.text.mini_lyric,
                            scene.model.clock,
                            frame.clock_now,
                            &mut scene.text.clock,
                            frame.battery.filter(|_| scene.model.battery),
                            &mut scene.text.battery_pct,
                            t,
                        )?;
                    }
                }
                if reveal > 0.0 {
                    let player = Painter {
                        opacity: frame.opacity * reveal,
                        ..p
                    };
                    player.player(
                        &scene.model,
                        &media,
                        frame,
                        has_lyrics,
                        lyric_win,
                        prev_lyrics,
                        output_devices,
                        hw,
                        hit,
                    )?;
                    if scene.mode != Mode::Player || frame.opacity * reveal < 0.8 {
                        hit.buttons.clear();
                        hit.rects.clear();
                        hit.seek_area = None;
                        hit.stack_bar_rect = None;
                        hit.pomo_adjust_rect = None;
                    }
                }
            }
            Mode::HudPeek => {
                if let Some(hud) = scene.model.volume_hud.as_ref() {
                    p.hud_peek(hud)?;
                }
            }
            Mode::Timer | Mode::Stopwatch => {
                let expanded = frame.width > TIMER_COMPACT_WIDTH + 32.0;
                p.timer_or_sw(&scene.model, expanded, frame, hit)?;
            }
            Mode::Pomodoro => {
                let expanded = frame.width > POMODORO_COMPACT_WIDTH + 32.0;
                p.pomodoro(&scene.model, expanded, frame, hit)?;
            }
            Mode::Calendar => {
                if let Some(ev) = scene.model.calendar.as_ref() {
                    p.calendar(ev, frame.clock_now)?;
                }
            }
            Mode::Meeting => {
                p.meeting_pill(&scene.model, frame, hit)?;
            }
            Mode::VoiceInvite => {
                if let Some(inv) = scene.model.voice_invite.as_ref() {
                    let x0 = (WIN_W - frame.width) / 2.0;
                    let x1 = x0 + frame.width;
                    let cy = MINI_HEIGHT / 2.0;
                    let mut right_edge = x1 - 14.0;
                    if inv.mic_muted {
                        let btn_lbl = crate::i18n::text(scene.model.language, "isl_invite_btn");
                        let btn_w = 72.0;
                        let rect = D2D_RECT_F {
                            left: right_edge - btn_w,
                            top: cy - 11.0,
                            right: right_edge,
                            bottom: cy + 11.0,
                        };
                        let hovered = frame.hover_btn == Some(HitAction::InviteUnmute);
                        p.fill_round(
                            [rect.left, rect.top, rect.right, rect.bottom],
                            11.0,
                            APPLE_BLUE,
                            if hovered { 0.85 } else { 1.0 },
                        )?;
                        let bt = p.text(
                            btn_lbl,
                            11.5,
                            DWRITE_FONT_WEIGHT_SEMI_BOLD,
                            btn_w - 8.0,
                            false,
                        )?;
                        p.draw_text(
                            &bt,
                            (rect.left + rect.right - bt.w) / 2.0,
                            cy - bt.h / 2.0,
                            WHITE,
                            1.0,
                        )?;
                        hit.rects.push((rect, HitAction::InviteUnmute));
                        right_edge = rect.left - 8.0;
                    }
                    let key = if inv.mic_muted {
                        "isl_invite_muted"
                    } else {
                        "isl_invite_ready"
                    };
                    let msg = crate::i18n::text(scene.model.language, key);
                    let tx = x0 + COMPACT_TEXT_X;
                    let lt = &scene
                        .text
                        .heard
                        .get(
                            &self.dw,
                            msg,
                            12.5,
                            DWRITE_FONT_WEIGHT_MEDIUM,
                            (right_edge - tx).max(1.0),
                            false,
                        )?
                        .text;
                    p.draw_text(lt, tx, cy - lt.h / 2.0, WHITE, 0.94)?;
                }
            }
            Mode::Shelf => {
                p.shelf(&scene.model, frame, hit)?;
            }
            Mode::UpdateCard => {
                if let Some(notice) = scene.model.update.clone() {
                    return p.update_card(&scene.model, &notice, frame, hit).map(Some);
                }
            }
            Mode::UpdateLine => {
                if let Some(notice) = scene.model.update.as_ref() {
                    p.update_line(notice)?;
                }
            }
            Mode::None => {}
        }
        Ok(None)
    }

    fn prepare_mini_metrics(
        &mut self,
        media: &NowPlaying,
        active_lyric: Option<&str>,
        show_clock: bool,
        clock_now: DateTime<Local>,
        show_battery: bool,
        text: &mut AssistantLayouts,
    ) -> Result<(f32, MiniRightLayout)> {
        let clock_w = if show_clock {
            let now_txt = clock_now.format("%H:%M").to_string();
            Some(
                text.clock
                    .get(
                        &self.dw,
                        &now_txt,
                        12.0,
                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                        56.0,
                        false,
                    )?
                    .text
                    .w,
            )
        } else {
            None
        };
        let track_right = mini_right_layout(clock_w, show_battery, true);
        self.load_mini_label(media, mini_max_text_width(track_right))?;
        if let Some(line) = active_lyric {
            // Mode lirik menyembunyikan wave kanan supaya baris panjang tidak sempit/terpotong.
            let right = mini_right_layout(None, false, false);
            let max_text_w = mini_max_text_width_for(right, MINI_LYRIC_MAX_WIDTH);
            let content_w = text
                .mini_lyric
                .get(
                    &self.dw,
                    line,
                    12.5,
                    DWRITE_FONT_WEIGHT_MEDIUM,
                    max_text_w,
                    false,
                )?
                .text
                .w;
            return Ok((
                mini_width_for(content_w, right, MINI_LYRIC_MAX_WIDTH),
                right,
            ));
        }
        let content_w = self.mini_label.as_ref().map_or(0.0, |l| l.text.w);
        Ok((mini_width(content_w, track_right), track_right))
    }

    fn load_mini_label(&mut self, media: &NowPlaying, max_w: f32) -> Result<()> {
        if self.mini_label.as_ref().is_some_and(|label| {
            label.title == media.title
                && label.artist == media.artist
                && (label.max_w - max_w).abs() < 0.5
        }) {
            return Ok(());
        }
        let p = Painter {
            dc: &self.dc,
            dw: &self.dw,
            cover: None,
            icon: None,
            opacity: 1.0,
        };
        self.mini_label = Some(MiniLabel::new(media, max_w, &p)?);
        Ok(())
    }

    fn load_cover(&mut self, artwork: Option<&Arc<Artwork>>) {
        self.cover = Self::reuse_or_upload(&self.dc, self.cover.take(), artwork);
    }

    fn load_notify_icon(&mut self, artwork: Option<&Arc<Artwork>>) {
        self.notify_icon = Self::reuse_or_upload(&self.dc, self.notify_icon.take(), artwork);
    }

    /// Pakai bitmap yang sudah dimuat bila gambarnya sama, kalau tidak unggah yang baru.
    fn reuse_or_upload(
        dc: &ID2D1DeviceContext,
        current: Option<(Arc<Artwork>, ID2D1Bitmap1)>,
        artwork: Option<&Arc<Artwork>>,
    ) -> Option<(Arc<Artwork>, ID2D1Bitmap1)> {
        let artwork = artwork?;
        if current
            .as_ref()
            .is_some_and(|(loaded, _)| Arc::ptr_eq(artwork, loaded))
        {
            return current;
        }
        let properties = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            ..Default::default()
        };
        // SAFETY: BGRA penuh dari decoder. Direct2D menyalin buffer dengan pitch 4 byte per piksel.
        unsafe {
            dc.CreateBitmap(
                D2D_SIZE_U {
                    width: artwork.side,
                    height: artwork.side,
                },
                Some(artwork.pixels.as_ptr().cast()),
                artwork.side * 4,
                &properties,
            )
        }
        .ok()
        .map(|bitmap| (artwork.clone(), bitmap))
    }

    fn new(hwnd: HWND, dpi: u32) -> Result<Self> {
        let scale = dpi as f32 / 96.0;
        let (pw, ph) = ((WIN_W * scale) as u32, (WIN_H * scale) as u32);
        // SAFETY: pembuatan objek COM standar; semua pointer berasal dari API itu sendiri.
        unsafe {
            let mut d3d: Option<ID3D11Device> = None;
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                Default::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut d3d),
                None,
                None,
            )?;
            let d3d = d3d.ok_or_else(Error::empty)?;
            let dxgi: IDXGIDevice = d3d.cast()?;
            let factory: IDXGIFactory2 = CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: pw,
                Height: ph,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                Flags: DXGI_SWAP_CHAIN_FLAG(0).0 as u32,
                ..Default::default()
            };
            let swap = factory.CreateSwapChainForComposition(&dxgi, &desc, None)?;

            let d2f: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let device = d2f.CreateDevice(&dxgi)?;
            let dc = device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let surface: IDXGISurface = swap.GetBuffer(0)?;
            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: dpi as f32,
                dpiY: dpi as f32,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            };
            let bitmap = dc.CreateBitmapFromDxgiSurface(&surface, Some(&props))?;
            dc.SetTarget(&bitmap);
            dc.SetDpi(dpi as f32, dpi as f32);
            dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);

            let dcomp: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
            let target = dcomp.CreateTargetForHwnd(hwnd, true)?;
            let visual = dcomp.CreateVisual()?;
            visual.SetContent(&swap)?;
            target.SetRoot(&visual)?;
            dcomp.Commit()?;

            let dw: IDWriteFactory = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?;
            Ok(Self {
                swap,
                dc,
                _target: target,
                _visual: visual,
                _dcomp: dcomp,
                dw,
                dpi,
                cover: None,
                notify_icon: None,
                mini_label: None,
                shape: None,
            })
        }
    }
}

// ---------------------------------------------------------------- menggambar

struct Painter<'a> {
    dc: &'a ID2D1DeviceContext,
    dw: &'a IDWriteFactory,
    cover: Option<&'a ID2D1Bitmap1>,
    /// Ikon aplikasi banner notifikasi.
    icon: Option<&'a ID2D1Bitmap1>,
    opacity: f32,
}

/// Teks satu gaya untuk diukur/digambar.
struct Text {
    layout: IDWriteTextLayout,
    w: f32,
    h: f32,
}

// Satu layout per peran di setiap scene, termasuk scene yang sedang memudar.
#[derive(Default)]
struct AssistantLayouts {
    status: LayoutSlot,
    heard: LayoutSlot,
    reply: LayoutSlot,
    action: LayoutSlot,
    clock: LayoutSlot,
    battery_pct: LayoutSlot,
    mini_lyric: LayoutSlot,
    notify_app: LayoutSlot,
    notify_title: LayoutSlot,
    notify_body: LayoutSlot,
    notify_badge: LayoutSlot,
}

#[derive(Default)]
struct LayoutSlot(Option<CachedText>);

#[derive(PartialEq)]
struct LayoutStyle {
    size: f32,
    weight: DWRITE_FONT_WEIGHT,
    width: f32,
    wrap: bool,
}

struct CachedText {
    value: String,
    style: LayoutStyle,
    text: Text,
    dim: Option<DimmedReply>,
}

struct DimmedReply {
    brush: ID2D1SolidColorBrush,
    opacity: f32,
    shown: Option<usize>,
    start: u32,
}

impl LayoutSlot {
    fn get(
        &mut self,
        dw: &IDWriteFactory,
        value: &str,
        size: f32,
        weight: DWRITE_FONT_WEIGHT,
        width: f32,
        wrap: bool,
    ) -> Result<&mut CachedText> {
        let style = LayoutStyle {
            size,
            weight,
            width,
            wrap,
        };
        let cache_hit = self
            .0
            .as_ref()
            .is_some_and(|entry| entry.value == value && entry.style == style);
        if !cache_hit {
            let created = CachedText {
                text: Text::new(dw, value, &style)?,
                value: value.to_owned(),
                style,
                dim: None,
            };
            return Ok(self.0.insert(created));
        }
        self.0.as_mut().ok_or_else(Error::empty)
    }
}

impl CachedText {
    fn dim_unspoken(&mut self, p: &Painter<'_>, shown: usize) -> Result<()> {
        let dim = match self.dim.as_mut() {
            Some(d) => d,
            None => {
                let opaque = Painter { opacity: 1.0, ..*p };
                self.dim.insert(DimmedReply {
                    brush: opaque.brush(WHITE, 0.38)?,
                    opacity: 1.0,
                    shown: None,
                    start: self.value.encode_utf16().count() as u32,
                })
            }
        };
        if dim.opacity != p.opacity {
            // SAFETY: brush dan layout dimiliki scene yang sama dan memakai device aktif.
            unsafe { dim.brush.SetOpacity(p.opacity) };
            dim.opacity = p.opacity;
        }
        if dim.shown != Some(shown) {
            let next = self
                .value
                .chars()
                .take(shown)
                .map(|c| c.len_utf16() as u32)
                .sum();
            update_dim_range(&self.text.layout, dim.start, next, (&dim.brush).into())?;
            dim.start = next;
            dim.shown = Some(shown);
        }
        Ok(())
    }
}

fn update_dim_range(
    layout: &IDWriteTextLayout,
    previous: u32,
    next: u32,
    effect: &IUnknown,
) -> Result<()> {
    if previous == next {
        return Ok(());
    }
    let range = DWRITE_TEXT_RANGE {
        startPosition: previous.min(next),
        length: previous.abs_diff(next),
    };
    // SAFETY: kedua posisi berada dalam layout dan dihitung dalam unit UTF-16.
    unsafe { layout.SetDrawingEffect((next < previous).then_some(effect), range) }
}

struct MiniLabel {
    title: String,
    artist: String,
    max_w: f32,
    text: Text,
    note: Text,
    artist_brush: Option<ID2D1SolidColorBrush>,
}

impl MiniLabel {
    fn new(media: &NowPlaying, max_w: f32, p: &Painter<'_>) -> Result<Self> {
        let line = if media.artist.is_empty() {
            media.title.clone()
        } else {
            format!("{} · {}", media.title, media.artist)
        };
        let text = p.text(&line, 13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, max_w, false)?;
        let note = p.text("♪", 13.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 22.0, false)?;
        let artist_brush = if media.artist.is_empty() {
            None
        } else {
            let start = media.title.encode_utf16().count() as u32;
            let range = DWRITE_TEXT_RANGE {
                startPosition: start,
                length: line.encode_utf16().count() as u32 - start,
            };
            let brush = p.brush(WHITE, 0.62)?;
            // SAFETY: rentang berada di dalam layout, brush disimpan bersama layout.
            unsafe {
                text.layout
                    .SetFontWeight(DWRITE_FONT_WEIGHT_NORMAL, range)?;
                text.layout.SetDrawingEffect(&brush, range)?;
            }
            Some(brush)
        };
        Ok(Self {
            title: media.title.clone(),
            artist: media.artist.clone(),
            max_w,
            text,
            note,
            artist_brush,
        })
    }
}

static FONT_FAMILY: OnceLock<Vec<u16>> = OnceLock::new();

fn has_font_family(dw: &IDWriteFactory, family: PCWSTR) -> bool {
    // SAFETY: membaca koleksi font sistem DirectWrite.
    unsafe {
        let mut coll = None;
        if dw.GetSystemFontCollection(&mut coll, false).is_err() {
            return false;
        }
        let Some(coll) = coll else {
            return false;
        };
        let mut idx = 0_u32;
        let mut exists = BOOL(0);
        coll.FindFamilyName(family, &mut idx, &mut exists).is_ok() && exists.as_bool()
    }
}

/// Pilih Segoe UI Variable Text di Windows 11, jatuh ke Segoe UI di Windows 10.
fn font_family(dw: &IDWriteFactory) -> PCWSTR {
    let wide = FONT_FAMILY.get_or_init(|| {
        let name = if has_font_family(dw, w!("Segoe UI Variable Text")) {
            "Segoe UI Variable Text\0"
        } else {
            "Segoe UI\0"
        };
        name.encode_utf16().collect()
    });
    PCWSTR(wide.as_ptr())
}

impl Painter<'_> {
    fn brush(&self, hex: u32, a: f32) -> Result<ID2D1SolidColorBrush> {
        // SAFETY: membuat brush di device context yang sedang dipakai.
        unsafe {
            self.dc
                .CreateSolidColorBrush(&rgba(hex, a * self.opacity), None)
        }
    }

    /// Siapkan teks: `size` px, `weight`, lebar maksimum, satu baris (dipotong "…") atau
    /// membungkus ke baris berikutnya.
    fn text(
        &self,
        s: &str,
        size: f32,
        weight: DWRITE_FONT_WEIGHT,
        max_w: f32,
        wrap: bool,
    ) -> Result<Text> {
        Text::new(
            self.dw,
            s,
            &LayoutStyle {
                size,
                weight,
                width: max_w,
                wrap,
            },
        )
    }
}

impl Text {
    fn new(dw: &IDWriteFactory, s: &str, style: &LayoutStyle) -> Result<Self> {
        let wide: Vec<u16> = s.encode_utf16().collect();
        // SAFETY: format dan layout DirectWrite dari string lokal.
        unsafe {
            let format = dw.CreateTextFormat(
                font_family(dw),
                None,
                style.weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                style.size,
                w!("id-ID"),
            )?;
            if !style.wrap {
                format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                let sign = dw.CreateEllipsisTrimmingSign(&format)?;
                let trim = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    delimiter: 0,
                    delimiterCount: 0,
                };
                format.SetTrimming(&trim, &sign)?;
            }
            let layout = dw.CreateTextLayout(&wide, &format, style.width.max(1.0), 1000.0)?;
            let mut m = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut m)?;
            Ok(Text {
                layout,
                w: m.widthIncludingTrailingWhitespace.min(style.width),
                h: m.height,
            })
        }
    }
}

impl Painter<'_> {
    fn draw_text(&self, t: &Text, x: f32, y: f32, hex: u32, a: f32) -> Result<()> {
        let b = self.brush(hex, a)?;
        // SAFETY: layout dan brush valid untuk frame ini.
        unsafe {
            self.dc.DrawTextLayout(
                Vector2 { X: x, Y: y },
                &t.layout,
                &b,
                D2D1_DRAW_TEXT_OPTIONS_NONE,
            );
        }
        Ok(())
    }

    fn fill_round(&self, [l, t, r, b]: [f32; 4], radius: f32, hex: u32, a: f32) -> Result<()> {
        let br = self.brush(hex, a)?;
        // SAFETY: menggambar di dalam BeginDraw/EndDraw.
        unsafe {
            self.dc.FillRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: l,
                        top: t,
                        right: r,
                        bottom: b,
                    },
                    radiusX: radius,
                    radiusY: radius,
                },
                &br,
            );
        }
        Ok(())
    }

    fn circle(&self, x: f32, y: f32, radius: f32, hex: u32, a: f32) -> Result<()> {
        let br = self.brush(hex, a)?;
        // SAFETY: menggambar di dalam BeginDraw/EndDraw.
        unsafe {
            self.dc.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: x, Y: y },
                    radiusX: radius,
                    radiusY: radius,
                },
                &br,
            );
        }
        Ok(())
    }

    fn path(&self, build: impl FnOnce(&ID2D1GeometrySink)) -> Result<ID2D1PathGeometry> {
        // SAFETY: geometri baru dari factory device context ini.
        unsafe {
            let factory = self.dc.GetFactory()?;
            let geo = factory.CreatePathGeometry()?;
            let sink = geo.Open()?;
            build(&sink);
            sink.Close()?;
            Ok(geo)
        }
    }

    fn arc(sink: &ID2D1GeometrySink, x: f32, y: f32, r: f32, dir: D2D1_SWEEP_DIRECTION) {
        // SAFETY: sink terbuka.
        unsafe {
            sink.AddArc(&D2D1_ARC_SEGMENT {
                point: Vector2 { X: x, Y: y },
                size: D2D_SIZE_F {
                    width: r,
                    height: r,
                },
                rotationAngle: 0.0,
                sweepDirection: dir,
                arcSize: D2D1_ARC_SIZE_SMALL,
            });
        }
    }

    fn line(sink: &ID2D1GeometrySink, x: f32, y: f32) {
        // SAFETY: sink terbuka.
        unsafe { sink.AddLine(Vector2 { X: x, Y: y }) }
    }

    /// Bentuk pulau: notch menempel ke tepi layar (hilangkan telinga kanan saat Split),
    /// atau kapsul melayang dengan sudut penuh.
    #[allow(clippy::too_many_arguments)]
    fn island_shape(
        &self,
        style: IslandStyle,
        x0: f32,
        x1: f32,
        h: f32,
        r: f32,
        split_left_active: bool,
        split_right_active: bool,
    ) -> Result<ID2D1PathGeometry> {
        let r = shape_corner_radius(style, h, r);
        if style == IslandStyle::Capsule {
            let w = (x1 - x0).max(0.0);
            let r = r.min(w / 2.0).max(0.0);
            return self.path(|s| {
                use D2D1_SWEEP_DIRECTION_CLOCKWISE as CW;
                // SAFETY: sink terbuka.
                unsafe {
                    s.BeginFigure(Vector2 { X: x0 + r, Y: 0.0 }, D2D1_FIGURE_BEGIN_FILLED);
                }
                Self::line(s, x1 - r, 0.0);
                Self::arc(s, x1, r, r, CW);
                Self::line(s, x1, h - r);
                Self::arc(s, x1 - r, h, r, CW);
                Self::line(s, x0 + r, h);
                Self::arc(s, x0, h - r, r, CW);
                Self::line(s, x0, r);
                Self::arc(s, x0 + r, 0.0, r, CW);
                // SAFETY: sink terbuka.
                unsafe { s.EndFigure(D2D1_FIGURE_END_CLOSED) };
            });
        }
        let total_h = h + notch_top_inset(IslandStyle::Notch, h);
        let r = r.min(total_h / 2.0).max(0.0);
        let strip_top = MAC_TOP_STRIP_HEIGHT.min((total_h - r - 2.0).max(0.0));
        let ear = EAR.min((total_h - strip_top - r).max(0.0));
        self.path(|s| {
            use D2D1_SWEEP_DIRECTION_CLOCKWISE as CW;
            use D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE as CCW;
            // SAFETY: sink terbuka.
            unsafe {
                s.BeginFigure(
                    Vector2 {
                        X: if split_left_active { x0 } else { x0 - ear },
                        Y: 0.0,
                    },
                    D2D1_FIGURE_BEGIN_FILLED,
                )
            };
            if split_right_active {
                Self::line(s, x1, 0.0);
            } else {
                Self::line(s, x1 + ear, 0.0);
                Self::line(s, x1 + ear, strip_top);
                Self::arc(s, x1, strip_top + ear, ear, CCW);
            }
            Self::line(s, x1, total_h - r);
            Self::arc(s, x1 - r, total_h, r, CW);
            Self::line(s, x0 + r, total_h);
            Self::arc(s, x0, total_h - r, r, CW);
            if split_left_active {
                Self::line(s, x0, 0.0);
            } else {
                Self::line(s, x0, strip_top + ear);
                Self::arc(s, x0 - ear, strip_top, ear, CCW);
                Self::line(s, x0 - ear, 0.0);
            }
            // SAFETY: sink terbuka.
            unsafe { s.EndFigure(D2D1_FIGURE_END_CLOSED) };
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn island_rim(
        &self,
        style: IslandStyle,
        x0: f32,
        x1: f32,
        h: f32,
        r: f32,
        split_left_active: bool,
        split_right_active: bool,
    ) -> Result<Option<ID2D1PathGeometry>> {
        if style == IslandStyle::Capsule {
            return Ok(None);
        }
        let r = shape_corner_radius(style, h, r);
        let total_h = h + notch_top_inset(IslandStyle::Notch, h);
        let r = r.min(total_h / 2.0).max(0.0);
        let strip_top = MAC_TOP_STRIP_HEIGHT.min((total_h - r - 2.0).max(0.0));
        let ear = EAR.min((total_h - strip_top - r).max(0.0));
        self.path(|s| {
            use D2D1_SWEEP_DIRECTION_CLOCKWISE as CW;
            use D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE as CCW;
            // SAFETY: sink terbuka.
            unsafe {
                s.BeginFigure(
                    Vector2 {
                        X: if split_right_active { x1 } else { x1 + ear },
                        Y: strip_top,
                    },
                    D2D1_FIGURE_BEGIN_HOLLOW,
                );
            }
            if !split_right_active {
                Self::arc(s, x1, strip_top + ear, ear, CCW);
            }
            Self::line(s, x1, total_h - r);
            Self::arc(s, x1 - r, total_h, r, CW);
            Self::line(s, x0 + r, total_h);
            Self::arc(s, x0, total_h - r, r, CW);
            if !split_left_active {
                Self::line(s, x0, strip_top + ear);
                Self::arc(s, x0 - ear, strip_top, ear, CCW);
            } else {
                Self::line(s, x0, strip_top);
            }
            // SAFETY: sink terbuka.
            unsafe { s.EndFigure(D2D1_FIGURE_END_OPEN) };
        })
        .map(Some)
    }

    fn stroke_round(
        &self,
        [l, t, r, b]: [f32; 4],
        radius: f32,
        hex: u32,
        a: f32,
        width: f32,
    ) -> Result<()> {
        let br = self.brush(hex, a)?;
        // SAFETY: menggambar di dalam BeginDraw/EndDraw.
        unsafe {
            self.dc.DrawRoundedRectangle(
                &D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: l,
                        top: t,
                        right: r,
                        bottom: b,
                    },
                    radiusX: radius,
                    radiusY: radius,
                },
                &br,
                width,
                None,
            );
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn ring_progress(
        &self,
        cx: f32,
        cy: f32,
        r: f32,
        width: f32,
        frac: f32,
        hex: u32,
        alpha: f32,
        track_alpha: f32,
    ) -> Result<()> {
        let stroke = self.stroke()?;
        let bg = self.brush(WHITE, track_alpha)?;
        let fg = self.brush(hex, alpha)?;
        // SAFETY: menggambar di dalam BeginDraw/EndDraw.
        unsafe {
            self.dc.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: cx, Y: cy },
                    radiusX: r,
                    radiusY: r,
                },
                &bg,
                width,
                &stroke,
            );
        }
        let frac = frac.clamp(0.0, 1.0);
        if frac <= 0.001 {
            return Ok(());
        }
        if frac >= 0.999 {
            // SAFETY: cincin penuh 100%.
            unsafe {
                self.dc.DrawEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 { X: cx, Y: cy },
                        radiusX: r,
                        radiusY: r,
                    },
                    &fg,
                    width,
                    &stroke,
                );
            }
            return Ok(());
        }
        let ang = frac * std::f32::consts::TAU;
        let end = Vector2 {
            X: cx + r * ang.sin(),
            Y: cy - r * ang.cos(),
        };
        let arc = self.path(|s| {
            // SAFETY: sink terbuka dengan HOLLOW untuk stroke terbuka yang mulus.
            unsafe {
                s.BeginFigure(Vector2 { X: cx, Y: cy - r }, D2D1_FIGURE_BEGIN_HOLLOW);
                s.AddArc(&D2D1_ARC_SEGMENT {
                    point: end,
                    size: D2D_SIZE_F {
                        width: r,
                        height: r,
                    },
                    rotationAngle: 0.0,
                    sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                    arcSize: if frac > 0.5 {
                        D2D1_ARC_SIZE_LARGE
                    } else {
                        D2D1_ARC_SIZE_SMALL
                    },
                });
                s.EndFigure(D2D1_FIGURE_END_OPEN);
            }
        })?;
        // SAFETY: menggambar busur progres halus.
        unsafe { self.dc.DrawGeometry(&arc, &fg, width, &stroke) };
        Ok(())
    }

    fn icon_mic(&self, cx: f32, cy: f32, s: f32, hex: u32, alpha: f32, muted: bool) -> Result<()> {
        self.fill_round(
            [cx - 2.3 * s, cy - 6.0 * s, cx + 2.3 * s, cy + 1.4 * s],
            2.3 * s,
            hex,
            alpha,
        )?;
        let stroke = self.stroke()?;
        let br = self.brush(hex, alpha)?;
        let cradle = self.path(|sink| {
            // SAFETY: sink terbuka untuk cradle & stem mikrofon.
            unsafe {
                sink.BeginFigure(
                    Vector2 {
                        X: cx - 4.5 * s,
                        Y: cy - 1.2 * s,
                    },
                    D2D1_FIGURE_BEGIN_HOLLOW,
                );
                sink.AddArc(&D2D1_ARC_SEGMENT {
                    point: Vector2 {
                        X: cx + 4.5 * s,
                        Y: cy - 1.2 * s,
                    },
                    size: D2D_SIZE_F {
                        width: 4.5 * s,
                        height: 4.5 * s,
                    },
                    rotationAngle: 0.0,
                    sweepDirection: D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE,
                    arcSize: D2D1_ARC_SIZE_SMALL,
                });
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                sink.BeginFigure(
                    Vector2 {
                        X: cx,
                        Y: cy + 3.4 * s,
                    },
                    D2D1_FIGURE_BEGIN_HOLLOW,
                );
                Self::line(sink, cx, cy + 5.8 * s);
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                sink.BeginFigure(
                    Vector2 {
                        X: cx - 2.6 * s,
                        Y: cy + 5.8 * s,
                    },
                    D2D1_FIGURE_BEGIN_HOLLOW,
                );
                Self::line(sink, cx + 2.6 * s, cy + 5.8 * s);
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
            }
        })?;
        // SAFETY: menggambar di dalam BeginDraw/EndDraw.
        unsafe {
            self.dc
                .DrawGeometry(&cradle, &br, (1.5 * s).max(1.2), &stroke)
        };
        if muted {
            let slash = self.brush(APPLE_RED, alpha)?;
            // SAFETY: garis silang mute di atas ikon mic.
            unsafe {
                self.dc.DrawLine(
                    Vector2 {
                        X: cx - 5.2 * s,
                        Y: cy - 5.2 * s,
                    },
                    Vector2 {
                        X: cx + 5.2 * s,
                        Y: cy + 5.2 * s,
                    },
                    &slash,
                    (1.7 * s).max(1.3),
                    &stroke,
                );
            }
        }
        Ok(())
    }

    fn icon_cam(&self, cx: f32, cy: f32, s: f32, hex: u32, alpha: f32) -> Result<()> {
        self.fill_round(
            [cx - 5.8 * s, cy - 3.8 * s, cx + 1.8 * s, cy + 3.8 * s],
            1.8 * s,
            hex,
            alpha,
        )?;
        let br = self.brush(hex, alpha)?;
        let lens = self.path(|sink| {
            // SAFETY: lensa trapezoid FaceTime.
            unsafe {
                sink.BeginFigure(
                    Vector2 {
                        X: cx + 2.5 * s,
                        Y: cy - 1.5 * s,
                    },
                    D2D1_FIGURE_BEGIN_FILLED,
                );
                Self::line(sink, cx + 5.8 * s, cy - 3.4 * s);
                Self::line(sink, cx + 5.8 * s, cy + 3.4 * s);
                Self::line(sink, cx + 2.5 * s, cy + 1.5 * s);
                sink.EndFigure(D2D1_FIGURE_END_CLOSED);
            }
        })?;
        // SAFETY: mengisi lensa kamera.
        unsafe { self.dc.FillGeometry(&lens, &br, None) };
        Ok(())
    }

    fn icon_shelf(&self, cx: f32, cy: f32, s: f32, hex: u32, alpha: f32) -> Result<()> {
        let br = self.brush(hex, alpha)?;
        let stroke = self.stroke()?;
        let tray = self.path(|sink| {
            // SAFETY: ikon baki Rak Drop bergaya Apple.
            unsafe {
                sink.BeginFigure(
                    Vector2 {
                        X: cx - 5.5 * s,
                        Y: cy - 1.5 * s,
                    },
                    D2D1_FIGURE_BEGIN_HOLLOW,
                );
                Self::line(sink, cx - 5.5 * s, cy + 4.5 * s);
                Self::line(sink, cx + 5.5 * s, cy + 4.5 * s);
                Self::line(sink, cx + 5.5 * s, cy - 1.5 * s);
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                sink.BeginFigure(
                    Vector2 {
                        X: cx,
                        Y: cy - 5.5 * s,
                    },
                    D2D1_FIGURE_BEGIN_HOLLOW,
                );
                Self::line(sink, cx, cy + 1.2 * s);
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                sink.BeginFigure(
                    Vector2 {
                        X: cx - 2.6 * s,
                        Y: cy - 1.2 * s,
                    },
                    D2D1_FIGURE_BEGIN_HOLLOW,
                );
                Self::line(sink, cx, cy + 1.4 * s);
                Self::line(sink, cx + 2.6 * s, cy - 1.2 * s);
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
            }
        })?;
        // SAFETY: menggambar di dalam BeginDraw/EndDraw.
        unsafe {
            self.dc
                .DrawGeometry(&tray, &br, (1.6 * s).max(1.2), &stroke)
        };
        Ok(())
    }

    fn icon_gear(&self, cx: f32, cy: f32, r: f32, hex: u32, alpha: f32) -> Result<()> {
        let br = self.brush(hex, alpha)?;
        let stroke = self.stroke()?;
        // SAFETY: lingkaran roda gigi & 8 gigi radial.
        unsafe {
            self.dc.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: cx, Y: cy },
                    radiusX: r * 0.56,
                    radiusY: r * 0.56,
                },
                &br,
                1.6,
                &stroke,
            );
            for i in 0..8 {
                let ang = (i as f32) * std::f32::consts::FRAC_PI_4;
                let (c, s) = (ang.cos(), ang.sin());
                self.dc.DrawLine(
                    Vector2 {
                        X: cx + c * r * 0.65,
                        Y: cy + s * r * 0.65,
                    },
                    Vector2 {
                        X: cx + c * r,
                        Y: cy + s * r,
                    },
                    &br,
                    1.8,
                    &stroke,
                );
            }
        }
        Ok(())
    }

    fn icon_close_x(&self, cx: f32, cy: f32, r: f32, hex: u32, alpha: f32) -> Result<()> {
        let br = self.brush(hex, alpha)?;
        let stroke = self.stroke()?;
        // SAFETY: tanda silang simetris.
        unsafe {
            self.dc.DrawLine(
                Vector2 {
                    X: cx - r,
                    Y: cy - r,
                },
                Vector2 {
                    X: cx + r,
                    Y: cy + r,
                },
                &br,
                1.5,
                &stroke,
            );
            self.dc.DrawLine(
                Vector2 {
                    X: cx + r,
                    Y: cy - r,
                },
                Vector2 {
                    X: cx - r,
                    Y: cy + r,
                },
                &br,
                1.5,
                &stroke,
            );
        }
        Ok(())
    }

    fn icon_lyrics(&self, cx: f32, cy: f32, hex: u32, alpha: f32) -> Result<()> {
        let br = self.brush(hex, alpha)?;
        let stroke = self.stroke()?;
        let bubble = self.path(|s| {
            // SAFETY: gelembung lirik + dua garis teks gaya Apple.
            unsafe {
                s.BeginFigure(
                    Vector2 {
                        X: cx - 6.0,
                        Y: cy - 5.2,
                    },
                    D2D1_FIGURE_BEGIN_HOLLOW,
                );
                Self::line(s, cx + 6.0, cy - 5.2);
                Self::line(s, cx + 6.0, cy + 3.0);
                Self::line(s, cx - 2.2, cy + 3.0);
                Self::line(s, cx - 5.6, cy + 6.0);
                Self::line(s, cx - 5.6, cy + 3.0);
                Self::line(s, cx - 6.0, cy + 3.0);
                s.EndFigure(D2D1_FIGURE_END_CLOSED);
            }
        })?;
        // SAFETY: menggambar ikon lirik di dalam BeginDraw/EndDraw.
        unsafe {
            self.dc.DrawGeometry(&bubble, &br, 1.5, &stroke);
            self.dc.DrawLine(
                Vector2 {
                    X: cx - 3.2,
                    Y: cy - 2.0,
                },
                Vector2 {
                    X: cx + 3.2,
                    Y: cy - 2.0,
                },
                &br,
                1.5,
                &stroke,
            );
            self.dc.DrawLine(
                Vector2 {
                    X: cx - 3.2,
                    Y: cy + 0.6,
                },
                Vector2 {
                    X: cx + 1.2,
                    Y: cy + 0.6,
                },
                &br,
                1.5,
                &stroke,
            );
        }
        Ok(())
    }

    fn icon_wave_static(&self, cx: f32, cy: f32, hex: u32, alpha: f32) -> Result<()> {
        let heights = [2.2_f32, 5.4, 3.8, 6.8];
        for (i, hh) in heights.iter().enumerate() {
            let bx = cx - 5.4 + i as f32 * 3.6;
            self.fill_round([bx - 1.0, cy - hh, bx + 1.0, cy + hh], 1.0, hex, alpha)?;
        }
        Ok(())
    }

    fn icon_waveform(&self, cx: f32, cy: f32, hex: u32, playing: bool, t: f32) -> Result<()> {
        let periods = [0.68, 0.52, 0.60, 0.74];
        let delays = [0.0, 0.22, 0.48, 0.14];
        let idle_hh = [2.4_f32, 4.8, 3.4, 4.8];
        for i in 0..4 {
            let bx = cx - 5.4 + i as f32 * 3.6;
            let hh = if playing {
                (6.5 * (0.28 + 0.72 * wave(t, periods[i], delays[i]))).max(1.8)
            } else {
                idle_hh[i]
            };
            self.fill_round(
                [bx - 1.0, cy - hh, bx + 1.0, cy + hh],
                1.0,
                if playing { hex } else { WHITE },
                if playing { 0.96 } else { 0.45 },
            )?;
        }
        Ok(())
    }

    fn icon_waveform_5(&self, cx: f32, cy: f32, hex: u32, playing: bool, t: f32) -> Result<()> {
        let periods = [0.66, 0.52, 0.60, 0.72, 0.56];
        let delays = [0.0, 0.22, 0.45, 0.14, 0.34];
        let idle_hh = [2.6_f32, 5.2, 3.6, 5.2, 2.6];
        for i in 0..5 {
            let bx = cx - 6.4 + i as f32 * 3.2;
            let hh = if playing {
                (7.2 * (0.28 + 0.72 * wave(t, periods[i], delays[i]))).max(2.0)
            } else {
                idle_hh[i]
            };
            self.fill_round(
                [bx - 1.0, cy - hh, bx + 1.0, cy + hh],
                1.0,
                if playing { hex } else { WHITE },
                if playing { 0.96 } else { 0.40 },
            )?;
        }
        Ok(())
    }

    /// Gogo (mata kapsul Cobalt) berpusat di (cx, cy); `size` 24 = mata 6 × 10 DIP.
    fn mascot(&self, pose: &Pose, cx: f32, cy: f32, size: f32, alpha: f32) -> Result<()> {
        let (ox, oy) = mascot::CENTER;
        let k = size / mascot::CANVAS;
        // SAFETY: transform device context dipulihkan sebelum fungsi selesai.
        let base = unsafe {
            let mut m = Matrix3x2::default();
            self.dc.GetTransform(&mut m);
            m
        };
        let local = Matrix3x2::translation(-ox, -oy)
            * Matrix3x2::rotation(pose.tilt)
            * Matrix3x2::translation(0.0, -pose.hop)
            * Matrix3x2::scale(k, k)
            * Matrix3x2::translation(cx, cy)
            * base;
        // SAFETY: menggambar di dalam BeginDraw/EndDraw.
        unsafe { self.dc.SetTransform(&local) };
        let drawn = self.mascot_shapes(pose, alpha);
        // SAFETY: kembalikan transform semula apa pun hasilnya.
        unsafe { self.dc.SetTransform(&base) };
        drawn
    }

    /// Gogo versi pulau: sepasang mata kapsul Cobalt. Satuan desain `u` = 1 DIP saat `size` 24,
    /// jadi mata 6 × 10 DIP di pulau Siap. Ekspresi diambil dari pose yang sama dengan maskot penuh.
    fn mascot_shapes(&self, pose: &Pose, alpha: f32) -> Result<()> {
        let pt = |x: f32, y: f32| Vector2 { X: x, Y: y };
        let u = mascot::CANVAS / 24.0;
        let (cx, cy) = mascot::CENTER;
        let (gx, gy) = (pose.ex * 0.32 * u, pose.ey * 0.28 * u);
        let stroke = self.stroke()?;
        let mix = pose.mix.clamp(0.0, 1.0);
        let oops = pose.sweat.clamp(0.0, 1.0);
        // Bobot tiap bentuk mata (crossfade dari bentuk lama ke baru), dikurangi bobot mata "maaf".
        let weight = |kind: Eyes| -> f32 {
            let w = match pose.eyes_from {
                Some(old) if old != pose.eyes => {
                    if kind == pose.eyes {
                        mix
                    } else if kind == old {
                        1.0 - mix
                    } else {
                        0.0
                    }
                }
                _ => f32::from(u8::from(kind == pose.eyes)),
            };
            w * (1.0 - oops)
        };
        let capsule = |x: f32, a: f32| -> Result<()> {
            if a <= 0.01 {
                return Ok(());
            }
            // Ukuran mata untuk satu jenis mulut; saat mulut berganti, ukurannya ikut
            // di-crossfade supaya mata tidak meloncat (mis. Dengar -> Mikir).
            let dims = |mouth: Mouth| -> (f32, f32) {
                let listen = mouth == Mouth::O;
                let w = if listen { 6.4 } else { 6.0 } * u;
                let mut h = 10.0 * u * (1.0 - pose.blink).max(0.0);
                if listen {
                    h += pose.open * 2.4 * u;
                }
                if mouth == Mouth::Flat {
                    h *= 0.7;
                }
                (w, h)
            };
            let (w, h) = match pose.mouth_from {
                Some(old) if old != pose.mouth => {
                    let ((w0, h0), (w1, h1)) = (dims(old), dims(pose.mouth));
                    (w0 + (w1 - w0) * mix, h0 + (h1 - h0) * mix)
                }
                _ => dims(pose.mouth),
            };
            let h = h.max(2.2 * u);
            let r = w.min(h) / 2.0;
            let b = self.brush(mascot::COBALT_LIGHT, a * alpha)?;
            // SAFETY: menggambar di dalam BeginDraw/EndDraw.
            unsafe {
                self.dc.FillRoundedRectangle(
                    &D2D1_ROUNDED_RECT {
                        rect: D2D_RECT_F {
                            left: x + gx - w / 2.0,
                            top: cy + gy - h / 2.0,
                            right: x + gx + w / 2.0,
                            bottom: cy + gy + h / 2.0,
                        },
                        radiusX: r,
                        radiusY: r,
                    },
                    &b,
                )
            };
            Ok(())
        };
        // Mata melengkung (senang); naik-turun mengikuti suara saat bicara.
        let arc = |x: f32, a: f32| -> Result<()> {
            if a <= 0.01 {
                return Ok(());
            }
            let lift = if pose.mouth == Mouth::Talk {
                -pose.open * 1.4 * u
            } else {
                0.0
            };
            let (x, y) = (x + gx, cy + gy + u + lift);
            let g = self.path(|s| {
                // SAFETY: sink terbuka.
                unsafe {
                    s.BeginFigure(pt(x - 3.4 * u, y), D2D1_FIGURE_BEGIN_HOLLOW);
                    s.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                        point1: pt(x, y - 5.4 * u),
                        point2: pt(x + 3.4 * u, y),
                    });
                    s.EndFigure(D2D1_FIGURE_END_OPEN);
                }
            })?;
            let b = self.brush(mascot::COBALT_LIGHT, a * alpha)?;
            // SAFETY: menggambar di dalam BeginDraw/EndDraw.
            unsafe { self.dc.DrawGeometry(&g, &b, 2.6 * u, &stroke) };
            Ok(())
        };
        // Mata "maaf": kapsul pendek mendatar yang sedikit miring.
        let droop = |x: f32, side: f32, a: f32| -> Result<()> {
            if a <= 0.01 {
                return Ok(());
            }
            let (c, sn) = (
                16.0_f32.to_radians().cos(),
                (side * 16.0).to_radians().sin(),
            );
            let (dx, dy) = (1.9 * u * c, 1.9 * u * sn);
            let (x, y) = (x + gx, cy + gy + 2.2 * u);
            let b = self.brush(mascot::COBALT_LIGHT, a * alpha)?;
            // SAFETY: menggambar di dalam BeginDraw/EndDraw.
            unsafe {
                self.dc
                    .DrawLine(pt(x - dx, y - dy), pt(x + dx, y + dy), &b, 3.6 * u, &stroke)
            };
            Ok(())
        };

        let (lx, rx) = (cx - 6.6 * u, cx + 6.6 * u);
        let open = weight(Eyes::Open);
        let happy = weight(Eyes::Happy);
        let wink = weight(Eyes::Wink);
        capsule(lx, open + wink)?;
        capsule(rx, open)?;
        arc(lx, happy)?;
        arc(rx, happy + wink)?;
        droop(lx, -1.0, oops)?;
        droop(rx, 1.0, oops)?;
        Ok(())
    }

    fn stroke(&self) -> Result<ID2D1StrokeStyle> {
        // SAFETY: factory dari device context ini.
        unsafe {
            self.dc.GetFactory()?.CreateStrokeStyle(
                &D2D1_STROKE_STYLE_PROPERTIES {
                    startCap: D2D1_CAP_STYLE_ROUND,
                    endCap: D2D1_CAP_STYLE_ROUND,
                    dashCap: D2D1_CAP_STYLE_ROUND,
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 10.0,
                    dashStyle: D2D1_DASH_STYLE_SOLID,
                    dashOffset: 0.0,
                },
                None,
            )
        }
    }

    /// Mendengarkan (satu baris): maskot bereaksi terhadap mikrofon, lalu ucapanmu langsung
    /// tampil penuh (label "Mendengarkan…" hanya muncul selagi belum ada ucapan).
    fn compact(&self, scene: &mut Scene, x0: f32, width: f32, t: f32) -> Result<()> {
        let h = MINI_HEIGHT;
        let cy = h / 2.0;
        let _ = (cy, t);
        let tx = x0 + COMPACT_TEXT_X;
        let partial = scene.model.assistant.partial.trim();
        if partial.is_empty() {
            let label = &scene
                .text
                .status
                .get(
                    self.dw,
                    crate::i18n::text(scene.model.language, "island_listening"),
                    13.0,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    200.0,
                    false,
                )?
                .text;
            self.draw_text(label, tx, (h - label.h) / 2.0, WHITE, 0.6)?;
        } else {
            let heard = &scene
                .text
                .heard
                .get(
                    self.dw,
                    partial,
                    14.0,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    (width - 16.0 - COMPACT_TEXT_X).max(1.0),
                    false,
                )?
                .text;
            self.draw_text(heard, tx, (h - heard.h) / 2.0, WHITE, 1.0)?;
        }
        Ok(())
    }

    /// Kartu: memproses, bicara, atau menunggu jawaban (dengan hitung mundur). Ucapanmu
    /// satu baris kecil di kepala, jawaban Jarvis memakai seluruh lebar.
    fn card(
        &self,
        scene: &mut Scene,
        x0: f32,
        t: f32,
        clock_now: DateTime<Local>,
        battery: Option<BatteryInfo>,
        hover_btn: Option<HitAction>,
        hit: &mut PlayerHit,
    ) -> Result<f32> {
        let mut ignored = PlayerHit::default();
        let hdr_bottom = self.ext_header(
            &scene.model,
            x0,
            CARD_WIDTH,
            clock_now,
            battery,
            None,
            None,
            &mut ignored,
        )?;
        let a = &scene.model.assistant;
        let layouts = &mut scene.text;
        let x1 = x0 + CARD_WIDTH;
        let asking = a.state == AssistantState::Listening;
        let (pad, top) = (18.0, hdr_bottom + 4.0);
        let text_w = CARD_WIDTH - 2.0 * pad;
        let partial = a.partial.trim();

        // Kepala: logo digambar pemanggil; saat menunggu jawaban ada titik mikrofon.
        // Maskot (digambar terpisah, meluncur antar-mode) menempati kepala kartu.
        let lead = CARD_TEXT_LEAD;
        let countdown = match (asking, a.wait_secs) {
            (true, Some(secs)) if partial.is_empty() => Some(secs),
            _ => None,
        };
        if let Some(secs) = countdown {
            let key = format!("{}|{secs}", a.reply);
            if scene.wait_key != key {
                scene.wait_key = key;
                scene.wait_since = Instant::now();
            }
            let left = 1.0 - scene.wait_since.elapsed().as_secs_f32() / secs.max(1) as f32;
            self.ring(x1 - pad - 9.0, top + 12.0, left.clamp(0.0, 1.0))?;
        } else {
            scene.wait_key.clear();
        }
        let head_w = (text_w - lead - if countdown.is_some() { 30.0 } else { 0.0 }).max(1.0);
        if partial.is_empty() {
            if asking {
                let st = &layouts
                    .status
                    .get(
                        self.dw,
                        "Giliranmu",
                        12.5,
                        DWRITE_FONT_WEIGHT_NORMAL,
                        head_w,
                        false,
                    )?
                    .text;
                self.draw_text(st, x0 + pad + lead, top + (24.0 - st.h) / 2.0, WHITE, 0.55)?;
            }
        } else {
            let heard = &layouts
                .heard
                .get(
                    self.dw,
                    partial,
                    13.0,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    head_w,
                    false,
                )?
                .text;
            let alpha = if asking { 1.0 } else { 0.55 };
            self.draw_text(
                heard,
                x0 + pad + lead,
                top + (24.0 - heard.h) / 2.0,
                WHITE,
                alpha,
            )?;
        }

        let mut y = top + 24.0 + 8.0;
        if a.state == AssistantState::Thinking {
            for i in 0..3 {
                let alpha = 0.25 + 0.75 * wave(t, 1.2, i as f32 * 0.12);
                self.circle(
                    x0 + pad + 3.0 + i as f32 * 11.0,
                    y + 11.0,
                    2.5,
                    WHITE,
                    alpha * 0.62,
                )?;
            }
            y += 22.0;
        } else {
            let reply = layouts.reply.get(
                self.dw,
                &a.reply,
                16.5,
                DWRITE_FONT_WEIGHT_MEDIUM,
                text_w,
                true,
            )?;
            if a.state == AssistantState::Speaking {
                // Bagian yang belum diucapkan lebih redup.
                reply.dim_unspoken(self, a.reply_shown)?;
            }
            self.draw_text(&reply.text, x0 + pad, y, WHITE, 1.0)?;
            y += reply.text.h;
        }

        if let Some(action) = a
            .action
            .as_deref()
            .filter(|_| a.state == AssistantState::Speaking)
        {
            y += 10.0;
            let chip = &layouts
                .action
                .get(
                    self.dw,
                    action,
                    12.0,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    text_w - 14.0,
                    false,
                )?
                .text;
            self.circle(x0 + pad + 3.0, y + chip.h / 2.0, 2.5, COBALT, 1.0)?;
            self.draw_text(chip, x0 + pad + 14.0, y, WHITE, 0.7)?;
            y += chip.h;
        }
        if a.state != AssistantState::Listening && a.state != AssistantState::Thinking {
            if let Some(ca) = a.card_action.as_ref() {
                let lang = scene.model.language;
                let mut pills: Vec<(&str, HitAction, bool)> = Vec::new();
                match ca {
                    crate::assistant::CardAction::OpenMicPrivacy => pills.push((
                        crate::i18n::text(lang, "card_btn_mic_privacy"),
                        HitAction::CardMicPrivacy,
                        true,
                    )),
                    crate::assistant::CardAction::RetryVoice => pills.push((
                        crate::i18n::text(lang, "card_btn_try_again"),
                        HitAction::CardRetry,
                        true,
                    )),
                    crate::assistant::CardAction::Miss { .. } => {
                        pills.push((
                            crate::i18n::text(lang, "card_btn_make_command"),
                            HitAction::CardMakeCommand,
                            true,
                        ));
                        pills.push((
                            crate::i18n::text(lang, "card_btn_try_again"),
                            HitAction::CardRetry,
                            false,
                        ));
                    }
                }
                y += 12.0;
                let pill_h = 26.0;
                let mut px = x0 + pad;
                for (label, act, primary) in pills {
                    let bt = self.text(label, 11.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, text_w, false)?;
                    let pw = (bt.w + 24.0).clamp(76.0, text_w);
                    if px + pw > x1 - pad + 0.5 && px > x0 + pad {
                        px = x0 + pad;
                        y += pill_h + 8.0;
                    }
                    let rect = D2D_RECT_F {
                        left: px,
                        top: y,
                        right: px + pw,
                        bottom: y + pill_h,
                    };
                    let hovered = hover_btn == Some(act);
                    let (bg_hex, bg_alpha) = if primary {
                        (APPLE_BLUE, if hovered { 0.85 } else { 1.0 })
                    } else {
                        (WHITE, if hovered { 0.24 } else { 0.14 })
                    };
                    self.fill_round(
                        [rect.left, rect.top, rect.right, rect.bottom],
                        pill_h / 2.0,
                        bg_hex,
                        bg_alpha,
                    )?;
                    self.draw_text(
                        &bt,
                        (rect.left + rect.right - bt.w) / 2.0,
                        y + (pill_h - bt.h) / 2.0,
                        WHITE,
                        1.0,
                    )?;
                    hit.rects.push((rect, act));
                    px += pw + 8.0;
                }
                y += pill_h;
            }
        }
        Ok((y + 14.0).ceil())
    }

    fn ring(&self, cx: f32, cy: f32, left: f32) -> Result<()> {
        self.ring_progress(cx, cy, 8.0, 2.4, left, COBALT, 1.0, 0.14)
    }

    fn icon_bolt(&self, cx: f32, cy: f32, s: f32, hex: u32, alpha: f32) -> Result<()> {
        let bolt = self.path(|sink| {
            // SAFETY: sink terbuka.
            unsafe {
                sink.BeginFigure(
                    Vector2 {
                        X: cx + 0.14 * s,
                        Y: cy - 0.96 * s,
                    },
                    D2D1_FIGURE_BEGIN_FILLED,
                );
            }
            Self::line(sink, cx - 0.66 * s, cy + 0.10 * s);
            Self::line(sink, cx - 0.04 * s, cy + 0.10 * s);
            Self::line(sink, cx - 0.16 * s, cy + 0.96 * s);
            Self::line(sink, cx + 0.66 * s, cy - 0.10 * s);
            Self::line(sink, cx + 0.04 * s, cy - 0.10 * s);
            // SAFETY: sink terbuka.
            unsafe { sink.EndFigure(D2D1_FIGURE_END_CLOSED) };
        })?;
        let br = self.brush(hex, alpha)?;
        // SAFETY: mengisi ikon petir.
        unsafe { self.dc.FillGeometry(&bolt, &br, None) };
        Ok(())
    }

    fn icon_hourglass(&self, cx: f32, cy: f32, hex: u32, alpha: f32) -> Result<()> {
        let g = self.path(|s| {
            // SAFETY: sink terbuka (jam pasir Apple Timer).
            unsafe {
                s.BeginFigure(
                    Vector2 {
                        X: cx - 5.0,
                        Y: cy - 6.0,
                    },
                    D2D1_FIGURE_BEGIN_HOLLOW,
                );
                Self::line(s, cx + 5.0, cy - 6.0);
                s.EndFigure(D2D1_FIGURE_END_OPEN);
                s.BeginFigure(
                    Vector2 {
                        X: cx - 5.0,
                        Y: cy + 6.0,
                    },
                    D2D1_FIGURE_BEGIN_HOLLOW,
                );
                Self::line(s, cx + 5.0, cy + 6.0);
                s.EndFigure(D2D1_FIGURE_END_OPEN);
                s.BeginFigure(
                    Vector2 {
                        X: cx - 4.0,
                        Y: cy - 6.0,
                    },
                    D2D1_FIGURE_BEGIN_HOLLOW,
                );
                Self::line(s, cx + 4.0, cy + 6.0);
                s.EndFigure(D2D1_FIGURE_END_OPEN);
                s.BeginFigure(
                    Vector2 {
                        X: cx + 4.0,
                        Y: cy - 6.0,
                    },
                    D2D1_FIGURE_BEGIN_HOLLOW,
                );
                Self::line(s, cx - 4.0, cy + 6.0);
                s.EndFigure(D2D1_FIGURE_END_OPEN);
            }
        })?;
        let br = self.brush(hex, alpha)?;
        let st = self.stroke()?;
        // SAFETY: menggambar jam pasir.
        unsafe { self.dc.DrawGeometry(&g, &br, 1.7, &st) };
        Ok(())
    }

    fn icon_stopwatch(&self, cx: f32, cy: f32, hex: u32, alpha: f32) -> Result<()> {
        let br = self.brush(hex, alpha)?;
        let st = self.stroke()?;
        // SAFETY: lingkaran dial + tombol atas stopwatch.
        unsafe {
            self.dc.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: cx, Y: cy + 1.0 },
                    radiusX: 5.5,
                    radiusY: 5.5,
                },
                &br,
                1.6,
                &st,
            );
            let lines = self.path(|s| {
                s.BeginFigure(
                    Vector2 {
                        X: cx - 2.2,
                        Y: cy - 6.5,
                    },
                    D2D1_FIGURE_BEGIN_HOLLOW,
                );
                Self::line(s, cx + 2.2, cy - 6.5);
                s.EndFigure(D2D1_FIGURE_END_OPEN);
                s.BeginFigure(Vector2 { X: cx, Y: cy + 1.0 }, D2D1_FIGURE_BEGIN_HOLLOW);
                Self::line(s, cx, cy - 2.2);
                s.EndFigure(D2D1_FIGURE_END_OPEN);
            })?;
            self.dc.DrawGeometry(&lines, &br, 1.6, &st);
        }
        Ok(())
    }

    fn icon_play_pause(
        &self,
        cx: f32,
        cy: f32,
        paused: bool,
        size: f32,
        hex: u32,
        alpha: f32,
    ) -> Result<()> {
        let br = self.brush(hex, alpha)?;
        let g = self.path(|s| {
            // SAFETY: sink terbuka.
            unsafe {
                if paused {
                    s.BeginFigure(
                        Vector2 {
                            X: cx - 0.65 * size,
                            Y: cy - size,
                        },
                        D2D1_FIGURE_BEGIN_FILLED,
                    );
                    Self::line(s, cx + size, cy);
                    Self::line(s, cx - 0.65 * size, cy + size);
                    s.EndFigure(D2D1_FIGURE_END_CLOSED);
                } else {
                    let bar_w = 0.48 * size;
                    let gap = 0.28 * size;
                    for lx in [cx - gap - bar_w, cx + gap] {
                        s.BeginFigure(
                            Vector2 {
                                X: lx,
                                Y: cy - 0.85 * size,
                            },
                            D2D1_FIGURE_BEGIN_FILLED,
                        );
                        Self::line(s, lx + bar_w, cy - 0.85 * size);
                        Self::line(s, lx + bar_w, cy + 0.85 * size);
                        Self::line(s, lx, cy + 0.85 * size);
                        s.EndFigure(D2D1_FIGURE_END_CLOSED);
                    }
                }
            }
        })?;
        // SAFETY: menggambar ikon play/pause.
        unsafe { self.dc.FillGeometry(&g, &br, None) };
        Ok(())
    }

    fn icon_next_track(&self, cx: f32, cy: f32, hex: u32, alpha: f32) -> Result<()> {
        let br = self.brush(hex, alpha)?;
        let g = self.path(|s| {
            // SAFETY: sink terbuka.
            unsafe {
                s.BeginFigure(
                    Vector2 {
                        X: cx - 5.0,
                        Y: cy - 5.0,
                    },
                    D2D1_FIGURE_BEGIN_FILLED,
                );
                Self::line(s, cx + 2.5, cy);
                Self::line(s, cx - 5.0, cy + 5.0);
                s.EndFigure(D2D1_FIGURE_END_CLOSED);
                s.BeginFigure(
                    Vector2 {
                        X: cx + 3.2,
                        Y: cy - 4.8,
                    },
                    D2D1_FIGURE_BEGIN_FILLED,
                );
                Self::line(s, cx + 5.0, cy - 4.8);
                Self::line(s, cx + 5.0, cy + 4.8);
                Self::line(s, cx + 3.2, cy + 4.8);
                s.EndFigure(D2D1_FIGURE_END_CLOSED);
            }
        })?;
        // SAFETY: menggambar ikon lewati fase.
        unsafe { self.dc.FillGeometry(&g, &br, None) };
        Ok(())
    }

    fn draw_polyline(
        &self,
        pts: &[(f32, f32)],
        hex: u32,
        alpha: f32,
        width: f32,
        closed: bool,
    ) -> Result<()> {
        let Some((&(x0, y0), rest)) = pts.split_first() else {
            return Ok(());
        };
        let g = self.path(|s| {
            // SAFETY: sink terbuka dengan koordinat garis valid.
            unsafe {
                s.BeginFigure(Vector2 { X: x0, Y: y0 }, D2D1_FIGURE_BEGIN_HOLLOW);
                for &(x, y) in rest {
                    Self::line(s, x, y);
                }
                s.EndFigure(if closed {
                    D2D1_FIGURE_END_CLOSED
                } else {
                    D2D1_FIGURE_END_OPEN
                });
            }
        })?;
        let br = self.brush(hex, alpha)?;
        let st = self.stroke()?;
        // SAFETY: menggambar di dalam BeginDraw/EndDraw.
        unsafe { self.dc.DrawGeometry(&g, &br, width, &st) };
        Ok(())
    }

    fn draw_system_notify_icon(&self, cx: f32, cy: f32, kind: SystemNotifyIcon) -> Result<()> {
        let st = self.stroke()?;
        match kind {
            SystemNotifyIcon::Usb => {
                self.draw_polyline(
                    &[(cx, cy + 5.5), (cx, cy - 5.2)],
                    APPLE_BLUE,
                    0.95,
                    1.6,
                    false,
                )?;
                self.draw_polyline(
                    &[(cx, cy + 2.2), (cx - 4.4, cy - 0.5), (cx - 4.4, cy - 3.2)],
                    APPLE_BLUE,
                    0.95,
                    1.5,
                    false,
                )?;
                self.draw_polyline(
                    &[(cx, cy + 0.5), (cx + 4.4, cy - 2.1), (cx + 4.4, cy - 4.3)],
                    APPLE_BLUE,
                    0.95,
                    1.5,
                    false,
                )?;
                self.circle(cx, cy + 5.9, 1.8, APPLE_BLUE, 0.95)?;
                self.circle(cx - 4.4, cy - 3.7, 1.5, APPLE_BLUE, 0.95)?;
                self.fill_round(
                    [cx + 3.1, cy - 6.0, cx + 5.7, cy - 3.4],
                    0.5,
                    APPLE_BLUE,
                    0.95,
                )?;
                let tip = self.path(|s| {
                    // SAFETY: segitiga ujung panah USB.
                    unsafe {
                        s.BeginFigure(Vector2 { X: cx, Y: cy - 8.2 }, D2D1_FIGURE_BEGIN_FILLED);
                        Self::line(s, cx - 2.3, cy - 4.7);
                        Self::line(s, cx + 2.3, cy - 4.7);
                        s.EndFigure(D2D1_FIGURE_END_CLOSED);
                    }
                })?;
                let br = self.brush(APPLE_BLUE, 0.95)?;
                // SAFETY: mengisi ujung panah USB.
                unsafe { self.dc.FillGeometry(&tip, &br, None) };
            }
            SystemNotifyIcon::Headset { connected } => {
                let hex = if connected { APPLE_GREEN } else { APPLE_BLUE };
                let arch = self.path(|s| {
                    // SAFETY: lengkung bando headset di sisi atas.
                    unsafe {
                        s.BeginFigure(
                            Vector2 {
                                X: cx - 5.8,
                                Y: cy + 0.6,
                            },
                            D2D1_FIGURE_BEGIN_HOLLOW,
                        );
                        s.AddArc(&D2D1_ARC_SEGMENT {
                            point: Vector2 {
                                X: cx + 5.8,
                                Y: cy + 0.6,
                            },
                            size: D2D_SIZE_F {
                                width: 5.8,
                                height: 6.2,
                            },
                            rotationAngle: 0.0,
                            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                            arcSize: D2D1_ARC_SIZE_SMALL,
                        });
                        s.EndFigure(D2D1_FIGURE_END_OPEN);
                    }
                })?;
                let br = self.brush(hex, 0.95)?;
                // SAFETY: menggambar bando headset.
                unsafe { self.dc.DrawGeometry(&arch, &br, 1.7, &st) };
                self.fill_round([cx - 7.4, cy - 0.2, cx - 4.2, cy + 5.8], 1.5, hex, 0.95)?;
                self.fill_round([cx + 4.2, cy - 0.2, cx + 7.4, cy + 5.8], 1.5, hex, 0.95)?;
            }
            SystemNotifyIcon::Bluetooth => {
                self.draw_polyline(
                    &[
                        (cx - 3.8, cy - 3.4),
                        (cx + 3.8, cy + 3.4),
                        (cx, cy + 7.0),
                        (cx, cy - 7.0),
                        (cx + 3.8, cy - 3.4),
                        (cx - 3.8, cy + 3.4),
                    ],
                    APPLE_BLUE,
                    0.95,
                    1.6,
                    false,
                )?;
            }
            SystemNotifyIcon::Battery { level } => {
                let hex = match level {
                    BatteryNotice::Low => APPLE_RED,
                    BatteryNotice::Full => APPLE_GREEN,
                    BatteryNotice::Normal => APPLE_AMBER,
                };
                self.stroke_round(
                    [cx - 8.2, cy - 4.5, cx + 6.0, cy + 4.5],
                    2.2,
                    hex,
                    0.92,
                    1.5,
                )?;
                self.fill_round([cx + 6.6, cy - 1.9, cx + 8.4, cy + 1.9], 0.8, hex, 0.92)?;
                let bar_r = match level {
                    BatteryNotice::Low => cx - 3.2,
                    BatteryNotice::Normal => cx + 0.4,
                    BatteryNotice::Full => cx + 4.2,
                };
                self.fill_round([cx - 6.3, cy - 2.6, bar_r, cy + 2.6], 1.0, hex, 0.95)?;
            }
            SystemNotifyIcon::Audio => {
                self.icon_speaker(cx - 7.5, cy, 80, false, 0.95)?;
            }
            SystemNotifyIcon::Wifi => {
                let oy = cy + 5.2;
                self.circle(cx, oy, 1.5, APPLE_BLUE, 0.95)?;
                let c = std::f32::consts::FRAC_PI_4.cos();
                let br = self.brush(APPLE_BLUE, 0.95)?;
                for r in [4.5f32, 8.2] {
                    let arc = self.path(|s| {
                        // SAFETY: lengkung sinyal Wi-Fi simetris.
                        unsafe {
                            s.BeginFigure(
                                Vector2 {
                                    X: cx - r * c,
                                    Y: oy - r * c,
                                },
                                D2D1_FIGURE_BEGIN_HOLLOW,
                            );
                            s.AddArc(&D2D1_ARC_SEGMENT {
                                point: Vector2 {
                                    X: cx + r * c,
                                    Y: oy - r * c,
                                },
                                size: D2D_SIZE_F {
                                    width: r,
                                    height: r,
                                },
                                rotationAngle: 0.0,
                                sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                                arcSize: D2D1_ARC_SIZE_SMALL,
                            });
                            s.EndFigure(D2D1_FIGURE_END_OPEN);
                        }
                    })?;
                    // SAFETY: menggambar busur Wi-Fi.
                    unsafe { self.dc.DrawGeometry(&arc, &br, 1.6, &st) };
                }
            }
            SystemNotifyIcon::Storage => {
                self.stroke_round(
                    [cx - 7.6, cy - 4.8, cx + 7.6, cy + 4.8],
                    2.3,
                    APPLE_AMBER,
                    0.92,
                    1.5,
                )?;
                self.fill_round(
                    [cx - 5.0, cy - 0.8, cx + 1.5, cy + 0.8],
                    0.8,
                    APPLE_AMBER,
                    0.78,
                )?;
                self.circle(cx + 4.4, cy, 1.3, APPLE_AMBER, 0.95)?;
            }
            SystemNotifyIcon::Security => {
                self.draw_polyline(
                    &[
                        (cx, cy - 7.2),
                        (cx + 6.2, cy - 4.8),
                        (cx + 5.8, cy + 1.2),
                        (cx, cy + 7.2),
                        (cx - 5.8, cy + 1.2),
                        (cx - 6.2, cy - 4.8),
                    ],
                    APPLE_BLUE,
                    0.95,
                    1.6,
                    true,
                )?;
                self.draw_polyline(
                    &[
                        (cx - 2.6, cy + 0.2),
                        (cx - 0.6, cy + 2.4),
                        (cx + 3.0, cy - 2.2),
                    ],
                    APPLE_GREEN,
                    0.95,
                    1.6,
                    false,
                )?;
            }
            SystemNotifyIcon::Display => {
                self.stroke_round(
                    [cx - 7.6, cy - 5.6, cx + 7.6, cy + 3.2],
                    1.8,
                    APPLE_BLUE,
                    0.92,
                    1.5,
                )?;
                self.draw_polyline(
                    &[(cx, cy + 3.4), (cx, cy + 5.8)],
                    APPLE_BLUE,
                    0.92,
                    1.5,
                    false,
                )?;
                self.draw_polyline(
                    &[(cx - 4.0, cy + 5.8), (cx + 4.0, cy + 5.8)],
                    APPLE_BLUE,
                    0.92,
                    1.5,
                    false,
                )?;
            }
            SystemNotifyIcon::Camera => {
                self.icon_cam(cx, cy, 1.35, APPLE_GREEN, 0.95)?;
            }
            SystemNotifyIcon::Update => {
                self.draw_polyline(
                    &[(cx, cy - 6.4), (cx, cy + 2.0)],
                    APPLE_BLUE,
                    0.95,
                    1.6,
                    false,
                )?;
                self.draw_polyline(
                    &[(cx - 3.6, cy - 1.2), (cx, cy + 2.4), (cx + 3.6, cy - 1.2)],
                    APPLE_BLUE,
                    0.95,
                    1.6,
                    false,
                )?;
                self.draw_polyline(
                    &[(cx - 6.0, cy + 5.6), (cx + 6.0, cy + 5.6)],
                    APPLE_BLUE,
                    0.95,
                    1.6,
                    false,
                )?;
            }
            SystemNotifyIcon::Share => {
                self.draw_polyline(
                    &[(cx, cy + 2.6), (cx, cy - 6.4)],
                    APPLE_BLUE,
                    0.95,
                    1.6,
                    false,
                )?;
                self.draw_polyline(
                    &[(cx - 3.4, cy - 3.0), (cx, cy - 6.4), (cx + 3.4, cy - 3.0)],
                    APPLE_BLUE,
                    0.95,
                    1.6,
                    false,
                )?;
                self.draw_polyline(
                    &[
                        (cx - 6.0, cy + 1.0),
                        (cx - 6.0, cy + 5.8),
                        (cx + 6.0, cy + 5.8),
                        (cx + 6.0, cy + 1.0),
                    ],
                    APPLE_BLUE,
                    0.95,
                    1.6,
                    false,
                )?;
            }
            SystemNotifyIcon::WindowsGeneric => {
                let panes = [
                    [cx - 6.3, cy - 6.3, cx - 0.7, cy - 0.7],
                    [cx + 0.7, cy - 6.3, cx + 6.3, cy - 0.7],
                    [cx - 6.3, cy + 0.7, cx - 0.7, cy + 6.3],
                    [cx + 0.7, cy + 0.7, cx + 6.3, cy + 6.3],
                ];
                for rect in panes {
                    self.fill_round(rect, 1.2, APPLE_BLUE, 0.90)?;
                }
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn pomo_gogo(
        &self,
        cx: f32,
        cy: f32,
        phase: PomodoroPhase,
        paused: bool,
        poked: bool,
        compact: bool,
        anim_t: Option<f32>,
    ) -> Result<()> {
        let s = if compact { 0.82 } else { 1.0 };
        let st = self.stroke()?;
        if poked {
            let br = self.brush(mascot::COBALT_LIGHT, 1.0)?;
            let arcs = self.path(|sink| {
                // SAFETY: mata melengkung bahagia saat Gogo disentuh.
                unsafe {
                    for ex in [cx - 4.5 * s, cx + 4.5 * s] {
                        sink.BeginFigure(
                            Vector2 {
                                X: ex - 2.6 * s,
                                Y: cy + 1.2 * s,
                            },
                            D2D1_FIGURE_BEGIN_HOLLOW,
                        );
                        sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                            point1: Vector2 {
                                X: ex,
                                Y: cy - 3.6 * s,
                            },
                            point2: Vector2 {
                                X: ex + 2.6 * s,
                                Y: cy + 1.2 * s,
                            },
                        });
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    }
                }
            })?;
            // SAFETY: menggambar mata Gogo.
            unsafe { self.dc.DrawGeometry(&arcs, &br, 2.1 * s, &st) };
            return Ok(());
        }
        if phase == PomodoroPhase::Focus {
            let sway = anim_t.map_or(0.0, |t| (t * 2.8).sin() * 0.9 * s);
            let band_br = self.brush(APPLE_RED, 0.96)?;
            let band = self.path(|sink| {
                // SAFETY: ikat kepala fokus merah (#FF453A) + simpul kanan.
                unsafe {
                    sink.BeginFigure(
                        Vector2 {
                            X: cx - 8.2 * s,
                            Y: cy - 4.8 * s,
                        },
                        D2D1_FIGURE_BEGIN_HOLLOW,
                    );
                    sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                        point1: Vector2 {
                            X: cx,
                            Y: cy - 6.8 * s,
                        },
                        point2: Vector2 {
                            X: cx + 7.6 * s,
                            Y: cy - 4.8 * s,
                        },
                    });
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    sink.BeginFigure(
                        Vector2 {
                            X: cx + 7.4 * s,
                            Y: cy - 4.8 * s,
                        },
                        D2D1_FIGURE_BEGIN_HOLLOW,
                    );
                    Self::line(sink, cx + 10.6 * s, cy - 6.6 * s + sway);
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    sink.BeginFigure(
                        Vector2 {
                            X: cx + 7.4 * s,
                            Y: cy - 4.5 * s,
                        },
                        D2D1_FIGURE_BEGIN_HOLLOW,
                    );
                    Self::line(sink, cx + 10.4 * s, cy - 2.6 * s - sway * 0.7);
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                }
            })?;
            // SAFETY: menggambar ikat kepala fokus.
            unsafe { self.dc.DrawGeometry(&band, &band_br, 1.9 * s, &st) };
            let eye_h = if paused { 4.8 * s } else { 7.6 * s };
            let eye_w = 4.6 * s;
            let eye_y = cy + if paused { 1.4 * s } else { 0.8 * s };
            for ex in [cx - 4.6 * s, cx + 4.6 * s] {
                self.fill_round(
                    [
                        ex - eye_w / 2.0,
                        eye_y - eye_h / 2.0,
                        ex + eye_w / 2.0,
                        eye_y + eye_h / 2.0,
                    ],
                    eye_w / 2.0,
                    mascot::COBALT_LIGHT,
                    1.0,
                )?;
            }
        } else {
            let drift = anim_t.map_or(0.0, |t| (t * 2.2).sin() * 1.1 * s);
            let br = self.brush(APPLE_GREEN, 0.96)?;
            let relax = self.path(|sink| {
                // SAFETY: mata santai + uap teh saat istirahat.
                unsafe {
                    for ex in [cx - 4.4 * s, cx + 4.4 * s] {
                        sink.BeginFigure(
                            Vector2 {
                                X: ex - 2.4 * s,
                                Y: cy + 0.8 * s,
                            },
                            D2D1_FIGURE_BEGIN_HOLLOW,
                        );
                        sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                            point1: Vector2 {
                                X: ex,
                                Y: cy - 2.2 * s,
                            },
                            point2: Vector2 {
                                X: ex + 2.4 * s,
                                Y: cy + 0.8 * s,
                            },
                        });
                        sink.EndFigure(D2D1_FIGURE_END_OPEN);
                    }
                    sink.BeginFigure(
                        Vector2 {
                            X: cx + 9.2 * s,
                            Y: cy + 0.6 * s,
                        },
                        D2D1_FIGURE_BEGIN_HOLLOW,
                    );
                    sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                        point1: Vector2 {
                            X: cx + 7.8 * s + drift,
                            Y: cy - 1.8 * s,
                        },
                        point2: Vector2 {
                            X: cx + 9.8 * s - drift * 0.5,
                            Y: cy - 4.4 * s,
                        },
                    });
                    sink.EndFigure(D2D1_FIGURE_END_OPEN);
                }
            })?;
            // SAFETY: menggambar ekspresi istirahat.
            unsafe { self.dc.DrawGeometry(&relax, &br, 2.0 * s, &st) };
        }
        Ok(())
    }

    fn format_indonesian_date(now: DateTime<Local>) -> String {
        let day_name = match now.weekday() {
            Weekday::Mon => "Senin",
            Weekday::Tue => "Selasa",
            Weekday::Wed => "Rabu",
            Weekday::Thu => "Kamis",
            Weekday::Fri => "Jumat",
            Weekday::Sat => "Sabtu",
            Weekday::Sun => "Minggu",
        };
        let month_name = match now.month() {
            1 => "Jan",
            2 => "Feb",
            3 => "Mar",
            4 => "Apr",
            5 => "Mei",
            6 => "Jun",
            7 => "Jul",
            8 => "Agu",
            9 => "Sep",
            10 => "Okt",
            11 => "Nov",
            _ => "Des",
        };
        format!("{day_name}, {} {month_name}", now.day())
    }

    #[allow(clippy::too_many_arguments)]
    fn ext_header(
        &self,
        model: &Model,
        x0: f32,
        width: f32,
        clock_now: DateTime<Local>,
        battery: Option<BatteryInfo>,
        stack_idx: Option<u8>,
        hover_btn: Option<HitAction>,
        hit: &mut PlayerHit,
    ) -> Result<f32> {
        let x1 = x0 + width;
        let cy = 18.0;
        let date_str = Self::format_indonesian_date(clock_now);
        let date_t = self.text(&date_str, 11.0, DWRITE_FONT_WEIGHT_NORMAL, 110.0, false)?;
        self.draw_text(&date_t, x0 + 16.0, cy - date_t.h / 2.0, WHITE, 0.52)?;

        if let Some(logical) = stack_idx {
            let pages = stack_pages(model);
            let active = pages
                .iter()
                .position(|&p| stack_page_id(p) == logical)
                .unwrap_or(0) as u8;
            let count = pages.len().max(1);
            let slot_w = 24.0;
            let bar_w = count as f32 * slot_w + 10.0;
            let mid = x0 + width / 2.0;
            let bar_rect = [mid - bar_w / 2.0, cy - 10.0, mid + bar_w / 2.0, cy + 10.0];
            let bar_hov = matches!(hover_btn, Some(HitAction::StackDot(_)));
            self.fill_round(bar_rect, 10.0, WHITE, if bar_hov { 0.14 } else { 0.08 })?;
            hit.stack_bar_rect = Some(D2D_RECT_F {
                left: bar_rect[0],
                top: bar_rect[1],
                right: bar_rect[2],
                bottom: bar_rect[3],
            });

            let mut sx = mid - (count as f32 * slot_w) / 2.0;
            for (pos, &page) in pages.iter().enumerate() {
                let idx = pos as u8;
                let is_cur = idx == active;
                let hov = hover_btn == Some(HitAction::StackDot(idx));
                if is_cur {
                    self.fill_round(
                        [sx + 1.5, cy - 8.0, sx + slot_w - 1.5, cy + 8.0],
                        8.0,
                        WHITE,
                        0.22,
                    )?;
                } else if hov {
                    self.fill_round(
                        [sx + 1.5, cy - 8.0, sx + slot_w - 1.5, cy + 8.0],
                        8.0,
                        WHITE,
                        0.10,
                    )?;
                }
                let a = if is_cur {
                    0.98
                } else if hov {
                    0.78
                } else {
                    0.44
                };
                self.icon_stack_page(page, sx + slot_w / 2.0, cy, a)?;
                hit.rects.push((
                    D2D_RECT_F {
                        left: sx,
                        top: bar_rect[1],
                        right: sx + slot_w,
                        bottom: bar_rect[3],
                    },
                    HitAction::StackDot(idx),
                ));
                sx += slot_w;
            }
        }

        let mut cursor = x1 - 16.0;
        if let Some(info) = battery {
            let (pct_txt, col) = info.display();
            let pct = self.text(&pct_txt, 11.0, DWRITE_FONT_WEIGHT_MEDIUM, 42.0, false)?;
            self.draw_text(&pct, cursor - pct.w, cy - pct.h / 2.0, col, 0.95)?;
            if info.charging {
                self.icon_bolt(cursor - pct.w - 6.5, cy, 3.8, col, 0.95)?;
                cursor -= pct.w + 18.0;
            } else {
                cursor -= pct.w + 8.0;
            }
        }
        if model.clock {
            let clk_str = clock_now.format("%H:%M").to_string();
            let clk = self.text(&clk_str, 11.0, DWRITE_FONT_WEIGHT_MEDIUM, 48.0, false)?;
            self.draw_text(&clk, cursor - clk.w, cy - clk.h / 2.0, WHITE, 0.82)?;
        }
        Ok(28.0)
    }

    fn split_bubble(
        &self,
        sec: SplitSecondary,
        model: &Model,
        rect: crate::island_anim::DipRect,
        time: f32,
    ) -> Result<()> {
        let _ = time;
        let cx = (rect.left + rect.right) / 2.0;
        let cy = (rect.top + rect.bottom) / 2.0;
        let bh = rect.bottom - rect.top;
        match sec {
            SplitSecondary::Pomodoro => {
                let left = model.pomodoro.remaining_at(Instant::now());
                let frac = (left.as_secs_f32() / model.pomodoro.total.as_secs_f32().max(1.0))
                    .clamp(0.05, 1.0);
                let col = if model.pomodoro.phase == PomodoroPhase::Focus {
                    APPLE_RED
                } else {
                    APPLE_GREEN
                };
                self.ring_progress(
                    cx,
                    cy,
                    (bh - 14.0).max(5.5) / 2.0,
                    2.0,
                    frac,
                    col,
                    1.0,
                    0.20,
                )?;
            }
            SplitSecondary::Timer => {
                if let Some(tv) = model.timer.as_ref() {
                    let left = tv.remaining(Instant::now());
                    let frac =
                        (left.as_secs_f32() / tv.total.as_secs_f32().max(1.0)).clamp(0.0, 1.0);
                    self.ring_progress(
                        cx,
                        cy,
                        (bh - 14.0).max(5.5) / 2.0,
                        2.0,
                        frac,
                        APPLE_AMBER,
                        1.0,
                        0.18,
                    )?;
                } else {
                    let frac =
                        (model.stopwatch.elapsed(Instant::now()).as_secs_f32() % 60.0) / 60.0;
                    self.ring_progress(
                        cx,
                        cy,
                        (bh - 14.0).max(5.5) / 2.0,
                        2.0,
                        frac,
                        APPLE_GREEN,
                        1.0,
                        0.18,
                    )?;
                }
            }
            SplitSecondary::Privacy => {
                let cam = model.privacy_enabled && model.privacy.visible_cam();
                let mic = model.privacy_enabled && model.privacy.visible_mic();
                match (cam, mic) {
                    (true, true) => {
                        self.icon_cam(cx - 7.5, cy, 0.72, APPLE_GREEN, 1.0)?;
                        self.icon_mic(cx + 7.5, cy, 0.72, APPLE_AMBER, 1.0, false)?;
                    }
                    (true, false) => self.icon_cam(cx, cy, 0.78, APPLE_GREEN, 1.0)?,
                    (false, true) => self.icon_mic(cx, cy, 0.78, APPLE_AMBER, 1.0, false)?,
                    (false, false) => {}
                }
            }
            SplitSecondary::Meeting => {
                let col = if model.sys_mic_muted {
                    APPLE_RED
                } else {
                    APPLE_GREEN
                };
                self.icon_mic(cx, cy, 0.78, col, 1.0, model.sys_mic_muted)?;
            }
            SplitSecondary::Download => {
                if let Some(dl) = model.download.as_ref() {
                    let radius = (bh - 14.0).max(5.5) / 2.0;
                    match dl.phase {
                        crate::overlay::DownloadPhase::Downloading => {
                            let frac = dl
                                .percent
                                .map_or(0.18, |p| (f32::from(p.min(100)) / 100.0).max(0.08));
                            self.ring_progress(cx, cy, radius, 2.2, frac, APPLE_BLUE, 1.0, 0.18)?;
                        }
                        crate::overlay::DownloadPhase::Verifying => {
                            let pulse = 0.45 + 0.55 * (0.5 + 0.5 * (time * 4.0).sin());
                            self.ring_progress(cx, cy, radius, 2.2, 1.0, APPLE_BLUE, pulse, 0.18)?;
                        }
                        crate::overlay::DownloadPhase::Ready => {
                            self.ring_progress(cx, cy, radius, 2.2, 1.0, APPLE_GREEN, 1.0, 0.18)?;
                        }
                        crate::overlay::DownloadPhase::Failed => {
                            let warn = matches!(
                                dl.error_kind,
                                Some(
                                    crate::overlay::DownloadFailureKind::Offline
                                        | crate::overlay::DownloadFailureKind::Cancelled
                                )
                            );
                            let col = if warn { APPLE_AMBER } else { APPLE_RED };
                            self.ring_progress(cx, cy, radius, 2.0, 1.0, col, 0.9, 0.2)?;
                            let sym = if warn { "||" } else { "!" };
                            let t = self.text(sym, 10.0, DWRITE_FONT_WEIGHT_BOLD, 16.0, false)?;
                            self.draw_text(&t, cx - t.w / 2.0, cy - t.h / 2.0, col, 1.0)?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn icon_stack_page(&self, page: StackPage, cx: f32, cy: f32, alpha: f32) -> Result<()> {
        match page {
            StackPage::Hub => {
                self.icon_wave_static(cx, cy, WHITE, alpha)?;
            }
            StackPage::Pomodoro => {
                self.ring_progress(cx, cy, 4.4, 1.5, 0.75, WHITE, alpha, 0.24)?;
                self.circle(cx, cy - 5.2, 1.1, WHITE, alpha)?;
            }
            StackPage::Timer => {
                self.circle_ring(cx, cy, 4.6, WHITE, alpha, 1.3)?;
                self.fill_round([cx - 0.6, cy - 3.2, cx + 0.6, cy + 0.4], 0.5, WHITE, alpha)?;
                self.fill_round([cx - 0.4, cy - 0.5, cx + 2.6, cy + 0.6], 0.5, WHITE, alpha)?;
            }
            StackPage::Shelf => {
                self.icon_shelf(cx, cy, 0.58, WHITE, alpha)?;
            }
            StackPage::HwMonitor => {
                self.stroke_round(
                    [cx - 4.8, cy - 4.0, cx + 4.8, cy + 4.0],
                    2.0,
                    WHITE,
                    alpha,
                    1.2,
                )?;
                for dx in [-1.8_f32, 1.8] {
                    for dy in [-1.5_f32, 1.5] {
                        self.circle(cx + dx, cy + dy, 0.9, WHITE, alpha)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn circle_ring(
        &self,
        cx: f32,
        cy: f32,
        r: f32,
        hex: u32,
        alpha: f32,
        width: f32,
    ) -> Result<()> {
        let br = self.brush(hex, alpha)?;
        let st = self.stroke()?;
        // SAFETY: cincin tipis geometris di dalam BeginDraw/EndDraw.
        unsafe {
            self.dc.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: cx, Y: cy },
                    radiusX: r,
                    radiusY: r,
                },
                &br,
                width,
                &st,
            );
        }
        Ok(())
    }

    fn hw_monitor_page(
        &self,
        model: &Model,
        hw: &crate::hw_monitor::HwSnapshot,
        x0: f32,
        width: f32,
        body_top: f32,
    ) -> Result<()> {
        let x1 = x0 + width;
        let hdr_y = body_top + 1.0;
        let title = self.text(
            crate::i18n::text(model.language, "isl_hw_title"),
            11.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            150.0,
            false,
        )?;
        self.draw_text(&title, x0 + 16.0, hdr_y, WHITE, 0.90)?;

        let net_txt = if hw.net_label.trim().is_empty() {
            crate::i18n::text(model.language, "isl_hw_offline").to_string()
        } else {
            hw.net_label.clone()
        };
        let wifi = self.text(&net_txt, 10.5, DWRITE_FONT_WEIGHT_MEDIUM, 140.0, false)?;
        let net_rx = x1 - 16.0;
        self.draw_text(&wifi, net_rx - wifi.w, hdr_y + 0.5, WHITE, 0.62)?;
        self.circle(
            net_rx - wifi.w - 7.0,
            hdr_y + wifi.h / 2.0 + 0.5,
            2.2,
            if net_txt == "Offline" {
                WHITE
            } else {
                APPLE_GREEN
            },
            if net_txt == "Offline" { 0.35 } else { 0.92 },
        )?;

        let pad_x = 16.0;
        let gap_x = 8.0;
        let tile_w = (width - pad_x * 2.0 - gap_x) / 2.0;
        let tile_h = 28.0;
        let row0_y = body_top + 20.0;
        let row1_y = row0_y + tile_h + 6.0;

        let ram_val = format!(
            "{}% · {:.1}/{:.0}G",
            hw.ram_pct, hw.ram_used_gb, hw.ram_total_gb
        );
        let gpu_val = hw.gpu_pct.map_or_else(|| "-".into(), |p| format!("{p}%"));
        self.hw_stat_tile(
            x0 + pad_x,
            row0_y,
            tile_w,
            tile_h,
            "CPU",
            &format!("{}%", hw.cpu_pct),
            f32::from(hw.cpu_pct) / 100.0,
        )?;
        self.hw_stat_tile(
            x0 + pad_x + tile_w + gap_x,
            row0_y,
            tile_w,
            tile_h,
            "RAM",
            &ram_val,
            f32::from(hw.ram_pct) / 100.0,
        )?;
        self.hw_stat_tile(
            x0 + pad_x,
            row1_y,
            tile_w,
            tile_h,
            "GPU",
            &gpu_val,
            f32::from(hw.gpu_pct.unwrap_or(0)) / 100.0,
        )?;

        let tx0 = x0 + pad_x + tile_w + gap_x;
        self.fill_round(
            [tx0, row1_y, tx0 + tile_w, row1_y + tile_h],
            7.0,
            WHITE,
            0.06,
        )?;
        let net_lbl = self.text("NET", 10.0, DWRITE_FONT_WEIGHT_MEDIUM, 34.0, false)?;
        let rate_str = format!(
            "↓{} ↑{}",
            crate::hw_monitor::format_rate(hw.net_down_bps),
            crate::hw_monitor::format_rate(hw.net_up_bps)
        );
        let rate_t = self.text(
            &rate_str,
            10.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            tile_w - 46.0,
            false,
        )?;
        let ty = row1_y + (tile_h - net_lbl.h) / 2.0;
        self.draw_text(&net_lbl, tx0 + 8.0, ty, WHITE, 0.56)?;
        self.draw_text(
            &rate_t,
            tx0 + tile_w - 8.0 - rate_t.w,
            row1_y + (tile_h - rate_t.h) / 2.0,
            WHITE,
            0.90,
        )?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn hw_stat_tile(
        &self,
        x0: f32,
        y0: f32,
        w: f32,
        h: f32,
        label: &str,
        value: &str,
        frac: f32,
    ) -> Result<()> {
        self.fill_round([x0, y0, x0 + w, y0 + h], 7.0, WHITE, 0.06)?;
        let lbl = self.text(label, 10.0, DWRITE_FONT_WEIGHT_MEDIUM, 36.0, false)?;
        let val = self.text(value, 10.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, w - 48.0, false)?;
        self.draw_text(&lbl, x0 + 8.0, y0 + 4.5, WHITE, 0.56)?;
        self.draw_text(&val, x0 + w - 8.0 - val.w, y0 + 4.5, WHITE, 0.92)?;
        let bar_l = x0 + 8.0;
        let bar_r = x0 + w - 8.0;
        let bar_y = y0 + h - 7.0;
        self.fill_round([bar_l, bar_y, bar_r, bar_y + 2.8], 1.4, WHITE, 0.12)?;
        let fill_w = (bar_r - bar_l) * frac.clamp(0.0, 1.0);
        if fill_w > 1.0 {
            self.fill_round(
                [bar_l, bar_y, bar_l + fill_w, bar_y + 2.8],
                1.4,
                WHITE,
                0.78,
            )?;
        }
        Ok(())
    }

    fn pomodoro_body(
        &self,
        model: &Model,
        x0: f32,
        width: f32,
        body_top: f32,
        frame: SceneFrame,
        hit: &mut PlayerHit,
    ) -> Result<()> {
        let hover_btn = frame.hover_btn;
        let pomo_quote = frame.pomo_quote;
        let now = Instant::now();
        let x1 = x0 + width;
        let pomo = &model.pomodoro;
        let preview = !pomo.active;
        let is_focus = preview || pomo.phase == PomodoroPhase::Focus;
        let accent = if is_focus { APPLE_RED } else { APPLE_GREEN };
        let secs_dur = pomo.remaining_at(now);
        let secs = secs_dur.as_secs() + u64::from(secs_dur.subsec_millis() > 0 && pomo.active);
        let frac = (secs as f32 / pomo.total.as_secs().max(60) as f32).clamp(0.04, 1.0);

        // Baris Header: fase & sesi polos di kiri, pil DND + Chime + tutup di kanan.
        let hdr_y = body_top + 1.0;
        let phase_name = if preview {
            crate::i18n::text(model.language, "island_focus")
        } else {
            match pomo.phase {
                PomodoroPhase::Focus => crate::i18n::text(model.language, "island_focus"),
                PomodoroPhase::Break => crate::i18n::text(model.language, "island_break"),
                PomodoroPhase::LongBreak => crate::i18n::text(model.language, "island_long_break"),
            }
        };
        let hdr_str = if let Some(q) = pomo_quote {
            q.to_string()
        } else {
            crate::i18n::text(model.language, "isl_pomo_session")
                .replace("{phase}", phase_name)
                .replace("{n}", &pomo.session.to_string())
        };
        let hdr_t = self.text(&hdr_str, 11.0, DWRITE_FONT_WEIGHT_MEDIUM, 185.0, false)?;
        self.draw_text(
            &hdr_t,
            x0 + 16.0,
            hdr_y,
            if pomo_quote.is_some() {
                APPLE_SKY
            } else {
                WHITE
            },
            if pomo_quote.is_some() { 0.96 } else { 0.80 },
        )?;

        let mut btn_rx = x1 - 16.0;
        let hdr_cy = hdr_y + 8.0;
        if pomo.active {
            let stop_hov = hover_btn == Some(HitAction::PomodoroStop);
            let scx = btn_rx - 9.0;
            self.circle(scx, hdr_cy, 9.0, WHITE, if stop_hov { 0.24 } else { 0.12 })?;
            self.icon_close_x(scx, hdr_cy, 3.0, WHITE, 0.92)?;
            hit.buttons
                .push((scx - 9.0, hdr_cy - 9.0, 18.0, HitAction::PomodoroStop));
            btn_rx = scx - 14.0;
        }
        let chm_hov = hover_btn == Some(HitAction::PomodoroToggleSound);
        let ccx = btn_rx - 9.0;
        if pomo.sound {
            self.circle(ccx, hdr_cy, 9.0, WHITE, if chm_hov { 0.88 } else { 0.96 })?;
            self.icon_bell_mini(ccx, hdr_cy, ISL, false)?;
        } else {
            self.stroke_round(
                [ccx - 8.5, hdr_cy - 8.5, ccx + 8.5, hdr_cy + 8.5],
                8.5,
                WHITE,
                if chm_hov { 0.55 } else { 0.30 },
                1.0,
            )?;
            self.icon_bell_mini(ccx, hdr_cy, WHITE, true)?;
        }
        hit.buttons.push((
            ccx - 9.0,
            hdr_cy - 9.0,
            18.0,
            HitAction::PomodoroToggleSound,
        ));
        btn_rx = ccx - 14.0;

        let dnd_active = model.pomodoro_enabled && pomo.is_dnd_blocking_at(now);
        let dnd_hov = hover_btn == Some(HitAction::PomodoroToggleDnd);
        let dnd_t = self.text("DND", 9.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 34.0, false)?;
        let dnd_w = dnd_t.w + 12.0;
        let dnd_h = 16.0;
        let dnd_l = btn_rx - dnd_w;
        let dnd_t_y = hdr_cy - dnd_h / 2.0;
        if dnd_active {
            self.fill_round(
                [dnd_l, dnd_t_y, btn_rx, dnd_t_y + dnd_h],
                dnd_h / 2.0,
                WHITE,
                if dnd_hov { 0.88 } else { 0.96 },
            )?;
            self.draw_text(
                &dnd_t,
                dnd_l + (dnd_w - dnd_t.w) / 2.0,
                hdr_cy - dnd_t.h / 2.0,
                ISL,
                0.96,
            )?;
        } else {
            let stroke_a = if !pomo.dnd {
                0.18
            } else if dnd_hov {
                0.60
            } else {
                0.38
            };
            self.stroke_round(
                [
                    dnd_l + 0.5,
                    dnd_t_y + 0.5,
                    btn_rx - 0.5,
                    dnd_t_y + dnd_h - 0.5,
                ],
                dnd_h / 2.0,
                WHITE,
                stroke_a,
                1.0,
            )?;
            self.draw_text(
                &dnd_t,
                dnd_l + (dnd_w - dnd_t.w) / 2.0,
                hdr_cy - dnd_t.h / 2.0,
                WHITE,
                if pomo.dnd { 0.78 } else { 0.36 },
            )?;
        }
        hit.rects.push((
            D2D_RECT_F {
                left: dnd_l,
                top: dnd_t_y,
                right: btn_rx,
                bottom: dnd_t_y + dnd_h,
            },
            HitAction::PomodoroToggleDnd,
        ));

        // Hero section L1: cincin 62px berisi Gogo di kiri, countdown + segmen + info di kanan.
        let hero_cy = body_top + 56.0;
        let ring_cx = x0 + 16.0 + 31.0;
        self.ring_progress(ring_cx, hero_cy, 28.0, 3.2, frac, accent, 1.0, 0.16)?;
        let gogo_hov = hover_btn == Some(HitAction::PomodoroGogoPoke);
        if gogo_hov {
            self.circle(ring_cx, hero_cy, 22.0, WHITE, 0.08)?;
        }
        let gogo_phase = if preview {
            PomodoroPhase::Focus
        } else {
            pomo.phase
        };
        let anim_t = (!preview && !pomo.paused && !frame.reduce_motion).then_some(frame.time);
        self.pomo_gogo(
            ring_cx,
            hero_cy + 1.0,
            gogo_phase,
            preview || pomo.paused,
            pomo_quote.is_some(),
            false,
            anim_t,
        )?;
        hit.buttons.push((
            ring_cx - 24.0,
            hero_cy - 24.0,
            48.0,
            HitAction::PomodoroGogoPoke,
        ));

        let rx0 = x0 + 90.0;
        let rx1 = x1 - 16.0;
        let clock_str = format!("{}:{:02}", secs / 60, secs % 60);
        let big_t = self.text(&clock_str, 28.0, DWRITE_FONT_WEIGHT_LIGHT, 125.0, false)?;
        self.draw_text(&big_t, rx0, body_top + 23.0, WHITE, 0.98)?;

        let eta = frame.clock_now + chrono::Duration::seconds(secs as i64);
        let eta_clock = eta.format("%H:%M").to_string();
        let eta_str = crate::i18n::fill(model.language, "isl_pomo_ends", "{time}", &eta_clock);
        let eta_t = self.text(&eta_str, 10.5, DWRITE_FONT_WEIGHT_NORMAL, 110.0, false)?;
        self.draw_text(&eta_t, rx1 - eta_t.w, body_top + 35.0, WHITE, 0.56)?;

        let seg_y = body_top + 61.0;
        let seg_gap = 4.0;
        let seg_w = ((rx1 - rx0) - seg_gap * 3.0) / 4.0;
        for idx in 1_u8..=4 {
            let sx = rx0 + f32::from(idx - 1) * (seg_w + seg_gap);
            let filled = idx < pomo.session || (idx == pomo.session && !preview && is_focus);
            let a = if filled { 0.96 } else { 0.16 };
            let col = if filled { accent } else { WHITE };
            self.fill_round([sx, seg_y, sx + seg_w, seg_y + 4.0], 2.0, col, a)?;
        }

        let info_y = body_top + 70.0;
        let done_str = crate::i18n::text(model.language, "isl_pomo_done_fmt")
            .replace("{done}", &pomo.done_today.to_string())
            .replace("{mins}", &pomo.focus_mins_today.to_string());
        let done_t = self.text(&done_str, 10.0, DWRITE_FONT_WEIGHT_NORMAL, 140.0, false)?;
        self.draw_text(&done_t, rx0, info_y, WHITE, 0.52)?;

        let (_, brk_s, long_s, focus_m) = pomo.preset.durations();
        let next_m = if is_focus {
            if pomo.session >= 4 {
                long_s / 60
            } else {
                brk_s / 60
            }
        } else {
            u64::from(focus_m)
        };
        let next_str = crate::i18n::fill(
            model.language,
            "isl_pomo_next_fmt",
            "{mins}",
            &next_m.to_string(),
        );
        let next_t = self.text(&next_str, 10.0, DWRITE_FONT_WEIGHT_NORMAL, 110.0, false)?;
        self.draw_text(&next_t, rx1 - next_t.w, info_y, WHITE, 0.52)?;

        hit.pomo_adjust_rect = Some(D2D_RECT_F {
            left: rx0,
            top: body_top + 22.0,
            right: rx1,
            bottom: body_top + 88.0,
        });

        // Garis pemisah tipis & bar kontrol satu baris di bawah.
        let line_y = body_top + 91.0;
        self.fill_round(
            [x0 + 16.0, line_y, x1 - 16.0, line_y + 0.8],
            0.4,
            WHITE,
            0.10,
        )?;
        let ctrl_cy = body_top + 109.0;
        let btn_h = 22.0;
        let btn_top = ctrl_cy - btn_h / 2.0;
        let mut bx = x0 + 16.0;
        if preview {
            let start_lbl = crate::i18n::text(model.language, "isl_pomo_start");
            let st_t = self.text(start_lbl, 10.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, 88.0, false)?;
            let sw = st_t.w + 18.0;
            let sh = hover_btn == Some(HitAction::PomodoroStart);
            self.fill_round(
                [bx, btn_top, bx + sw, btn_top + btn_h],
                11.0,
                accent,
                if sh { 0.86 } else { 0.96 },
            )?;
            self.draw_text(&st_t, bx + 9.0, ctrl_cy - st_t.h / 2.0, ISL, 0.96)?;
            hit.rects.push((
                D2D_RECT_F {
                    left: bx,
                    top: btn_top,
                    right: bx + sw,
                    bottom: btn_top + btn_h,
                },
                HitAction::PomodoroStart,
            ));
            bx += sw + 8.0;

            let presets = [
                (0_u8, "15/3", crate::overlay::PomodoroPreset::Short15_3),
                (1_u8, "25/5", crate::overlay::PomodoroPreset::Classic25_5),
                (2_u8, "50/10", crate::overlay::PomodoroPreset::Deep50_10),
            ];
            for (idx, lbl, p_val) in presets {
                let pt = self.text(lbl, 10.0, DWRITE_FONT_WEIGHT_MEDIUM, 44.0, false)?;
                let pw = pt.w + 12.0;
                let act = HitAction::PomodoroSelectPreset(idx);
                let active_p = pomo.preset == p_val;
                let hov = hover_btn == Some(act);
                let bg_a = if active_p {
                    0.24
                } else if hov {
                    0.16
                } else {
                    0.08
                };
                self.fill_round([bx, btn_top, bx + pw, btn_top + btn_h], 11.0, WHITE, bg_a)?;
                self.draw_text(
                    &pt,
                    bx + 6.0,
                    ctrl_cy - pt.h / 2.0,
                    WHITE,
                    if active_p { 0.98 } else { 0.66 },
                )?;
                hit.rects.push((
                    D2D_RECT_F {
                        left: bx,
                        top: btn_top,
                        right: bx + pw,
                        bottom: btn_top + btn_h,
                    },
                    act,
                ));
                bx += pw + 4.0;
            }
        } else {
            let main_key = if pomo.paused {
                "isl_pomo_resume"
            } else {
                "isl_pomo_pause"
            };
            let mt = self.text(
                crate::i18n::text(model.language, main_key),
                10.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                84.0,
                false,
            )?;
            let mw = mt.w + 18.0;
            let mh = hover_btn == Some(HitAction::PomodoroToggle);
            self.fill_round(
                [bx, btn_top, bx + mw, btn_top + btn_h],
                11.0,
                accent,
                if mh { 0.86 } else { 0.96 },
            )?;
            self.draw_text(&mt, bx + 9.0, ctrl_cy - mt.h / 2.0, ISL, 0.96)?;
            hit.rects.push((
                D2D_RECT_F {
                    left: bx,
                    top: btn_top,
                    right: bx + mw,
                    bottom: btn_top + btn_h,
                },
                HitAction::PomodoroToggle,
            ));
            bx += mw + 6.0;

            let add_t = self.text("+5m", 10.0, DWRITE_FONT_WEIGHT_MEDIUM, 44.0, false)?;
            let aw = add_t.w + 14.0;
            let ah = hover_btn == Some(HitAction::PomodoroAdd5m);
            self.fill_round(
                [bx, btn_top, bx + aw, btn_top + btn_h],
                11.0,
                WHITE,
                if ah { 0.22 } else { 0.12 },
            )?;
            self.draw_text(&add_t, bx + 7.0, ctrl_cy - add_t.h / 2.0, WHITE, 0.90)?;
            hit.rects.push((
                D2D_RECT_F {
                    left: bx,
                    top: btn_top,
                    right: bx + aw,
                    bottom: btn_top + btn_h,
                },
                HitAction::PomodoroAdd5m,
            ));
        }

        let mut crx = x1 - 16.0;
        let reset_t = self.text(
            crate::i18n::text(model.language, "isl_pomo_reset"),
            10.0,
            DWRITE_FONT_WEIGHT_MEDIUM,
            60.0,
            false,
        )?;
        let rw = reset_t.w + 14.0;
        let rh = hover_btn == Some(HitAction::PomodoroStop);
        self.fill_round(
            [crx - rw, btn_top, crx, btn_top + btn_h],
            11.0,
            WHITE,
            if rh { 0.22 } else { 0.10 },
        )?;
        self.draw_text(
            &reset_t,
            crx - rw + 7.0,
            ctrl_cy - reset_t.h / 2.0,
            WHITE,
            0.80,
        )?;
        hit.rects.push((
            D2D_RECT_F {
                left: crx - rw,
                top: btn_top,
                right: crx,
                bottom: btn_top + btn_h,
            },
            HitAction::PomodoroStop,
        ));
        crx -= rw + 5.0;

        let skip_t = self.text(
            crate::i18n::text(model.language, "isl_pomo_skip"),
            10.0,
            DWRITE_FONT_WEIGHT_MEDIUM,
            60.0,
            false,
        )?;
        let skw = skip_t.w + 14.0;
        let skh = hover_btn == Some(HitAction::PomodoroSkip);
        self.fill_round(
            [crx - skw, btn_top, crx, btn_top + btn_h],
            11.0,
            WHITE,
            if skh { 0.22 } else { 0.10 },
        )?;
        self.draw_text(
            &skip_t,
            crx - skw + 7.0,
            ctrl_cy - skip_t.h / 2.0,
            WHITE,
            0.84,
        )?;
        hit.rects.push((
            D2D_RECT_F {
                left: crx - skw,
                top: btn_top,
                right: crx,
                bottom: btn_top + btn_h,
            },
            HitAction::PomodoroSkip,
        ));
        Ok(())
    }

    fn icon_bell_mini(&self, cx: f32, cy: f32, hex: u32, muted: bool) -> Result<()> {
        self.fill_round([cx - 2.4, cy - 3.6, cx + 2.4, cy + 1.8], 2.0, hex, 0.92)?;
        self.fill_round([cx - 3.6, cy + 1.4, cx + 3.6, cy + 2.6], 0.6, hex, 0.92)?;
        if muted {
            let br = self.brush(APPLE_RED, 0.95)?;
            let st = self.stroke()?;
            // SAFETY: garis miring saat chime dimatikan.
            unsafe {
                self.dc.DrawLine(
                    Vector2 {
                        X: cx - 4.0,
                        Y: cy + 3.5,
                    },
                    Vector2 {
                        X: cx + 4.0,
                        Y: cy - 3.5,
                    },
                    &br,
                    1.4,
                    &st,
                );
            }
        }
        Ok(())
    }

    fn meeting_pill(&self, model: &Model, frame: SceneFrame, hit: &mut PlayerHit) -> Result<()> {
        let Some(meeting) = model.meeting.as_ref() else {
            return Ok(());
        };
        let x0 = (WIN_W - frame.width) / 2.0;
        let x1 = x0 + frame.width;
        let cy = MINI_HEIGHT / 2.0;
        hit.rects.push((
            D2D_RECT_F {
                left: x0 + 6.0,
                top: 2.0,
                right: x0 + 42.0,
                bottom: MINI_HEIGHT - 2.0,
            },
            HitAction::MeetingOpenHub,
        ));
        let key = if model.sys_mic_muted {
            "isl_meeting_muted"
        } else {
            "isl_meeting_mute"
        };
        let btn_lbl = crate::i18n::text(model.language, key);
        let bt = self.text(btn_lbl, 11.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 96.0, false)?;
        let btn_w = (bt.w + 18.0).clamp(72.0, 108.0);
        let right_edge = x1 - 12.0;
        let rect = D2D_RECT_F {
            left: right_edge - btn_w,
            top: cy - 11.0,
            right: right_edge,
            bottom: cy + 11.0,
        };
        let hovered = frame.hover_btn == Some(HitAction::MeetingToggleSysMic);
        let (fill_col, fill_a) = if model.sys_mic_muted {
            (APPLE_RED, if hovered { 0.84 } else { 0.96 })
        } else {
            (WHITE, if hovered { 0.24 } else { 0.14 })
        };
        self.fill_round(
            [rect.left, rect.top, rect.right, rect.bottom],
            11.0,
            fill_col,
            fill_a,
        )?;
        self.draw_text(
            &bt,
            (rect.left + rect.right - bt.w) / 2.0,
            cy - bt.h / 2.0,
            WHITE,
            1.0,
        )?;
        hit.rects.push((rect, HitAction::MeetingToggleSysMic));
        let dot_x = x0 + COMPACT_TEXT_X + 2.0;
        let dot_col = if model.sys_mic_muted {
            APPLE_RED
        } else {
            APPLE_GREEN
        };
        self.circle(dot_x, cy, 3.2, dot_col, 1.0)?;
        let tx = dot_x + 8.0;
        let max_w = (rect.left - 8.0 - tx).max(1.0);
        let app_t = self.text(&meeting.app, 12.5, DWRITE_FONT_WEIGHT_MEDIUM, max_w, false)?;
        self.draw_text(&app_t, tx, cy - app_t.h / 2.0, WHITE, 0.94)?;
        Ok(())
    }

    fn timer_sw_page(
        &self,
        model: &Model,
        x0: f32,
        width: f32,
        cy: f32,
        hover_btn: Option<HitAction>,
        hit: &mut PlayerHit,
    ) -> Result<()> {
        if model.timer.is_some() || model.stopwatch.active {
            return self.timer_or_sw_body(model, x0, width, cy, hover_btn, hit);
        }
        let x1 = x0 + width;
        let title = self.text(
            "Timer & Stopwatch",
            13.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            180.0,
            false,
        )?;
        let sub = self.text(
            "Hitung mundur 05:00 · Stopwatch",
            11.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            210.0,
            false,
        )?;
        let top_t = cy - (title.h + sub.h) / 2.0;
        self.draw_text(&title, x0 + 16.0, top_t, WHITE, 0.96)?;
        self.draw_text(&sub, x0 + 16.0, top_t + title.h, WHITE, 0.60)?;

        let sw_cx = x1 - 16.0 - 18.0;
        let tm_cx = sw_cx - 44.0;
        let tm_hov = hover_btn == Some(HitAction::HubTimerStart);
        self.circle(
            tm_cx,
            cy,
            18.0,
            APPLE_AMBER,
            if tm_hov { 0.34 } else { 0.22 },
        )?;
        self.icon_hourglass(tm_cx, cy, APPLE_AMBER, 1.0)?;
        hit.buttons
            .push((tm_cx - 18.0, cy - 18.0, 36.0, HitAction::HubTimerStart));

        let sw_hov = hover_btn == Some(HitAction::HubStopwatchStart);
        self.circle(
            sw_cx,
            cy,
            18.0,
            APPLE_GREEN,
            if sw_hov { 0.34 } else { 0.22 },
        )?;
        self.icon_stopwatch(sw_cx, cy, APPLE_GREEN, 1.0)?;
        hit.buttons
            .push((sw_cx - 18.0, cy - 18.0, 36.0, HitAction::HubStopwatchStart));
        Ok(())
    }

    fn shelf_page(
        &self,
        model: &Model,
        x0: f32,
        width: f32,
        cy: f32,
        hover_btn: Option<HitAction>,
        hit: &mut PlayerHit,
    ) -> Result<()> {
        let x1 = x0 + width;
        let title = self.text(
            "Drop Shelf",
            13.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            180.0,
            false,
        )?;
        let sub_str = if model.shelf.is_empty() {
            "Rak kosong · seret file ke pulau".to_string()
        } else {
            format!("{} file tersimpan di rak", model.shelf.len())
        };
        let sub = self.text(&sub_str, 11.5, DWRITE_FONT_WEIGHT_NORMAL, 210.0, false)?;
        let top_t = cy - (title.h + sub.h) / 2.0;
        self.draw_text(&title, x0 + 16.0, top_t, WHITE, 0.96)?;
        self.draw_text(&sub, x0 + 16.0, top_t + title.h, WHITE, 0.60)?;

        let open_cx = x1 - 16.0 - 18.0;
        if !model.shelf.is_empty() {
            let clr_cx = open_cx - 42.0;
            let clr_hov = hover_btn == Some(HitAction::ShelfClear);
            self.circle(clr_cx, cy, 16.0, WHITE, if clr_hov { 0.24 } else { 0.12 })?;
            self.icon_close_x(clr_cx, cy, 3.8, WHITE, 0.85)?;
            hit.buttons
                .push((clr_cx - 16.0, cy - 16.0, 32.0, HitAction::ShelfClear));
        }
        let open_hov = hover_btn == Some(HitAction::HubShelfOpen);
        self.circle(open_cx, cy, 18.0, WHITE, if open_hov { 0.25 } else { 0.15 })?;
        self.icon_shelf(open_cx, cy, 0.85, WHITE, 0.94)?;
        hit.buttons
            .push((open_cx - 18.0, cy - 18.0, 36.0, HitAction::HubShelfOpen));
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn hub(
        &self,
        model: &Model,
        frame: SceneFrame,
        clock_now: DateTime<Local>,
        battery: Option<BatteryInfo>,
        hw: &crate::hw_monitor::HwSnapshot,
        hit: &mut PlayerHit,
    ) -> Result<()> {
        let x0 = (WIN_W - HUB_WIDTH) / 2.0;
        let x1 = x0 + HUB_WIDTH;
        let hdr_bottom = self.ext_header(
            model,
            x0,
            HUB_WIDTH,
            clock_now,
            battery,
            Some(frame.stack_page),
            frame.hover_btn,
            hit,
        )?;
        let has_priv = model.privacy_enabled && model.privacy.any_visible();

        match frame.stack_page {
            0 => {
                let cy = if has_priv { 66.0 } else { 68.0 };
                let gogo_cx = x0 + 30.0;
                hit.buttons
                    .push((gogo_cx - 18.0, cy - 18.0, 36.0, HitAction::HubGogo));

                let tx = x0 + 52.0;
                let title = self.text(
                    "GogoJarvis",
                    13.0,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    120.0,
                    false,
                )?;
                let st_txt = if let Some(dl) = model.download.as_ref() {
                    if dl.phase == crate::overlay::DownloadPhase::Failed {
                        crate::i18n::text(model.language, "dl_hub_err_t").to_string()
                    } else if dl.phase == crate::overlay::DownloadPhase::Verifying {
                        crate::i18n::text(model.language, "dl_verify").to_string()
                    } else {
                        let pct = dl.percent.unwrap_or(0).to_string();
                        crate::i18n::fill(model.language, "isl_preparing", "{p}", &pct)
                    }
                } else if !model.jarvis_enabled {
                    "Nonaktif".to_string()
                } else if !model.jarvis_mic_muted {
                    "Mic mendengarkan".to_string()
                } else {
                    "Mic mati".to_string()
                };
                let sub = self.text(&st_txt, 11.5, DWRITE_FONT_WEIGHT_NORMAL, 130.0, false)?;
                let top_t = cy - (title.h + sub.h) / 2.0;
                self.draw_text(&title, tx, top_t, WHITE, 0.96)?;
                self.draw_text(&sub, tx, top_t + title.h, WHITE, 0.60)?;
                if let Some(dl) = model.download.as_ref() {
                    let row_y = cy + 27.0;
                    if dl.phase == crate::overlay::DownloadPhase::Failed {
                        let btn_key = match dl.error_kind {
                            Some(
                                crate::overlay::DownloadFailureKind::Offline
                                | crate::overlay::DownloadFailureKind::Cancelled,
                            ) => "dl_resume",
                            Some(crate::overlay::DownloadFailureKind::Checksum) => "dl_again",
                            _ => "dl_retry",
                        };
                        let btn_lbl = crate::i18n::text(model.language, btn_key);
                        let rect = D2D_RECT_F {
                            left: x1 - 16.0 - 84.0,
                            top: row_y - 10.0,
                            right: x1 - 16.0,
                            bottom: row_y + 10.0,
                        };
                        let hovered = frame.hover_btn == Some(HitAction::DownloadRetry);
                        self.fill_round(
                            [rect.left, rect.top, rect.right, rect.bottom],
                            10.0,
                            APPLE_BLUE,
                            if hovered { 0.85 } else { 1.0 },
                        )?;
                        let bt =
                            self.text(btn_lbl, 10.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, 76.0, false)?;
                        self.draw_text(
                            &bt,
                            (rect.left + rect.right - bt.w) / 2.0,
                            row_y - bt.h / 2.0,
                            WHITE,
                            1.0,
                        )?;
                        hit.rects.push((rect, HitAction::DownloadRetry));
                    } else {
                        let bar_l = x0 + 18.0;
                        let bar_r = x1 - 18.0;
                        let frac = dl
                            .percent
                            .map_or(0.15, |p| (f32::from(p.min(100)) / 100.0).max(0.05));
                        self.fill_round(
                            [bar_l, row_y - 2.0, bar_r, row_y + 2.0],
                            2.0,
                            WHITE,
                            0.14,
                        )?;
                        self.fill_round(
                            [
                                bar_l,
                                row_y - 2.0,
                                bar_l + (bar_r - bar_l) * frac,
                                row_y + 2.0,
                            ],
                            2.0,
                            APPLE_BLUE,
                            1.0,
                        )?;
                    }
                }

                let specs = [
                    HitAction::HubMic,
                    HitAction::HubTalk,
                    HitAction::HubSettings,
                ];
                let mut cx = x1 - 16.0 - 18.0 - 2.0 * 44.0;
                for act in specs {
                    let enabled = act == HitAction::HubSettings || model.jarvis_enabled;
                    let hovered = enabled && frame.hover_btn == Some(act);
                    match act {
                        HitAction::HubMic => {
                            let live = model.jarvis_enabled && !model.jarvis_mic_muted;
                            let (fill_hex, fill_a) = if live {
                                (APPLE_GREEN, if hovered { 0.90 } else { 1.0 })
                            } else if !enabled {
                                (WHITE, 0.06)
                            } else {
                                (WHITE, if hovered { 0.25 } else { 0.15 })
                            };
                            self.circle(cx, cy, 18.0, fill_hex, fill_a)?;
                            let (fg, ink_a) = if live {
                                (0x000000, 1.0)
                            } else if !enabled {
                                (WHITE, 0.28)
                            } else {
                                (WHITE, 0.90)
                            };
                            self.icon_mic(cx, cy, 0.88, fg, ink_a, model.jarvis_mic_muted)?;
                        }
                        HitAction::HubTalk => {
                            let fill_a = if !enabled {
                                0.12
                            } else if hovered {
                                0.90
                            } else {
                                1.0
                            };
                            self.circle(cx, cy, 18.0, COBALT, fill_a)?;
                            self.icon_wave_static(
                                cx,
                                cy,
                                0x000000,
                                if enabled { 1.0 } else { 0.35 },
                            )?;
                        }
                        HitAction::HubSettings => {
                            self.circle(cx, cy, 18.0, WHITE, if hovered { 0.25 } else { 0.15 })?;
                            self.icon_gear(cx, cy, 6.4, WHITE, 0.92)?;
                        }
                        _ => {}
                    }
                    if enabled {
                        hit.buttons.push((cx - 18.0, cy - 18.0, 36.0, act));
                    }
                    cx += 44.0;
                }
            }
            1 => {
                self.pomodoro_body(model, x0, HUB_WIDTH, hdr_bottom + 4.0, frame, hit)?;
            }
            2 => {
                self.timer_sw_page(model, x0, HUB_WIDTH, 70.0, frame.hover_btn, hit)?;
            }
            3 => {
                self.shelf_page(model, x0, HUB_WIDTH, 70.0, frame.hover_btn, hit)?;
            }
            _ => {
                self.hw_monitor_page(model, hw, x0, HUB_WIDTH, hdr_bottom + 4.0)?;
            }
        }

        if has_priv {
            let line_y = match frame.stack_page {
                1 => 148.0,
                4 => 106.0,
                _ => 98.0,
            };
            let pcy = line_y + 20.0;
            self.fill_round(
                [x0 + 16.0, line_y, x1 - 16.0, line_y + 0.8],
                0.4,
                WHITE,
                0.10,
            )?;
            let mut px = x0 + 22.0;
            let close_cx = x1 - 28.0;
            if model.privacy.visible_cam() {
                self.icon_cam(px, pcy, 0.72, APPLE_GREEN, 1.0)?;
                px += 14.0;
                let cam_name = if model.privacy.cam_apps.is_empty() {
                    "Kamera".to_string()
                } else {
                    model.privacy.cam_apps.join(", ")
                };
                let lbl = self.text(
                    &cam_name,
                    11.5,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    ((close_cx - 20.0 - px) / 2.0).max(20.0),
                    false,
                )?;
                self.draw_text(&lbl, px, pcy - lbl.h / 2.0, WHITE, 0.90)?;
                px += lbl.w + 12.0;
            }
            if model.privacy.visible_mic() {
                self.icon_mic(px, pcy, 0.72, APPLE_AMBER, 1.0, false)?;
                px += 12.0;
                let mic_name = if model.privacy.mic_apps.is_empty() {
                    crate::i18n::text(model.language, "island_mic").to_string()
                } else {
                    model.privacy.mic_apps.join(", ")
                };
                let lbl = self.text(
                    &mic_name,
                    11.5,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    (close_cx - 18.0 - px).max(20.0),
                    false,
                )?;
                self.draw_text(&lbl, px, pcy - lbl.h / 2.0, WHITE, 0.90)?;
            }
            let close_hov = frame.hover_btn == Some(HitAction::PrivacyClose);
            self.circle(
                close_cx,
                pcy,
                12.0,
                WHITE,
                if close_hov { 0.25 } else { 0.15 },
            )?;
            self.icon_close_x(close_cx, pcy, 3.4, WHITE, 0.92)?;
            hit.buttons
                .push((close_cx - 12.0, pcy - 12.0, 24.0, HitAction::PrivacyClose));
        }

        Ok(())
    }

    fn pomodoro(
        &self,
        model: &Model,
        expanded: bool,
        frame: SceneFrame,
        hit: &mut PlayerHit,
    ) -> Result<()> {
        let now = Instant::now();
        let pomo = &model.pomodoro;
        let is_focus = pomo.phase == PomodoroPhase::Focus;
        let accent = if is_focus { APPLE_RED } else { APPLE_GREEN };
        if !expanded {
            let x0 = (WIN_W - POMODORO_COMPACT_WIDTH) / 2.0;
            let x1 = x0 + POMODORO_COMPACT_WIDTH;
            let h = MINI_HEIGHT;
            let cy = h / 2.0;
            let anim_t = (!pomo.paused && !frame.reduce_motion).then_some(frame.time);
            self.pomo_gogo(
                x0 + 20.0,
                cy + 1.0,
                pomo.phase,
                pomo.paused,
                false,
                true,
                anim_t,
            )?;
            let left = pomo.remaining_at(now);
            let secs = left.as_secs() + u64::from(left.subsec_millis() > 0);
            let frac = (secs as f32 / pomo.total.as_secs().max(60) as f32).clamp(0.05, 1.0);
            self.ring_progress(x0 + 40.0, cy, 6.2, 1.9, frac, accent, 1.0, 0.20)?;
            let phase_lbl = match pomo.phase {
                PomodoroPhase::Focus => crate::i18n::text(model.language, "island_focus"),
                PomodoroPhase::Break => crate::i18n::text(model.language, "island_break"),
                PomodoroPhase::LongBreak => crate::i18n::text(model.language, "island_long_break"),
            };
            let clock = format!("{}:{:02}", secs / 60, secs % 60);
            let num = self.text(&clock, 14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 68.0, false)?;
            self.draw_text(&num, x1 - 14.0 - num.w, cy - num.h / 2.0, accent, 0.98)?;
            let lbl = format!("{phase_lbl} {}/4", pomo.session);
            let name = self.text(
                &lbl,
                12.0,
                DWRITE_FONT_WEIGHT_MEDIUM,
                (x1 - 14.0 - num.w - 8.0 - (x0 + 54.0)).max(24.0),
                false,
            )?;
            return self.draw_text(&name, x0 + 54.0, cy - name.h / 2.0, WHITE, 0.88);
        }

        let x0 = (WIN_W - POMODORO_EXPANDED_WIDTH) / 2.0;
        let hdr_bottom = self.ext_header(
            model,
            x0,
            POMODORO_EXPANDED_WIDTH,
            frame.clock_now,
            frame.battery.filter(|_| model.battery),
            Some(1),
            frame.hover_btn,
            hit,
        )?;
        self.pomodoro_body(
            model,
            x0,
            POMODORO_EXPANDED_WIDTH,
            hdr_bottom + 4.0,
            frame,
            hit,
        )
    }

    fn timer_sw_snapshot(model: &Model, now: Instant) -> (bool, bool, String, String, u32) {
        if let Some(tv) = model.timer.as_ref() {
            let left = tv.remaining(now);
            let secs = left.as_secs() + u64::from(left.subsec_millis() > 0);
            let clock = if secs >= 3600 {
                format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
            } else {
                format!("{}:{:02}", secs / 60, secs % 60)
            };
            (
                false,
                tv.paused_left.is_some(),
                tv.label.clone(),
                clock,
                APPLE_AMBER,
            )
        } else {
            let el = model.stopwatch.elapsed(now);
            let total_tenths = el.as_millis() / 100;
            let mins = total_tenths / 600;
            let secs = (total_tenths / 10) % 60;
            let tenths = total_tenths % 10;
            let clock = format!("{mins:02}:{secs:02}.{tenths}");
            (
                true,
                model.stopwatch.paused,
                "Stopwatch".to_string(),
                clock,
                APPLE_GREEN,
            )
        }
    }

    fn timer_or_sw_body(
        &self,
        model: &Model,
        x0: f32,
        width: f32,
        cy: f32,
        hover_btn: Option<HitAction>,
        hit: &mut PlayerHit,
    ) -> Result<()> {
        let (is_sw, paused, label, clock, accent) = Self::timer_sw_snapshot(model, Instant::now());
        let x1 = x0 + width;
        let mut bx = x0 + 16.0 + 20.0;

        let btns = [
            (HitAction::TimerToggle, accent, 0.22),
            (HitAction::TimerStop, WHITE, 0.15),
        ];
        for (act, hex, base_a) in btns {
            let hovered = hover_btn == Some(act);
            let fill_a = if hovered {
                (base_a + 0.10_f32).min(0.45)
            } else {
                base_a
            };
            self.circle(bx, cy, 20.0, hex, fill_a)?;
            match act {
                HitAction::TimerToggle => {
                    self.icon_play_pause(bx, cy, paused, 6.5, accent, 1.0)?;
                }
                HitAction::TimerStop => self.icon_close_x(bx, cy, 4.5, WHITE, 0.96)?,
                _ => {}
            }
            hit.buttons.push((bx - 20.0, cy - 20.0, 40.0, act));
            bx += 50.0;
        }

        if !is_sw {
            let plus_t = self.text("+1m", 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 42.0, false)?;
            let plus_x = bx - 12.0;
            let plus_hov = hover_btn == Some(HitAction::TimerPlus1m);
            self.draw_text(
                &plus_t,
                plus_x,
                cy - plus_t.h / 2.0,
                WHITE,
                if plus_hov { 1.0 } else { 0.75 },
            )?;
            hit.rects.push((
                D2D_RECT_F {
                    left: plus_x - 6.0,
                    top: cy - 14.0,
                    right: plus_x + plus_t.w + 6.0,
                    bottom: cy + 14.0,
                },
                HitAction::TimerPlus1m,
            ));
        }

        let lbl = self.text(&label, 12.0, DWRITE_FONT_WEIGHT_NORMAL, 140.0, false)?;
        let big = self.text(&clock, 24.0, DWRITE_FONT_WEIGHT_LIGHT, 160.0, false)?;
        let rx = x1 - 16.0;
        let top_y = cy - (lbl.h + big.h - 2.0) / 2.0;
        self.draw_text(&lbl, rx - lbl.w, top_y, WHITE, 0.60)?;
        self.draw_text(&big, rx - big.w, top_y + lbl.h - 2.0, accent, 1.0)
    }

    fn timer_or_sw(
        &self,
        model: &Model,
        expanded: bool,
        frame: SceneFrame,
        hit: &mut PlayerHit,
    ) -> Result<()> {
        if !expanded {
            let (_is_sw, _paused, label, clock, accent) =
                Self::timer_sw_snapshot(model, Instant::now());
            let x0 = (WIN_W - TIMER_COMPACT_WIDTH) / 2.0;
            let x1 = x0 + TIMER_COMPACT_WIDTH;
            let h = MINI_HEIGHT;
            self.circle(x0 + 19.0, h / 2.0, 5.0, accent, 1.0)?;
            let num = self.text(&clock, 14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 92.0, false)?;
            self.draw_text(&num, x1 - 16.0 - num.w, (h - num.h) / 2.0, accent, 0.98)?;
            let name = self.text(
                &label,
                12.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                (x1 - 16.0 - num.w - 10.0 - (x0 + 32.0)).max(1.0),
                false,
            )?;
            return self.draw_text(&name, x0 + 32.0, (h - name.h) / 2.0, WHITE, 0.80);
        }

        let x0 = (WIN_W - TIMER_EXPANDED_WIDTH) / 2.0;
        let hdr_bottom = self.ext_header(
            model,
            x0,
            TIMER_EXPANDED_WIDTH,
            frame.clock_now,
            frame.battery.filter(|_| model.battery),
            Some(2),
            frame.hover_btn,
            hit,
        )?;
        self.timer_or_sw_body(
            model,
            x0,
            TIMER_EXPANDED_WIDTH,
            hdr_bottom + 40.0,
            frame.hover_btn,
            hit,
        )
    }

    fn calendar(&self, ev: &crate::overlay::CalendarEvent, now: DateTime<Local>) -> Result<()> {
        let x0 = (WIN_W - CALENDAR_WIDTH) / 2.0;
        let x1 = x0 + CALENDAR_WIDTH;
        let cy = MINI_HEIGHT / 2.0;
        self.circle(x0 + 20.0, cy, 4.5, APPLE_RED, 1.0)?;

        let diff = ev.starts_at_epoch - now.timestamp();
        let mins_left = if diff <= 0 { 0 } else { (diff + 59) / 60 };
        let badge_txt = if mins_left <= 0 {
            "Sekarang".to_string()
        } else {
            format!("{mins_left} mnt lagi")
        };
        let badge_hex = if mins_left <= 3 {
            APPLE_RED
        } else {
            APPLE_AMBER
        };
        let b_lbl = self.text(&badge_txt, 11.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, 96.0, false)?;
        let bx = x1 - 16.0 - b_lbl.w;
        self.draw_text(&b_lbl, bx, cy - b_lbl.h / 2.0, badge_hex, 0.98)?;

        let tx = x0 + 32.0;
        let tw = (bx - 10.0 - tx).max(1.0);
        let title = self.text(&ev.title, 12.5, DWRITE_FONT_WEIGHT_MEDIUM, tw, false)?;
        self.draw_text(&title, tx, cy - title.h / 2.0, WHITE, 0.94)
    }

    fn hud_bar(
        &self,
        bounds: [f32; 3],
        frac: f32,
        bar_hex: u32,
        right_txt: &str,
        right_a: f32,
    ) -> Result<()> {
        let [x0, x1, cy] = bounds;
        let num = self.text(right_txt, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 48.0, false)?;
        let num_x = x1 - 16.0 - num.w;
        self.draw_text(&num, num_x, cy - num.h / 2.0, WHITE, right_a)?;
        let bar_l = x0 + 44.0;
        let bar_r = (num_x - 10.0).max(bar_l + 20.0);
        self.fill_round([bar_l, cy - 2.5, bar_r, cy + 2.5], 2.5, WHITE, 0.14)?;
        if frac > 0.0 {
            let fill_r = (bar_l + (bar_r - bar_l) * frac.clamp(0.0, 1.0)).clamp(bar_l + 5.0, bar_r);
            self.fill_round([bar_l, cy - 2.5, fill_r, cy + 2.5], 2.5, bar_hex, 1.0)?;
        }
        Ok(())
    }

    fn icon_speaker(&self, sx: f32, cy: f32, percent: u8, muted: bool, scale: f32) -> Result<()> {
        let silent = muted || percent == 0;
        let (ink, ink_a) = if silent {
            (SIGNAL_RED, 0.95)
        } else {
            (WHITE, 0.92)
        };
        let stroke = self.stroke()?;
        let speaker = self.path(|s| {
            // SAFETY: sink terbuka.
            unsafe {
                s.BeginFigure(
                    Vector2 {
                        X: sx,
                        Y: cy - 3.0 * scale,
                    },
                    D2D1_FIGURE_BEGIN_FILLED,
                );
                Self::line(s, sx + 4.0 * scale, cy - 3.0 * scale);
                Self::line(s, sx + 8.5 * scale, cy - 6.5 * scale);
                Self::line(s, sx + 8.5 * scale, cy + 6.5 * scale);
                Self::line(s, sx + 4.0 * scale, cy + 3.0 * scale);
                Self::line(s, sx, cy + 3.0 * scale);
                s.EndFigure(D2D1_FIGURE_END_CLOSED);
            }
        })?;
        let icon_br = self.brush(ink, ink_a)?;
        // SAFETY: menggambar di dalam BeginDraw/EndDraw.
        unsafe { self.dc.FillGeometry(&speaker, &icon_br, None) };
        if silent {
            self.icon_close_x(sx + 14.2 * scale, cy, 3.0 * scale, ink, ink_a)?;
        } else {
            let waves: &[f32] = if percent >= 50 { &[3.5, 6.5] } else { &[3.5] };
            let (c, sn) = (
                std::f32::consts::FRAC_PI_4.cos(),
                std::f32::consts::FRAC_PI_4.sin(),
            );
            for &r in waves {
                let rad = r * scale;
                let wp = self.path(|s| {
                    // SAFETY: sink terbuka.
                    unsafe {
                        s.BeginFigure(
                            Vector2 {
                                X: sx + 10.0 * scale + rad * c,
                                Y: cy - rad * sn,
                            },
                            D2D1_FIGURE_BEGIN_HOLLOW,
                        );
                        s.AddArc(&D2D1_ARC_SEGMENT {
                            point: Vector2 {
                                X: sx + 10.0 * scale + rad * c,
                                Y: cy + rad * sn,
                            },
                            size: D2D_SIZE_F {
                                width: rad,
                                height: rad,
                            },
                            rotationAngle: 0.0,
                            sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                            arcSize: D2D1_ARC_SIZE_SMALL,
                        });
                        s.EndFigure(D2D1_FIGURE_END_OPEN);
                    }
                })?;
                // SAFETY: menggambar gelombang speaker.
                unsafe {
                    self.dc
                        .DrawGeometry(&wp, &icon_br, 1.5 * scale.max(0.8), &stroke)
                };
            }
        }
        Ok(())
    }

    /// Semua 6 HUD hardware & sistem (Volume, Kecerahan, Charger, Baterai Lemah, Bluetooth, Caps Lock).
    fn hud_peek(&self, hud: &VolumeHud) -> Result<()> {
        let is_bt = matches!(hud.kind, HudKind::Bluetooth { .. });
        let w = if is_bt { BT_HUD_WIDTH } else { HUD_WIDTH };
        let x0 = (WIN_W - w) / 2.0;
        let x1 = x0 + w;
        let cy = if is_bt { 28.0 } else { 18.0 };
        let stroke = self.stroke()?;

        match &hud.kind {
            HudKind::Volume { percent, muted } => {
                self.icon_speaker(x0 + 18.0, cy, *percent, *muted, 1.0)?;
                let (txt, a) = if *muted {
                    ("Mute".to_string(), 0.6)
                } else {
                    (format!("{percent}%"), 0.92)
                };
                let frac = if *muted {
                    0.0
                } else {
                    f32::from((*percent).min(100)) / 100.0
                };
                self.hud_bar([x0, x1, cy], frac, COBALT, &txt, a)
            }
            HudKind::Brightness { percent } => {
                let sun_x = x0 + 23.0;
                let br = self.brush(APPLE_YELLOW, 0.96)?;
                // SAFETY: ikon matahari + 8 sinar.
                unsafe {
                    self.dc.FillEllipse(
                        &D2D1_ELLIPSE {
                            point: Vector2 { X: sun_x, Y: cy },
                            radiusX: 3.4,
                            radiusY: 3.4,
                        },
                        &br,
                    );
                    for i in 0..8 {
                        let ang = i as f32 * std::f32::consts::FRAC_PI_4;
                        let (c, s) = (ang.cos(), ang.sin());
                        self.dc.DrawLine(
                            Vector2 {
                                X: sun_x + c * 5.2,
                                Y: cy + s * 5.2,
                            },
                            Vector2 {
                                X: sun_x + c * 7.4,
                                Y: cy + s * 7.4,
                            },
                            &br,
                            1.4,
                            &stroke,
                        );
                    }
                }
                self.hud_bar(
                    [x0, x1, cy],
                    f32::from((*percent).min(100)) / 100.0,
                    WHITE,
                    &format!("{percent}%"),
                    0.94,
                )
            }
            HudKind::Charger { percent } => {
                let num = self.text(
                    &format!("{percent}%"),
                    12.5,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    48.0,
                    false,
                )?;
                self.draw_text(&num, x1 - 16.0 - num.w, cy - num.h / 2.0, APPLE_GREEN, 0.96)?;
                self.icon_bolt(x1 - 16.0 - num.w - 7.0, cy, 4.2, APPLE_GREEN, 0.96)?;
                let lbl = self.text(
                    "Mengisi daya",
                    12.5,
                    DWRITE_FONT_WEIGHT_MEDIUM,
                    (x1 - num.w - 32.0 - x0 - 16.0).max(1.0),
                    false,
                )?;
                self.draw_text(&lbl, x0 + 16.0, cy - lbl.h / 2.0, WHITE, 0.90)
            }
            HudKind::LowBattery { percent } => {
                let num = self.text(
                    &format!("{percent}%"),
                    12.5,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    48.0,
                    false,
                )?;
                self.draw_text(&num, x1 - 16.0 - num.w, cy - num.h / 2.0, APPLE_RED, 0.98)?;
                let lbl = self.text(
                    "Baterai lemah",
                    12.5,
                    DWRITE_FONT_WEIGHT_MEDIUM,
                    (x1 - num.w - 24.0 - x0 - 16.0).max(1.0),
                    false,
                )?;
                self.draw_text(&lbl, x0 + 16.0, cy - lbl.h / 2.0, WHITE, 0.90)
            }
            HudKind::Bluetooth {
                name,
                battery_percent,
            } => {
                let bx = x0 + 23.0;
                let bt = self.path(|s| {
                    // SAFETY: rune Bluetooth vektor klasik.
                    unsafe {
                        s.BeginFigure(
                            Vector2 {
                                X: bx - 2.6,
                                Y: cy - 3.0,
                            },
                            D2D1_FIGURE_BEGIN_HOLLOW,
                        );
                        Self::line(s, bx + 2.6, cy + 2.8);
                        Self::line(s, bx, cy + 5.6);
                        Self::line(s, bx, cy - 5.6);
                        Self::line(s, bx + 2.6, cy - 2.8);
                        Self::line(s, bx - 2.6, cy + 3.0);
                        s.EndFigure(D2D1_FIGURE_END_OPEN);
                    }
                })?;
                let br = self.brush(WHITE, 0.90)?;
                // SAFETY: menggambar rune Bluetooth.
                unsafe { self.dc.DrawGeometry(&bt, &br, 1.5, &stroke) };
                let mut right = x1 - 16.0;
                if let Some(bp) = battery_percent {
                    let ring_cx = x1 - 30.0;
                    self.ring_progress(
                        ring_cx,
                        cy,
                        12.0,
                        2.4,
                        f32::from((*bp).min(100)) / 100.0,
                        APPLE_GREEN,
                        1.0,
                        0.18,
                    )?;
                    let b_txt = self.text(
                        &bp.to_string(),
                        10.5,
                        DWRITE_FONT_WEIGHT_MEDIUM,
                        24.0,
                        false,
                    )?;
                    self.draw_text(
                        &b_txt,
                        ring_cx - b_txt.w / 2.0,
                        cy - b_txt.h / 2.0,
                        WHITE,
                        0.96,
                    )?;
                    right = ring_cx - 20.0;
                }
                let lbl = self.text(
                    name,
                    12.5,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    (right - (x0 + 40.0)).max(1.0),
                    false,
                )?;
                let sub = self.text(
                    "Tersambung",
                    10.5,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    (right - (x0 + 40.0)).max(1.0),
                    false,
                )?;
                let top_t = cy - (lbl.h + sub.h) / 2.0;
                self.draw_text(&lbl, x0 + 40.0, top_t, WHITE, 0.96)?;
                self.draw_text(&sub, x0 + 40.0, top_t + lbl.h, WHITE, 0.60)
            }
            HudKind::CapsLock { on } => {
                let state_txt = if *on { "Aktif" } else { "Mati" };
                let pill = self.text(state_txt, 12.0, DWRITE_FONT_WEIGHT_MEDIUM, 44.0, false)?;
                let px = x1 - 16.0 - pill.w;
                self.draw_text(&pill, px, cy - pill.h / 2.0, WHITE, 0.96)?;
                self.circle(
                    px - 9.0,
                    cy,
                    4.0,
                    if *on { APPLE_GREEN } else { WHITE },
                    if *on { 0.98 } else { 0.35 },
                )?;
                let lbl = self.text(
                    "Caps Lock",
                    12.5,
                    DWRITE_FONT_WEIGHT_MEDIUM,
                    (px - 18.0 - x0 - 16.0).max(1.0),
                    false,
                )?;
                self.draw_text(&lbl, x0 + 16.0, cy - lbl.h / 2.0, WHITE, 0.85)
            }
        }
    }

    fn shelf(&self, model: &Model, frame: SceneFrame, hit: &mut PlayerHit) -> Result<()> {
        if frame.drag_ready || frame.drag_files_over {
            let w = DROP_WIDTH;
            let x0 = (WIN_W - w) / 2.0;
            let x1 = x0 + w;
            let inner = [x0 + 14.0, 14.0, x1 - 14.0, 94.0];
            let bg_a = if frame.drag_files_over { 0.18 } else { 0.07 };
            let bd_a = if frame.drag_files_over { 0.88 } else { 0.32 };
            self.fill_round(inner, 18.0, APPLE_BLUE, bg_a)?;
            self.stroke_round(inner, 18.0, APPLE_BLUE, bd_a, 1.4)?;
            let cx = WIN_W / 2.0;
            self.icon_shelf(cx, 38.0, 1.05, APPLE_SKY, 0.95)?;
            let title = self.text(
                "Lepaskan berkas di sini untuk Rak Drop",
                13.0,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                w - 64.0,
                false,
            )?;
            let sub = self.text(
                "Klik berkas untuk dirangkum oleh GogoJarvis",
                11.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                w - 64.0,
                false,
            )?;
            self.draw_text(&title, cx - title.w / 2.0, 52.0, WHITE, 0.95)?;
            self.draw_text(&sub, cx - sub.w / 2.0, 70.0, WHITE, 0.52)?;
            let (bx, by) = (x1 - 28.0, 26.0);
            let hov = frame.hover_btn == Some(HitAction::ShelfClose);
            self.circle(bx, by, 12.0, WHITE, if hov { 0.25 } else { 0.15 })?;
            self.icon_close_x(bx, by, 3.4, WHITE, 0.92)?;
            hit.buttons
                .push((bx - 12.0, by - 12.0, 24.0, HitAction::ShelfClose));
            return Ok(());
        }

        let x0 = (WIN_W - SHELF_WIDTH) / 2.0;
        let x1 = x0 + SHELF_WIDTH;
        let hdr_bottom = self.ext_header(
            model,
            x0,
            SHELF_WIDTH,
            frame.clock_now,
            frame.battery.filter(|_| model.battery),
            Some(3),
            frame.hover_btn,
            hit,
        )?;
        let hdr_str = if model.shelf.len() > 6 {
            format!(
                "Drop Shelf ({} - scroll untuk lihat semua)",
                model.shelf.len()
            )
        } else {
            format!("Drop Shelf ({})", model.shelf.len())
        };
        let hdr = self.text(&hdr_str, 12.5, DWRITE_FONT_WEIGHT_MEDIUM, 290.0, false)?;
        self.draw_text(&hdr, x0 + 16.0, hdr_bottom + 7.0, WHITE, 0.95)?;

        let (close_cx, close_cy) = (x1 - 28.0, hdr_bottom + 16.0);
        let close_hov = frame.hover_btn == Some(HitAction::ShelfClose);
        self.circle(
            close_cx,
            close_cy,
            12.0,
            WHITE,
            if close_hov { 0.25 } else { 0.15 },
        )?;
        self.icon_close_x(close_cx, close_cy, 3.4, WHITE, 0.92)?;
        hit.buttons.push((
            close_cx - 12.0,
            close_cy - 12.0,
            24.0,
            HitAction::ShelfClose,
        ));

        if model.shelf.is_empty() {
            let empty_t = self.text(
                "Tarik file dari Explorer ke atas pulau.",
                12.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                SHELF_WIDTH - 48.0,
                false,
            )?;
            self.draw_text(
                &empty_t,
                WIN_W / 2.0 - empty_t.w / 2.0,
                hdr_bottom + 50.0,
                WHITE,
                0.60,
            )?;
            return Ok(());
        }

        let total_h = shelf_target_height(model.shelf.len());
        let clr = self.text("Bersihkan", 11.5, DWRITE_FONT_WEIGHT_NORMAL, 80.0, false)?;
        let clr_x = close_cx - 22.0 - clr.w;
        let clr_hov = frame.hover_btn == Some(HitAction::ShelfClear);
        self.draw_text(
            &clr,
            clr_x,
            close_cy - clr.h / 2.0,
            WHITE,
            if clr_hov { 1.0 } else { 0.70 },
        )?;
        hit.rects.push((
            D2D_RECT_F {
                left: clr_x - 6.0,
                top: close_cy - 12.0,
                right: clr_x + clr.w + 6.0,
                bottom: close_cy + 12.0,
            },
            HitAction::ShelfClear,
        ));

        let vp = D2D_RECT_F {
            left: x0 + 14.0,
            top: hdr_bottom + 34.0,
            right: x1 - 14.0,
            bottom: total_h - 12.0,
        };
        let gap = 8.0;
        let tile_w = ((vp.right - vp.left - 8.0) - gap) / 2.0;
        let tile_h = 52.0;
        let rows = model.shelf.len().div_ceil(2);
        let content_h = rows as f32 * tile_h + (rows.saturating_sub(1) as f32) * gap;
        hit.shelf_viewport = Some((vp, content_h));

        // SAFETY: klip grid item agar rapi saat di-scroll dengan roda mouse.
        unsafe {
            self.dc
                .PushAxisAlignedClip(&vp, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE)
        };
        let res = (|| -> Result<()> {
            for (idx, item) in model.shelf.iter().enumerate() {
                let col = idx % 2;
                let row = idx / 2;
                let tx = vp.left + col as f32 * (tile_w + gap);
                let ty = vp.top + row as f32 * (tile_h + gap) - frame.shelf_scroll;
                if ty + tile_h < vp.top || ty > vp.bottom {
                    continue;
                }
                let hov_tile = frame.hover_btn == Some(HitAction::ShelfAsk(idx));
                self.fill_round(
                    [tx, ty, tx + tile_w, ty + tile_h],
                    12.0,
                    WHITE,
                    if hov_tile { 0.15 } else { 0.10 },
                )?;
                let ext = item
                    .path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.chars().take(4).collect::<String>().to_uppercase())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "FILE".into());
                self.fill_round(
                    [tx + 10.0, ty + 12.0, tx + 38.0, ty + 40.0],
                    8.0,
                    WHITE,
                    0.10,
                )?;
                let ext_t = self.text(&ext, 9.0, DWRITE_FONT_WEIGHT_BOLD, 28.0, false)?;
                self.draw_text(
                    &ext_t,
                    tx + 24.0 - ext_t.w / 2.0,
                    ty + 26.0 - ext_t.h / 2.0,
                    APPLE_SKY,
                    0.96,
                )?;
                let name_w = (tile_w - 72.0).max(20.0);
                let nm = self.text(&item.name, 11.5, DWRITE_FONT_WEIGHT_MEDIUM, name_w, false)?;
                let sz = self.text(
                    &item.size_label,
                    10.5,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    name_w,
                    false,
                )?;
                let top_t = ty + (tile_h - (nm.h + sz.h)) / 2.0;
                self.draw_text(&nm, tx + 46.0, top_t, WHITE, 0.95)?;
                self.draw_text(&sz, tx + 46.0, top_t + nm.h, WHITE, 0.60)?;

                let del_cx = tx + tile_w - 16.0;
                let del_cy = ty + 26.0;
                let del_hov = frame.hover_btn == Some(HitAction::ShelfDel(idx));
                self.circle(
                    del_cx,
                    del_cy,
                    10.0,
                    if del_hov { APPLE_RED } else { WHITE },
                    if del_hov { 0.96 } else { 0.15 },
                )?;
                self.icon_close_x(del_cx, del_cy, 3.0, WHITE, 0.94)?;

                if (vp.top..=vp.bottom).contains(&del_cy) {
                    hit.buttons.push((
                        del_cx - 10.0,
                        del_cy - 10.0,
                        20.0,
                        HitAction::ShelfDel(idx),
                    ));
                }
                let vis_t = ty.max(vp.top);
                let vis_b = (ty + tile_h).min(vp.bottom);
                if vis_b > vis_t + 2.0 {
                    hit.rects.push((
                        D2D_RECT_F {
                            left: tx,
                            top: vis_t,
                            right: tx + tile_w,
                            bottom: vis_b,
                        },
                        HitAction::ShelfAsk(idx),
                    ));
                }
            }
            Ok(())
        })();
        // SAFETY: tutup klip viewport Rak Drop.
        unsafe { self.dc.PopAxisAlignedClip() };
        res?;

        let vp_h = vp.bottom - vp.top;
        if content_h > vp_h + 1.0 {
            let max_s = (content_h - vp_h).max(1.0);
            let thumb_h = (vp_h * (vp_h / content_h)).clamp(20.0, vp_h);
            let thumb_y = vp.top + (vp_h - thumb_h) * (frame.shelf_scroll / max_s).clamp(0.0, 1.0);
            self.fill_round(
                [vp.right - 3.0, thumb_y, vp.right, thumb_y + thumb_h],
                1.5,
                WHITE,
                0.28,
            )?;
        }
        Ok(())
    }

    fn draw_inline_volume_bar(
        &self,
        bounds: [f32; 3],
        pct: u8,
        muted: bool,
        font_size: f32,
        icon_scale: f32,
    ) -> Result<()> {
        let [left, right, cy] = bounds;
        self.icon_speaker(left, cy, pct, muted, icon_scale)?;
        let txt_str = if muted {
            "Mute".to_string()
        } else {
            format!("{pct}%")
        };
        let val_t = self.text(
            &txt_str,
            font_size,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            38.0,
            false,
        )?;
        let bar_l = left + 23.0 * icon_scale;
        let bar_r = (right - val_t.w - 5.0).max(bar_l + 10.0);
        let half_h = 1.9;
        self.fill_round(
            [bar_l, cy - half_h, bar_r, cy + half_h],
            half_h,
            WHITE,
            0.17,
        )?;
        if !muted && pct > 0 {
            let frac = f32::from(pct.min(100)) / 100.0;
            let fill_r = (bar_l + (bar_r - bar_l) * frac).clamp(bar_l + 3.6, bar_r);
            self.fill_round(
                [bar_l, cy - half_h, fill_r, cy + half_h],
                half_h,
                COBALT,
                1.0,
            )?;
        }
        self.draw_text(
            &val_t,
            right - val_t.w,
            cy - val_t.h / 2.0,
            if muted { SIGNAL_RED } else { WHITE },
            0.95,
        )
    }

    /// Pemutar mini ringkas: cover kecil, judul · artis (atau lirik transisi halus),
    /// equalizer live aksen album, jam & baterai opsional, serta bar volume inline saat scroll.
    #[allow(clippy::too_many_arguments)]
    fn mini(
        &self,
        np: &NowPlaying,
        label: &MiniLabel,
        w: f32,
        right: MiniRightLayout,
        lyric_anim: (Option<&str>, Option<&str>, f32, f32),
        inline_vol: Option<(u8, bool)>,
        lyric_slot: &mut LayoutSlot,
        show_clock: bool,
        clock_now: DateTime<Local>,
        clock_slot: &mut LayoutSlot,
        battery: Option<BatteryInfo>,
        battery_slot: &mut LayoutSlot,
        time: f32,
    ) -> Result<()> {
        let x0 = (WIN_W - w) / 2.0;
        let x1 = x0 + w;
        let cy = MINI_HEIGHT / 2.0;
        let tile = D2D_RECT_F {
            left: x0 + 8.0,
            top: cy - 11.0,
            right: x0 + 30.0,
            bottom: cy + 11.0,
        };
        if let Some(cover) = self.cover {
            self.draw_cover(cover, tile, 6.0)?;
        } else {
            self.fill_round(
                [tile.left, tile.top, tile.right, tile.bottom],
                6.0,
                WHITE,
                0.12,
            )?;
            self.draw_text(
                &label.note,
                tile.left + (22.0 - label.note.w) / 2.0,
                cy - label.note.h / 2.0,
                WHITE,
                0.7,
            )?;
        }
        let tx = x0 + MINI_LEFT_PAD;
        let content_r = (x1 - right.right_reserve).max(tx + 8.0);
        if let Some((pct, muted)) = inline_vol {
            self.draw_inline_volume_bar([tx, content_r, cy], pct, muted, 11.5, 0.85)?;
        } else {
            let (active_lyric, prev_lyric, ease, dir) = lyric_anim;
            let slide = 9.0 * dir;
            // Beri 2 px kelonggaran kanan agar huruf/elipsis ujung tidak terpotong klip vertikal.
            let text_clip_r = (content_r + 2.0).min(x1 - 4.0).max(tx + 8.0);
            // SAFETY: Push/PopAxisAlignedClip dipasangkan di dalam BeginDraw/EndDraw.
            unsafe {
                self.dc.PushAxisAlignedClip(
                    &D2D_RECT_F {
                        left: tx,
                        top: 2.0,
                        right: text_clip_r,
                        bottom: MINI_HEIGHT - 2.0,
                    },
                    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
            }
            let draw_res = (|| -> Result<()> {
                let max_w = mini_max_text_width_for(right, MINI_LYRIC_MAX_WIDTH);
                if ease < 1.0 {
                    if let Some(prev) = prev_lyric {
                        let prev_t =
                            self.text(prev, 12.5, DWRITE_FONT_WEIGHT_MEDIUM, max_w, false)?;
                        let dy = -slide * ease;
                        self.draw_text(
                            &prev_t,
                            tx,
                            cy - prev_t.h / 2.0 + dy,
                            WHITE,
                            0.94 * (1.0 - ease),
                        )?;
                    } else if active_lyric.is_some() {
                        if let Some(brush) = &label.artist_brush {
                            // SAFETY: brush milik device context ini, masih dipakai oleh layout.
                            unsafe { brush.SetOpacity(self.opacity * (1.0 - ease)) };
                        }
                        let base_a = if np.playing { 1.0 } else { 0.7 };
                        let dy = -slide * ease;
                        self.draw_text(
                            &label.text,
                            tx,
                            cy - label.text.h / 2.0 + dy,
                            WHITE,
                            base_a * (1.0 - ease),
                        )?;
                    }
                }
                if let Some(line) = active_lyric {
                    let lyric = &lyric_slot
                        .get(self.dw, line, 12.5, DWRITE_FONT_WEIGHT_MEDIUM, max_w, false)?
                        .text;
                    let dy = slide * (1.0 - ease);
                    self.draw_text(lyric, tx, cy - lyric.h / 2.0 + dy, WHITE, 0.94 * ease)?;
                } else {
                    if let Some(brush) = &label.artist_brush {
                        // SAFETY: brush milik device context ini, masih dipakai oleh layout.
                        unsafe { brush.SetOpacity(self.opacity * ease) };
                    }
                    let a = (if np.playing { 1.0 } else { 0.7 }) * ease;
                    let dy = if ease < 1.0 {
                        slide * (1.0 - ease)
                    } else {
                        0.0
                    };
                    self.draw_text(&label.text, tx, cy - label.text.h / 2.0 + dy, WHITE, a)?;
                }
                Ok(())
            })();
            // SAFETY: selalu pop clip yang baru dipush di atas.
            unsafe { self.dc.PopAxisAlignedClip() };
            draw_res?;
        }
        if show_clock {
            if let Some(right_offset) = right.clock_right_offset {
                let now_txt = clock_now.format("%H:%M").to_string();
                let clk = &clock_slot
                    .get(
                        self.dw,
                        &now_txt,
                        12.0,
                        DWRITE_FONT_WEIGHT_SEMI_BOLD,
                        56.0,
                        false,
                    )?
                    .text;
                self.draw_text(clk, x1 - right_offset - clk.w, cy - clk.h / 2.0, WHITE, 0.7)?;
            }
        }
        if let (Some(info), Some(batt_offset)) = (battery, right.battery_center_offset) {
            let batt_right = x1 - (batt_offset - 18.0);
            let (pct_txt, col) = info.display();
            let pct = &battery_slot
                .get(
                    self.dw,
                    &pct_txt,
                    11.5,
                    DWRITE_FONT_WEIGHT_MEDIUM,
                    42.0,
                    false,
                )?
                .text;
            self.draw_text(pct, batt_right - pct.w, cy - pct.h / 2.0, col, 0.96)?;
            if info.charging {
                self.icon_bolt(batt_right - pct.w - 6.5, cy, 3.8, col, 0.96)?;
            }
        }
        if let Some(ind_offset) = right.paused_center_offset {
            let accent = if np.accent != 0 {
                np.accent
            } else {
                APPLE_GREEN
            };
            self.icon_waveform(x1 - ind_offset, cy, accent, np.playing, time)?;
        }
        Ok(())
    }

    fn icon_alarm_bell(&self, cx: f32, cy: f32, hex: u32, alpha: f32) -> Result<()> {
        let br = self.brush(hex, alpha)?;
        let stroke = self.stroke()?;
        let bell = self.path(|s| {
            // SAFETY: sink terbuka untuk ikon lonceng alarm.
            unsafe {
                s.BeginFigure(
                    Vector2 {
                        X: cx - 5.2,
                        Y: cy + 3.2,
                    },
                    D2D1_FIGURE_BEGIN_FILLED,
                );
                Self::line(s, cx - 3.8, cy - 0.5);
                s.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                    point1: Vector2 {
                        X: cx - 3.5,
                        Y: cy - 5.5,
                    },
                    point2: Vector2 { X: cx, Y: cy - 5.8 },
                });
                s.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT {
                    point1: Vector2 {
                        X: cx + 3.5,
                        Y: cy - 5.5,
                    },
                    point2: Vector2 {
                        X: cx + 3.8,
                        Y: cy - 0.5,
                    },
                });
                Self::line(s, cx + 5.2, cy + 3.2);
                s.EndFigure(D2D1_FIGURE_END_CLOSED);
            }
        })?;
        // SAFETY: menggambar di dalam BeginDraw/EndDraw.
        unsafe {
            self.dc.FillGeometry(&bell, &br, None);
            self.dc.DrawLine(
                Vector2 {
                    X: cx - 1.6,
                    Y: cy + 4.8,
                },
                Vector2 {
                    X: cx + 1.6,
                    Y: cy + 4.8,
                },
                &br,
                1.8,
                &stroke,
            );
            self.dc.DrawLine(
                Vector2 { X: cx, Y: cy - 7.4 },
                Vector2 { X: cx, Y: cy - 5.6 },
                &br,
                1.8,
                &stroke,
            );
        }
        Ok(())
    }

    /// Kartu alarm berbunyi di Dynamic Island: ikon berdenyut, penghitung 1/5..5/5,
    /// teks pengingat, dan tombol Hentikan yang langsung membungkam alarm.
    fn alarm_card(
        &self,
        model: &Model,
        alarm: &AlarmRinging,
        frame: SceneFrame,
        hit: &mut PlayerHit,
    ) -> Result<f32> {
        let x0 = (WIN_W - NOTIFY_WIDTH) / 2.0;
        let x1 = x0 + NOTIFY_WIDTH;
        let hdr_bottom = self.ext_header(
            model,
            x0,
            NOTIFY_WIDTH,
            frame.clock_now,
            frame.battery.filter(|_| model.battery),
            None,
            frame.hover_btn,
            hit,
        )?;
        let (pad, top, tile) = (16.0, hdr_bottom + 4.0, 36.0);
        let pulse = wave(frame.time, 0.9, 0.0);

        self.fill_round(
            [x0 + pad, top + 2.0, x0 + pad + tile, top + 2.0 + tile],
            11.0,
            SIGNAL_RED,
            0.18 + 0.16 * pulse,
        )?;
        self.icon_alarm_bell(
            x0 + pad + tile / 2.0,
            top + 2.0 + tile / 2.0,
            APPLE_AMBER,
            0.85 + 0.15 * pulse,
        )?;

        let tx = x0 + pad + tile + 12.0;
        let full_w = (x1 - pad - tx).max(1.0);
        let step_txt = format!("{}/{}", alarm.attempt, alarm.total);
        let step_lbl = self.text(&step_txt, 11.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 48.0, false)?;
        self.draw_text(&step_lbl, x1 - pad - step_lbl.w, top, WHITE, 0.55)?;

        let title_w = (full_w - step_lbl.w - 8.0).max(1.0);
        let title = self.text(
            &alarm.title,
            11.5,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            title_w,
            false,
        )?;
        self.draw_text(&title, tx, top, APPLE_AMBER, 0.96)?;

        let mut y = top + title.h + 2.0;
        let body_txt = truncate_preview(&alarm.body, 110);
        let body = self.text(&body_txt, 13.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, full_w, true)?;
        self.draw_text(&body, tx, y, WHITE, 1.0)?;
        y += body.h.min(40.0) + 10.0;

        let stop_label = if alarm.en { "Stop" } else { "Hentikan" };
        let t = self.text(stop_label, 12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, 120.0, false)?;
        let (bw, bh) = (t.w + 28.0, 26.0);
        let rect = [tx, y, tx + bw, y + bh];
        let hovered = frame.hover_btn == Some(HitAction::AlarmStop);
        self.fill_round(rect, bh / 2.0, SIGNAL_RED, if hovered { 0.88 } else { 1.0 })?;
        self.draw_text(&t, tx + 14.0, y + (bh - t.h) / 2.0, WHITE, 1.0)?;
        hit.rects.push((
            D2D_RECT_F {
                left: rect[0],
                top: rect[1],
                right: rect[2],
                bottom: rect[3],
            },
            HitAction::AlarmStop,
        ));
        y += bh;
        Ok((y + 12.0).max(top + tile + 14.0).ceil())
    }

    /// Banner notifikasi Windows di Dynamic Island: badge aplikasi, nama + jam, tombol tutup,
    /// judul, dan isi (klik isi membuka jendela sumber notifikasi).
    fn notify(
        &self,
        scene: &mut Scene,
        notif: &NotificationBanner,
        frame: SceneFrame,
        hit: &mut PlayerHit,
    ) -> Result<f32> {
        let model = scene.model.clone();
        let x0 = (WIN_W - NOTIFY_WIDTH) / 2.0;
        let x1 = x0 + NOTIFY_WIDTH;
        let hdr_bottom = self.ext_header(
            &model,
            x0,
            NOTIFY_WIDTH,
            frame.clock_now,
            frame.battery.filter(|_| model.battery),
            None,
            frame.hover_btn,
            hit,
        )?;
        let layouts = &mut scene.text;
        let (pad, top) = (16.0, hdr_bottom + 4.0);
        let tile = 36.0;

        self.fill_round(
            [x0 + pad, top + 2.0, x0 + pad + tile, top + 2.0 + tile],
            11.0,
            WHITE,
            0.1,
        )?;
        if let Some(icon) = self.icon {
            let inset = 4.0;
            self.draw_cover(
                icon,
                D2D_RECT_F {
                    left: x0 + pad + inset,
                    top: top + 2.0 + inset,
                    right: x0 + pad + tile - inset,
                    bottom: top + 2.0 + tile - inset,
                },
                6.0,
            )?;
        } else if let Some(kind) =
            classify_system_notify_icon(&notif.primary_id, &notif.app, &notif.title, &notif.body)
        {
            self.draw_system_notify_icon(x0 + pad + tile / 2.0, top + 2.0 + tile / 2.0, kind)?;
        } else {
            let initial = notif
                .app
                .chars()
                .find(|c| c.is_alphanumeric())
                .map(|c| c.to_uppercase().to_string())
                .unwrap_or_else(|| "!".into());
            let badge = &layouts
                .notify_badge
                .get(
                    self.dw,
                    &initial,
                    16.0,
                    DWRITE_FONT_WEIGHT_BOLD,
                    tile,
                    false,
                )?
                .text;
            self.draw_text(
                badge,
                x0 + pad + (tile - badge.w) / 2.0,
                top + 2.0 + (tile - badge.h) / 2.0,
                WHITE,
                0.85,
            )?;
        }

        let (close_cx, close_cy) = (x1 - pad - 10.0, top + 9.0);
        let close_hov = frame.hover_btn == Some(HitAction::NotifyClose);
        self.circle(
            close_cx,
            close_cy,
            10.0,
            WHITE,
            if close_hov { 0.22 } else { 0.10 },
        )?;
        self.icon_close_x(
            close_cx,
            close_cy,
            3.2,
            WHITE,
            if close_hov { 0.96 } else { 0.68 },
        )?;
        hit.buttons.push((
            close_cx - 10.0,
            close_cy - 10.0,
            20.0,
            HitAction::NotifyClose,
        ));

        let right_edge = close_cx - 16.0;
        let tx = x0 + pad + tile + 12.0;
        let tw = (right_edge - tx).max(1.0);

        let app_lbl = &layouts
            .notify_app
            .get(
                self.dw,
                &notif.app,
                11.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                tw,
                false,
            )?
            .text;
        self.draw_text(app_lbl, tx, top, WHITE, 0.6)?;

        let full_w = (x1 - pad - tx).max(1.0);
        let mut y = top + app_lbl.h + 2.0;
        let title = &layouts
            .notify_title
            .get(
                self.dw,
                &notif.title,
                13.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                full_w,
                false,
            )?
            .text;
        self.draw_text(title, tx, y, WHITE, 1.0)?;
        y += title.h;

        if !notif.body.is_empty() {
            y += 2.0;
            let body_txt = truncate_preview(&notif.body, 110);
            let body = &layouts
                .notify_body
                .get(
                    self.dw,
                    &body_txt,
                    12.5,
                    DWRITE_FONT_WEIGHT_NORMAL,
                    full_w,
                    true,
                )?
                .text;
            self.draw_text(body, tx, y, WHITE, 0.72)?;
            y += body.h.min(40.0);
        }

        Ok((y + 12.0).max(top + tile + 14.0).ceil())
    }

    /// Kartu "Update tersedia": maskot Jarvis, versi baru, lalu tombol Pasang (Cobalt) dan Nanti.
    fn update_card(
        &self,
        model: &Model,
        notice: &UpdateNotice,
        frame: SceneFrame,
        hit: &mut PlayerHit,
    ) -> Result<f32> {
        let UpdateNotice::Available { version, current } = notice else {
            return Ok(62.0);
        };
        let x0 = (WIN_W - NOTIFY_WIDTH) / 2.0;
        let x1 = x0 + NOTIFY_WIDTH;
        let hdr_bottom = self.ext_header(
            model,
            x0,
            NOTIFY_WIDTH,
            frame.clock_now,
            frame.battery.filter(|_| model.battery),
            None,
            frame.hover_btn,
            hit,
        )?;
        let (pad, top, tile) = (16.0, hdr_bottom + 4.0, 36.0);

        // Badge: maskot Gogo-Sprout diam.
        self.mascot(
            &mascot::preset(Mood::Idle),
            x0 + pad + tile / 2.0,
            top + 2.0 + tile / 2.0,
            tile,
            1.0,
        )?;

        let tx = x0 + pad + tile + 12.0;
        let tw = (x1 - pad - tx).max(1.0);
        let app = self.text("GogoJarvis", 11.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, tw, false)?;
        self.draw_text(&app, tx, top, WHITE, 0.6)?;
        let mut y = top + app.h + 1.0;
        let title = self.text(
            &crate::i18n::fill(model.language, "island_update", "{version}", version),
            13.5,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            tw,
            false,
        )?;
        self.draw_text(&title, tx, y, WHITE, 1.0)?;
        y += title.h + 1.0;
        let body = self.text(
            &crate::i18n::fill(model.language, "island_update_body", "{version}", current),
            12.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            tw,
            true,
        )?;
        self.draw_text(&body, tx, y, WHITE, 0.6)?;
        y += body.h.min(40.0) + 10.0;

        let mut bx = tx;
        for (label, action, primary) in [
            (
                crate::i18n::text(model.language, "island_install"),
                HitAction::UpdateInstall,
                true,
            ),
            (
                crate::i18n::text(model.language, "island_later"),
                HitAction::UpdateLater,
                false,
            ),
        ] {
            let t = self.text(label, 12.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, 120.0, false)?;
            let (bw, bh) = (t.w + 28.0, 26.0);
            let rect = [bx, y, bx + bw, y + bh];
            let hovered = frame.hover_btn == Some(action);
            if primary {
                self.fill_round(
                    rect,
                    bh / 2.0,
                    COBALT_PILL,
                    if hovered { 0.88 } else { 1.0 },
                )?;
                self.draw_text(&t, bx + 14.0, y + (bh - t.h) / 2.0, WHITE, 1.0)?;
            } else {
                self.fill_round(rect, bh / 2.0, WHITE, if hovered { 0.16 } else { 0.1 })?;
                self.draw_text(&t, bx + 14.0, y + (bh - t.h) / 2.0, WHITE, 0.92)?;
            }
            hit.rects.push((
                D2D_RECT_F {
                    left: rect[0],
                    top: rect[1],
                    right: rect[2],
                    bottom: rect[3],
                },
                action,
            ));
            bx += bw + 8.0;
        }
        y += 26.0;
        Ok((y + 14.0).max(top + tile + 14.0).ceil())
    }

    /// Satu baris kabar pembaruan (36 px): ikon cincin, teks, dan bilah unduh Cobalt.
    fn update_line(&self, notice: &UpdateNotice) -> Result<()> {
        let w = update_line_width(notice);
        let x0 = (WIN_W - w) / 2.0;
        let x1 = x0 + w;
        let cy = MINI_HEIGHT / 2.0;
        let lang = crate::i18n::ui_language();
        let (label, done, failed) = match notice {
            UpdateNotice::Downloading { version, .. } => (
                crate::i18n::fill(lang, "island_downloading", "{version}", version),
                false,
                false,
            ),
            UpdateNotice::Installing { .. } => (
                crate::i18n::text(lang, "island_installing").to_string(),
                false,
                false,
            ),
            UpdateNotice::Done { version } => (
                crate::i18n::fill(lang, "island_updated", "{version}", version),
                true,
                false,
            ),
            UpdateNotice::Failed => (
                crate::i18n::text(lang, "island_update_failed").to_string(),
                false,
                true,
            ),
            UpdateNotice::Available { version, .. } => (
                crate::i18n::fill(lang, "island_update", "{version}", version),
                false,
                false,
            ),
        };
        self.update_icon(x0 + 21.0, cy, done, failed)?;

        let mut right = x1 - 16.0;
        if let UpdateNotice::Downloading {
            percent: Some(pct), ..
        } = notice
        {
            let pct = (*pct).min(100);
            let num = self.text(
                &pct.to_string(),
                12.5,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                30.0,
                false,
            )?;
            self.draw_text(&num, right - num.w, cy - num.h / 2.0, WHITE, 0.6)?;
            right -= 30.0 + 8.0;
            let bar_l = right - 64.0;
            self.fill_round([bar_l, cy - 2.0, right, cy + 2.0], 2.0, WHITE, 0.16)?;
            if pct > 0 {
                let fill = bar_l + 64.0 * f32::from(pct) / 100.0;
                self.fill_round(
                    [bar_l, cy - 2.0, fill.max(bar_l + 4.0), cy + 2.0],
                    2.0,
                    COBALT,
                    1.0,
                )?;
            }
            right = bar_l - 10.0;
        }
        let tx = x0 + 38.0;
        let text = self.text(
            &label,
            13.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            (right - tx).max(1.0),
            false,
        )?;
        self.draw_text(
            &text,
            tx,
            cy - text.h / 2.0,
            WHITE,
            if failed { 0.6 } else { 1.0 },
        )
    }

    /// Cincin kecil Cobalt dengan panah naik (atau centang saat selesai); abu saat gagal.
    fn update_icon(&self, cx: f32, cy: f32, done: bool, failed: bool) -> Result<()> {
        let r = 7.6;
        let stroke = self.stroke()?;
        let ring = if failed {
            self.brush(WHITE, 0.35)?
        } else {
            self.brush(COBALT, 1.0)?
        };
        let ink = self.brush(WHITE, if failed { 0.6 } else { 1.0 })?;
        let glyph = self.path(|s| {
            // SAFETY: sink terbuka.
            unsafe {
                if done {
                    s.BeginFigure(
                        Vector2 {
                            X: cx - 3.2,
                            Y: cy + 0.2,
                        },
                        D2D1_FIGURE_BEGIN_HOLLOW,
                    );
                    Self::line(s, cx - 1.0, cy + 2.4);
                    Self::line(s, cx + 3.2, cy - 2.2);
                    s.EndFigure(D2D1_FIGURE_END_OPEN);
                } else {
                    s.BeginFigure(Vector2 { X: cx, Y: cy + 3.6 }, D2D1_FIGURE_BEGIN_HOLLOW);
                    Self::line(s, cx, cy - 3.4);
                    s.EndFigure(D2D1_FIGURE_END_OPEN);
                    s.BeginFigure(
                        Vector2 {
                            X: cx - 3.0,
                            Y: cy - 0.6,
                        },
                        D2D1_FIGURE_BEGIN_HOLLOW,
                    );
                    Self::line(s, cx, cy - 3.6);
                    Self::line(s, cx + 3.0, cy - 0.6);
                    s.EndFigure(D2D1_FIGURE_END_OPEN);
                }
            }
        })?;
        // SAFETY: menggambar di dalam BeginDraw/EndDraw.
        unsafe {
            self.dc.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: cx, Y: cy },
                    radiusX: r,
                    radiusY: r,
                },
                &ring,
                1.8,
                &stroke,
            );
            self.dc.DrawGeometry(&glyph, &ink, 1.8, &stroke);
        }
        Ok(())
    }

    fn draw_cover(&self, cover: &ID2D1Bitmap1, tile: D2D_RECT_F, radius: f32) -> Result<()> {
        // SAFETY: bitmap dan geometri hidup hingga layer dilepas di dalam BeginDraw/EndDraw.
        unsafe {
            let round =
                self.dc
                    .GetFactory()?
                    .CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT {
                        rect: tile,
                        radiusX: radius,
                        radiusY: radius,
                    })?;
            let mut layer = D2D1_LAYER_PARAMETERS1 {
                contentBounds: tile,
                geometricMask: std::mem::ManuallyDrop::new(Some(round.cast()?)),
                maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                maskTransform: Matrix3x2::identity(),
                opacity: 1.0,
                ..Default::default()
            };
            self.dc.PushLayer(&layer, None::<&ID2D1Layer>);
            self.dc.DrawBitmap(
                cover,
                Some(&tile),
                self.opacity,
                D2D1_INTERPOLATION_MODE_LINEAR,
                None,
                None,
            );
            self.dc.PopLayer();
            std::mem::ManuallyDrop::drop(&mut layer.geometricMask);
        }
        Ok(())
    }

    /// Pemutar diperluas bergaya Apple Music: header Smart Stack di atas, baris lagu,
    /// seek bar putih, transport terpusat + AirPlay, atau halaman Stack 1–3.
    #[allow(clippy::too_many_arguments)]
    fn player(
        &self,
        model: &Model,
        np: &NowPlaying,
        frame: SceneFrame,
        has_lyrics: bool,
        lyric_win: Option<LyricWindow<'_>>,
        prev_lyrics: PrevLyrics<'_>,
        output_devices: &[crate::audio_out::AudioDevice],
        hw: &crate::hw_monitor::HwSnapshot,
        hit: &mut PlayerHit,
    ) -> Result<()> {
        let x0 = (WIN_W - PLAYER_WIDTH) / 2.0;
        let x1 = x0 + PLAYER_WIDTH;
        let hdr_bottom = self.ext_header(
            model,
            x0,
            PLAYER_WIDTH,
            frame.clock_now,
            frame.battery.filter(|_| model.battery),
            Some(frame.stack_page),
            frame.hover_btn,
            hit,
        )?;
        match frame.stack_page {
            1 => {
                return self.pomodoro_body(model, x0, PLAYER_WIDTH, hdr_bottom + 4.0, frame, hit);
            }
            2 => {
                return self.timer_sw_page(model, x0, PLAYER_WIDTH, 70.0, frame.hover_btn, hit);
            }
            3 => {
                return self.shelf_page(model, x0, PLAYER_WIDTH, 70.0, frame.hover_btn, hit);
            }
            4 => {
                return self.hw_monitor_page(model, hw, x0, PLAYER_WIDTH, hdr_bottom + 4.0);
            }
            _ => {}
        }

        let (pos, lyrics_enabled, show_output_menu, hover_btn, time) = (
            frame.media_position,
            frame.lyrics_enabled,
            frame.show_output_menu,
            frame.hover_btn,
            frame.time,
        );
        let (pad, top) = (16.0, hdr_bottom + 6.0);
        let accent = if np.accent != 0 { np.accent } else { COBALT };

        // Baris 1: sampul 44x44 + judul / artis (sumber) + spektrum 5 batang kanan.
        let tile = D2D_RECT_F {
            left: x0 + pad,
            top,
            right: x0 + pad + 44.0,
            bottom: top + 44.0,
        };
        if let Some(cover) = self.cover {
            self.draw_cover(cover, tile, 12.0)?;
        } else {
            self.fill_round(
                [tile.left, tile.top, tile.right, tile.bottom],
                12.0,
                WHITE,
                0.12,
            )?;
            let note = self.text("♪", 20.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 44.0, false)?;
            self.draw_text(
                &note,
                tile.left + (44.0 - note.w) / 2.0,
                tile.top + (44.0 - note.h) / 2.0,
                WHITE,
                0.7,
            )?;
        }

        self.icon_waveform_5(x1 - pad - 10.0, top + 22.0, accent, np.playing, time)?;

        let tx = x0 + pad + 56.0;
        let tw = (x1 - pad - 28.0 - tx).max(24.0);
        let title = self.text(&np.title, 14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, tw, false)?;
        let sub_str = if np.artist.is_empty() {
            np.source.clone()
        } else if np.source.is_empty() {
            np.artist.clone()
        } else {
            format!("{} ({})", np.artist, np.source)
        };
        let sub = self.text(&sub_str, 12.0, DWRITE_FONT_WEIGHT_NORMAL, tw, false)?;
        let block = title.h + sub.h;
        let ty = top + (44.0 - block) / 2.0;
        self.draw_text(&title, tx, ty, WHITE, 1.0)?;
        self.draw_text(&sub, tx, ty + title.h, WHITE, 0.65)?;

        // Baris 2: elapsed -- seek bar putih -- -remaining.
        let seek_y = 86.0;
        let clock = |ms: u64| format!("{}:{:02}", ms / 60_000, ms / 1000 % 60);
        let pos_str = if np.duration_ms > 0 {
            clock(pos)
        } else {
            "0:00".to_string()
        };
        let rem_str = if np.duration_ms > 0 {
            format!("-{}", clock(np.duration_ms.saturating_sub(pos)))
        } else {
            "-0:00".to_string()
        };
        let a = self.text(&pos_str, 11.5, DWRITE_FONT_WEIGHT_NORMAL, 56.0, false)?;
        let b = self.text(&rem_str, 11.5, DWRITE_FONT_WEIGHT_NORMAL, 64.0, false)?;
        self.draw_text(&a, x0 + pad, seek_y, WHITE, 0.65)?;
        self.draw_text(&b, x1 - pad - b.w, seek_y, WHITE, 0.65)?;
        let (l, r) = (x0 + pad + a.w + 8.0, x1 - pad - b.w - 8.0);
        let mid = seek_y + a.h / 2.0;
        if np.duration_ms > 0 && np.can_seek && r > l {
            hit.seek_area = Some((
                D2D_RECT_F {
                    left: l,
                    right: r,
                    top: mid - 8.0,
                    bottom: mid + 8.0,
                },
                np.duration_ms,
            ));
        }
        self.fill_round([l, mid - 3.0, r, mid + 3.0], 3.0, WHITE, 0.20)?;
        let frac = if np.duration_ms > 0 {
            (pos as f32 / np.duration_ms as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        if frac > 0.0 {
            self.fill_round(
                [l, mid - 3.0, (l + (r - l) * frac).max(l + 6.0), mid + 3.0],
                3.0,
                WHITE,
                1.0,
            )?;
        }

        // Baris 3: AirPlay kiri + transport terpusat + tombol Lirik & Pengaturan kanan.
        let ctrl_cy = 128.0;
        let air_cx = x0 + pad + 16.0;
        let air_hov = hover_btn == Some(HitAction::OutputMenu);
        if air_hov {
            self.circle(air_cx, ctrl_cy, 16.0, WHITE, 0.15)?;
        }
        let stroke = self.stroke()?;
        let air_br = self.brush(
            if show_output_menu { COBALT } else { WHITE },
            if show_output_menu { 1.0 } else { 0.80 },
        )?;
        let air_tri = self.path(|s| {
            // SAFETY: ikon AirPlay (segitiga bawah + layar tipis).
            unsafe {
                s.BeginFigure(
                    Vector2 {
                        X: air_cx,
                        Y: ctrl_cy + 1.5,
                    },
                    D2D1_FIGURE_BEGIN_FILLED,
                );
                Self::line(s, air_cx + 4.2, ctrl_cy + 6.0);
                Self::line(s, air_cx - 4.2, ctrl_cy + 6.0);
                s.EndFigure(D2D1_FIGURE_END_CLOSED);
            }
        })?;
        // SAFETY: menggambar ikon AirPlay.
        unsafe {
            self.dc.FillGeometry(&air_tri, &air_br, None);
            let screen = self.path(|s| {
                s.BeginFigure(
                    Vector2 {
                        X: air_cx - 4.8,
                        Y: ctrl_cy + 3.2,
                    },
                    D2D1_FIGURE_BEGIN_HOLLOW,
                );
                Self::line(s, air_cx - 6.8, ctrl_cy + 3.2);
                Self::line(s, air_cx - 6.8, ctrl_cy - 5.2);
                Self::line(s, air_cx + 6.8, ctrl_cy - 5.2);
                Self::line(s, air_cx + 6.8, ctrl_cy + 3.2);
                Self::line(s, air_cx + 4.8, ctrl_cy + 3.2);
                s.EndFigure(D2D1_FIGURE_END_OPEN);
            })?;
            self.dc.DrawGeometry(&screen, &air_br, 1.5, &stroke);
        }
        hit.buttons
            .push((air_cx - 16.0, ctrl_cy - 16.0, 32.0, HitAction::OutputMenu));

        if let Some((pct, muted)) = frame.inline_vol {
            // Tempatkan pil volume di ruang kosong antara AirPlay (x0+48) dan Prev (x0+134) agar
            // tidak menutupi kontrol Smart Stack di header atas maupun tombol transport.
            let vx0 = air_cx + 20.0;
            let vx1 = vx0 + 78.0;
            let rect = [vx0, ctrl_cy - 10.0, vx1, ctrl_cy + 10.0];
            self.fill_round(rect, 10.0, WHITE, 0.10)?;
            self.draw_inline_volume_bar([vx0 + 7.0, vx1 - 7.0, ctrl_cy], pct, muted, 10.0, 0.72)?;
        }

        let mid_x = WIN_W / 2.0;
        let transports = [
            (mid_x - 48.0, 16.0, HitAction::MediaPrev),
            (mid_x, 18.0, HitAction::MediaToggle),
            (mid_x + 48.0, 16.0, HitAction::MediaNext),
        ];
        for (cx, rad, action) in transports {
            let hovered = hover_btn == Some(action);
            if hovered {
                self.circle(cx, ctrl_cy, rad, WHITE, 0.15)?;
            }
            let ink = self.brush(WHITE, 1.0)?;
            let icon = self.path(|s| {
                let tri = |s: &ID2D1GeometrySink, pts: [(f32, f32); 3]| {
                    // SAFETY: sink terbuka.
                    unsafe {
                        s.BeginFigure(
                            Vector2 {
                                X: pts[0].0,
                                Y: pts[0].1,
                            },
                            D2D1_FIGURE_BEGIN_FILLED,
                        );
                        Self::line(s, pts[1].0, pts[1].1);
                        Self::line(s, pts[2].0, pts[2].1);
                        s.EndFigure(D2D1_FIGURE_END_CLOSED);
                    }
                };
                let bar = |s: &ID2D1GeometrySink, lx: f32, w: f32, hh: f32| {
                    // SAFETY: sink terbuka.
                    unsafe {
                        s.BeginFigure(
                            Vector2 {
                                X: lx,
                                Y: ctrl_cy - hh,
                            },
                            D2D1_FIGURE_BEGIN_FILLED,
                        );
                        Self::line(s, lx + w, ctrl_cy - hh);
                        Self::line(s, lx + w, ctrl_cy + hh);
                        Self::line(s, lx, ctrl_cy + hh);
                        s.EndFigure(D2D1_FIGURE_END_CLOSED);
                    }
                };
                match action {
                    HitAction::MediaPrev => {
                        bar(s, cx - 6.0, 2.0, 6.0);
                        tri(
                            s,
                            [
                                (cx + 6.0, ctrl_cy - 6.0),
                                (cx + 6.0, ctrl_cy + 6.0),
                                (cx - 3.0, ctrl_cy),
                            ],
                        );
                    }
                    HitAction::MediaNext => {
                        bar(s, cx + 4.0, 2.0, 6.0);
                        tri(
                            s,
                            [
                                (cx - 6.0, ctrl_cy - 6.0),
                                (cx - 6.0, ctrl_cy + 6.0),
                                (cx + 3.0, ctrl_cy),
                            ],
                        );
                    }
                    _ if np.playing => {
                        bar(s, cx - 5.0, 3.2, 6.2);
                        bar(s, cx + 1.8, 3.2, 6.2);
                    }
                    _ => tri(
                        s,
                        [
                            (cx - 4.0, ctrl_cy - 6.5),
                            (cx - 4.0, ctrl_cy + 6.5),
                            (cx + 6.8, ctrl_cy),
                        ],
                    ),
                }
            })?;
            // SAFETY: menggambar di dalam BeginDraw/EndDraw.
            unsafe { self.dc.FillGeometry(&icon, &ink, None) };
            hit.buttons
                .push((cx - rad, ctrl_cy - rad, rad * 2.0, action));
        }

        // Kanan: On/Off Lirik (nonaktif di YouTube) + Pengaturan.
        let set_cx = x1 - pad - 16.0;
        let lyr_cx = set_cx - 36.0;
        let is_yt = np.source.to_ascii_lowercase().contains("youtube");
        if is_yt {
            self.icon_lyrics(lyr_cx, ctrl_cy, WHITE, 0.30)?;
        } else {
            let lyr_hov = hover_btn == Some(HitAction::PlayerLyricsToggle);
            if lyrics_enabled {
                self.circle(
                    lyr_cx,
                    ctrl_cy,
                    16.0,
                    WHITE,
                    if lyr_hov { 0.25 } else { 0.15 },
                )?;
                self.icon_lyrics(lyr_cx, ctrl_cy, WHITE, 1.0)?;
            } else {
                if lyr_hov {
                    self.circle(lyr_cx, ctrl_cy, 16.0, WHITE, 0.15)?;
                }
                self.icon_lyrics(lyr_cx, ctrl_cy, WHITE, if lyr_hov { 1.0 } else { 0.55 })?;
            }
            hit.buttons.push((
                lyr_cx - 16.0,
                ctrl_cy - 16.0,
                32.0,
                HitAction::PlayerLyricsToggle,
            ));
        }

        let set_hov = hover_btn == Some(HitAction::HubSettings);
        if set_hov {
            self.circle(set_cx, ctrl_cy, 16.0, WHITE, 0.15)?;
        }
        self.icon_gear(
            set_cx,
            ctrl_cy,
            6.2,
            WHITE,
            if set_hov { 1.0 } else { 0.80 },
        )?;
        hit.buttons
            .push((set_cx - 16.0, ctrl_cy - 16.0, 32.0, HitAction::HubSettings));

        let mut next_y = 154.0;
        if show_output_menu {
            self.fill_round([x0 + pad, next_y, x1 - pad, next_y + 0.8], 0.4, WHITE, 0.10)?;
            let out_cy = next_y + 18.0;
            let active_name = output_devices
                .iter()
                .find(|d| d.is_default)
                .map_or("Speaker Default", |d| d.name.as_str());
            let sw_txt = self.text("Ganti Output", 11.5, DWRITE_FONT_WEIGHT_MEDIUM, 92.0, false)?;
            let sw_x = x1 - pad - sw_txt.w;
            let sw_hov = hover_btn == Some(HitAction::OutputCycle);
            self.draw_text(
                &sw_txt,
                sw_x,
                out_cy - sw_txt.h / 2.0,
                COBALT,
                if sw_hov { 1.0 } else { 0.92 },
            )?;
            hit.rects.push((
                D2D_RECT_F {
                    left: sw_x - 6.0,
                    top: out_cy - 12.0,
                    right: x1 - pad + 4.0,
                    bottom: out_cy + 12.0,
                },
                HitAction::OutputCycle,
            ));
            let dev_lbl = self.text(
                active_name,
                11.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                (sw_x - 10.0 - (x0 + pad)).max(24.0),
                false,
            )?;
            self.draw_text(&dev_lbl, x0 + pad, out_cy - dev_lbl.h / 2.0, WHITE, 0.85)?;
            next_y += 34.0;
        }

        if has_lyrics {
            self.fill_round([x0 + pad, next_y, x1 - pad, next_y + 0.8], 0.4, WHITE, 0.10)?;
            let lw = (x1 - x0 - pad * 2.0).max(40.0);
            let ease = frame.lyric_ease;
            let dir = frame.lyric_dir;
            let prev = prev_lyrics;
            // SAFETY: klip panel lirik agar animasi geser naik/turun ala Apple Music tetap bersih.
            unsafe {
                self.dc.PushAxisAlignedClip(
                    &D2D_RECT_F {
                        left: x0 + pad,
                        top: next_y + 2.0,
                        right: x1 - pad,
                        bottom: next_y + 52.0,
                    },
                    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
                );
            }
            let draw_res = (|| -> Result<()> {
                if dir >= 0.0 {
                    let new_cur_idx = lyric_win.map(|(idx, _, _, _)| idx);
                    let promoted = prev.next_idx.is_some() && prev.next_idx == new_cur_idx;
                    if ease < 1.0 {
                        if let Some(p_cur) = prev.cur {
                            let pt =
                                self.text(p_cur, 11.5, DWRITE_FONT_WEIGHT_SEMI_BOLD, lw, false)?;
                            self.draw_text(
                                &pt,
                                x0 + (PLAYER_WIDTH - pt.w) / 2.0,
                                next_y + 10.0 - 18.0 * ease,
                                WHITE,
                                0.98 * (1.0 - ease),
                            )?;
                        } else if lyric_win.is_some() {
                            let idle =
                                self.text("♪ …", 11.5, DWRITE_FONT_WEIGHT_NORMAL, lw, false)?;
                            self.draw_text(
                                &idle,
                                x0 + (PLAYER_WIDTH - idle.w) / 2.0,
                                next_y + 16.0 - 12.0 * ease,
                                WHITE,
                                0.45 * (1.0 - ease),
                            )?;
                        }
                        if !promoted && lyric_win.is_some() {
                            if let Some(pn) = prev.next {
                                let pnt =
                                    self.text(pn, 11.5, DWRITE_FONT_WEIGHT_NORMAL, lw, false)?;
                                self.draw_text(
                                    &pnt,
                                    x0 + (PLAYER_WIDTH - pnt.w) / 2.0,
                                    next_y + 28.0 - 14.0 * ease,
                                    WHITE,
                                    0.45 * (1.0 - ease),
                                )?;
                            }
                        }
                    }
                    if let Some((_idx, _prev, cur, next)) = lyric_win {
                        let cur_alpha = if ease < 1.0 && !promoted {
                            0.98 * ease
                        } else {
                            0.45 + 0.53 * ease
                        };
                        let ct = self.text(cur, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, lw, false)?;
                        self.draw_text(
                            &ct,
                            x0 + (PLAYER_WIDTH - ct.w) / 2.0,
                            next_y + 28.0 - 18.0 * ease,
                            WHITE,
                            cur_alpha,
                        )?;
                        if let Some((_n_idx, n_txt)) = next {
                            let nt =
                                self.text(n_txt, 11.5, DWRITE_FONT_WEIGHT_NORMAL, lw, false)?;
                            self.draw_text(
                                &nt,
                                x0 + (PLAYER_WIDTH - nt.w) / 2.0,
                                next_y + 44.0 - 16.0 * ease,
                                WHITE,
                                0.45 * ease,
                            )?;
                        }
                    } else {
                        if ease < 1.0 {
                            if let Some(pn) = prev.next {
                                let pnt =
                                    self.text(pn, 11.5, DWRITE_FONT_WEIGHT_NORMAL, lw, false)?;
                                self.draw_text(
                                    &pnt,
                                    x0 + (PLAYER_WIDTH - pnt.w) / 2.0,
                                    next_y + 28.0 - 14.0 * ease,
                                    WHITE,
                                    0.45 * (1.0 - ease),
                                )?;
                            }
                        }
                        let idle = self.text("♪ …", 11.5, DWRITE_FONT_WEIGHT_NORMAL, lw, false)?;
                        self.draw_text(
                            &idle,
                            x0 + (PLAYER_WIDTH - idle.w) / 2.0,
                            next_y + 16.0 + 6.0 * (1.0 - ease),
                            WHITE,
                            0.45 * ease,
                        )?;
                    }
                } else {
                    // Seek mundur: baris meluncur halus ke bawah.
                    let new_next_idx = lyric_win.and_then(|(_, _, _, next)| next.map(|(i, _)| i));
                    let prev_became_next = prev.cur_idx.is_some() && prev.cur_idx == new_next_idx;
                    if ease < 1.0 {
                        if !prev_became_next {
                            if let Some(p_cur) = prev.cur {
                                let pt = self.text(
                                    p_cur,
                                    12.0,
                                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                                    lw,
                                    false,
                                )?;
                                self.draw_text(
                                    &pt,
                                    x0 + (PLAYER_WIDTH - pt.w) / 2.0,
                                    next_y + 10.0 + 18.0 * ease,
                                    WHITE,
                                    0.98 * (1.0 - ease),
                                )?;
                            }
                        }
                        if let Some(pn) = prev.next {
                            let pnt = self.text(pn, 11.5, DWRITE_FONT_WEIGHT_NORMAL, lw, false)?;
                            self.draw_text(
                                &pnt,
                                x0 + (PLAYER_WIDTH - pnt.w) / 2.0,
                                next_y + 28.0 + 16.0 * ease,
                                WHITE,
                                0.45 * (1.0 - ease),
                            )?;
                        }
                    }
                    if let Some((_idx, _prev, cur, next)) = lyric_win {
                        let ct = self.text(cur, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, lw, false)?;
                        self.draw_text(
                            &ct,
                            x0 + (PLAYER_WIDTH - ct.w) / 2.0,
                            next_y + 10.0 - 18.0 * (1.0 - ease),
                            WHITE,
                            0.98 * ease,
                        )?;
                        if let Some((n_idx, n_txt)) = next {
                            let next_alpha = if ease < 1.0 && prev.cur_idx == Some(n_idx) {
                                0.98 - 0.53 * ease
                            } else {
                                0.45 * ease
                            };
                            let nt =
                                self.text(n_txt, 11.5, DWRITE_FONT_WEIGHT_NORMAL, lw, false)?;
                            self.draw_text(
                                &nt,
                                x0 + (PLAYER_WIDTH - nt.w) / 2.0,
                                next_y + 10.0 + 18.0 * ease,
                                WHITE,
                                next_alpha,
                            )?;
                        }
                    } else {
                        let idle = self.text("♪ …", 11.5, DWRITE_FONT_WEIGHT_NORMAL, lw, false)?;
                        self.draw_text(
                            &idle,
                            x0 + (PLAYER_WIDTH - idle.w) / 2.0,
                            next_y + 16.0 - 6.0 * (1.0 - ease),
                            WHITE,
                            0.45 * ease,
                        )?;
                    }
                }
                Ok(())
            })();
            // SAFETY: selalu pop clip yang baru dipush.
            unsafe { self.dc.PopAxisAlignedClip() };
            draw_res?;
        }
        Ok(())
    }
}

fn truncate_preview(s: &str, max_chars: usize) -> String {
    let mut chars = s.chars();
    let head: String = chars.by_ref().take(max_chars).collect();
    if chars.next().is_some() {
        format!("{}…", head.trim_end())
    } else {
        head
    }
}

/// Letak maskot di pulau siaga: di kiri kalau ada jam/baterai/privasi, di tengah kalau sendirian.
fn idle_place(clock: bool, show_battery: bool, cam: bool, mic: bool) -> Place {
    let (w, h, _) = idle_dimensions_with_privacy(clock, show_battery, cam, mic);
    Place {
        dx: if clock || show_battery || cam || mic {
            23.0
        } else {
            w / 2.0
        },
        cy: h / 2.0,
        size: 24.0,
        alpha: 1.0,
    }
}

#[cfg(test)]
mod text_layout_tests {
    use super::*;

    #[test]
    fn assistant_layout_is_reused_until_text_or_width_changes() -> Result<()> {
        // SAFETY: DirectWrite factory creation has no preconditions.
        let dw: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let mut slot = LayoutSlot::default();
        let mut layout = |value, width| {
            slot.get(&dw, value, 15.0, DWRITE_FONT_WEIGHT_NORMAL, width, true)
                .map(|entry| entry.text.layout.clone())
        };
        let first = layout("halo", 120.0)?;
        assert_eq!(first, layout("halo", 120.0)?);
        let resized = layout("halo", 180.0)?;
        assert_ne!(first, resized);
        assert_ne!(resized, layout("halo Jarvis", 180.0)?);
        Ok(())
    }

    #[test]
    fn cached_reply_clears_dim_effect_as_speech_advances() -> Result<()> {
        // SAFETY: DirectWrite factory creation has no preconditions.
        let dw: IDWriteFactory = unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };
        let mut slot = LayoutSlot::default();
        let reply = slot.get(&dw, "A🦀B", 17.0, DWRITE_FONT_WEIGHT_MEDIUM, 200.0, true)?;
        let layout = &reply.text.layout;
        let effect: IUnknown = dw.cast()?;
        let dimmed = |pos| -> Result<bool> {
            let mut effect = None;
            // SAFETY: all tested positions are within the text's UTF-16 length.
            unsafe { layout.GetDrawingEffect(pos, &mut effect, None)? };
            Ok(effect.is_some())
        };

        update_dim_range(layout, 4, 0, &effect)?;
        assert!(dimmed(0)?);
        update_dim_range(layout, 0, 3, &effect)?;
        assert!(!dimmed(2)?);
        assert!(dimmed(3)?);
        update_dim_range(layout, 3, 4, &effect)?;
        assert!(!dimmed(3)?);
        update_dim_range(layout, 4, 1, &effect)?;
        assert!(!dimmed(0)?);
        assert!(dimmed(1)?);
        Ok(())
    }
}

#[cfg(test)]
mod timeline_tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn timeline_redraws_until_the_rendered_position_reaches_the_end() {
        let now = Instant::now();
        let mut scene = Scene {
            model: Model {
                media: Some(NowPlaying {
                    playing: true,
                    duration_ms: 180_000,
                    position_ms: 179_999,
                    ..NowPlaying::default()
                }),
                ..Model::default()
            },
            mode: Mode::Player,
            player_open: Smooth::new(1.0),
            text: AssistantLayouts::default(),
            wait_key: String::new(),
            wait_since: now,
            media_at: now,
        };
        let before = scene.position_at(now);
        let after = scene.position_at(now + Duration::from_millis(1));
        assert_eq!(before, 179_999);
        assert_eq!(after, 180_000);
        assert_eq!(scene.timeline_interval(before, 16), 600);
        assert_eq!(scene.timeline_interval(after, 16), 0);

        scene.model.media.as_mut().unwrap().duration_ms = 3_000;
        scene.model.media.as_mut().unwrap().position_ms = 0;
        assert_eq!(scene.timeline_interval(0, frame_interval_ms(60)), 16);
        assert_eq!(scene.timeline_interval(0, frame_interval_ms(30)), 33);
        assert_eq!(scene.timeline_interval(0, frame_interval_ms(15)), 67);

        scene.model.media.as_mut().unwrap().duration_ms = 0;
        assert_eq!(scene.timeline_interval(scene.position_at(now), 16), 0);
    }
}

fn stack_page_id(page: StackPage) -> u8 {
    match page {
        StackPage::Hub => 0,
        StackPage::Pomodoro => 1,
        StackPage::Timer => 2,
        StackPage::Shelf => 3,
        StackPage::HwMonitor => 4,
    }
}

fn allows_master_volume_scroll(
    mode: Mode,
    stack_page: u8,
    hud: Option<&crate::overlay::VolumeHud>,
) -> bool {
    match mode {
        Mode::Mini => true,
        Mode::Player => stack_page == 0,
        Mode::HudPeek => hud.is_some_and(|h| matches!(h.kind, HudKind::Volume { .. })),
        _ => false,
    }
}

fn should_expand_main_on_hover(mode: Mode, split_hover: bool, inside_main: bool) -> bool {
    !split_hover
        && inside_main
        && (mode == Mode::Mini || mode.is_timer_or_sw() || mode.is_pomodoro())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BatteryNotice {
    Low,
    Full,
    Normal,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SystemNotifyIcon {
    Usb,
    Headset { connected: bool },
    Bluetooth,
    Battery { level: BatteryNotice },
    Audio,
    Wifi,
    Storage,
    Security,
    Display,
    Camera,
    Update,
    Share,
    WindowsGeneric,
}

fn contains_word(haystack: &str, word: &str) -> bool {
    let bytes = haystack.as_bytes();
    let mut from = 0;
    while let Some(rel) = haystack[from..].find(word) {
        let start = from + rel;
        let end = start + word.len();
        let left_ok = start == 0 || !bytes[start - 1].is_ascii_alphanumeric();
        let right_ok = end == bytes.len() || !bytes[end].is_ascii_alphanumeric();
        if left_ok && right_ok {
            return true;
        }
        from = start + word.len().max(1);
    }
    false
}

fn has_any_phrase(haystack: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|&p| {
        if p.len() <= 4 && p.bytes().all(|b| b.is_ascii_alphanumeric()) {
            contains_word(haystack, p)
        } else {
            haystack.contains(p)
        }
    })
}

fn is_windows_system_notify(id_lower: &str, app: &str) -> bool {
    app.eq_ignore_ascii_case("Windows")
        || app.eq_ignore_ascii_case("Windows Security")
        || id_lower.starts_with("windows.")
        || id_lower.starts_with("microsoft.windows.")
        || id_lower == "consentcoordinator"
}

fn classify_system_notify_icon(
    primary_id: &str,
    app: &str,
    title: &str,
    body: &str,
) -> Option<SystemNotifyIcon> {
    let id = primary_id.to_ascii_lowercase();
    let win_sys = is_windows_system_notify(&id, app);
    let tray_aumid = id.starts_with("notifyicongenerated");
    if !win_sys && !tray_aumid {
        return None;
    }
    let text = format!("{title} {body}").to_ascii_lowercase();

    if has_any_phrase(
        &text,
        &[
            "headset",
            "headphone",
            "earphone",
            "earbud",
            "airpods",
            "tws",
        ],
    ) {
        let disconnected = has_any_phrase(
            &text,
            &[
                "disconnected",
                "tidak terhubung",
                "tak terhubung",
                "terputus",
                "terlepas",
                "not connected",
            ],
        );
        let connected = !disconnected
            && has_any_phrase(&text, &["terhubung", "connected", "tersambung", "siap"]);
        return Some(SystemNotifyIcon::Headset { connected });
    }
    if id.contains("usb")
        || id.contains("autoplay")
        || has_any_phrase(
            &text,
            &["usb", "flashdisk", "flash drive", "removable drive"],
        )
    {
        return Some(SystemNotifyIcon::Usb);
    }
    if id.contains("windows.systemtoast.power")
        || id.contains("windows.system.power")
        || id.contains("energysaver")
        || has_any_phrase(
            &text,
            &[
                "baterai",
                "battery",
                "daya rendah",
                "hemat daya",
                "energy saver",
                "charger",
                "pengisian daya",
            ],
        )
    {
        let level = if has_any_phrase(
            &text,
            &["lemah", "low", "rendah", "kritis", "critical", "habis"],
        ) {
            BatteryNotice::Low
        } else if has_any_phrase(
            &text,
            &[
                "penuh", "full", "100%", "terisi", "mengisi", "charging", "charger",
            ],
        ) {
            BatteryNotice::Full
        } else {
            BatteryNotice::Normal
        };
        return Some(SystemNotifyIcon::Battery { level });
    }
    if id.contains("bthprops")
        || id.contains("bthquickpair")
        || id.contains("devicesflow")
        || has_any_phrase(&text, &["bluetooth"])
    {
        return Some(SystemNotifyIcon::Bluetooth);
    }
    if id.contains("windows.system.audio")
        || id.contains("defaultaudioendpoint")
        || id.contains("audiotroubleshooter")
        || has_any_phrase(&text, &["audio", "volume", "speaker", "suara"])
    {
        return Some(SystemNotifyIcon::Audio);
    }
    if id.contains("wifinetworkmanager")
        || id.contains("connectionmanager")
        || id.contains("ethernet")
        || id.contains("wwansvc")
        || id.contains("rasttoastnotifier")
        || has_any_phrase(
            &text,
            &["wi-fi", "wifi", "vpn", "jaringan", "network", "seluler"],
        )
    {
        return Some(SystemNotifyIcon::Wifi);
    }
    if id.contains("lowdisk")
        || id.contains("storsvc")
        || has_any_phrase(
            &text,
            &["disk", "penyimpanan", "storage", "ruang hampir habis"],
        )
    {
        return Some(SystemNotifyIcon::Storage);
    }
    if id.contains("defender")
        || id.contains("security")
        || id.contains("bitlocker")
        || id.contains("bdeunlock")
        || id.contains("enterprise")
        || id.contains("helloface")
        || id.contains("pinconsent")
        || id.contains("deviceconsent")
        || id == "consentcoordinator"
        || has_any_phrase(
            &text,
            &[
                "keamanan",
                "security",
                "defender",
                "virus",
                "ancaman",
                "bitlocker",
                "windows hello",
                "firewall",
            ],
        )
    {
        return Some(SystemNotifyIcon::Security);
    }
    if id.contains("cameratroubleshooter")
        || id.contains("presencesensing")
        || has_any_phrase(&text, &["kamera", "camera"])
    {
        return Some(SystemNotifyIcon::Camera);
    }
    if id.contains("display")
        || id.contains("miracast")
        || id.contains("dialserver")
        || id.contains("autohdr")
        || id.contains("graphics.sr")
        || has_any_phrase(&text, &["layar", "monitor", "proyektor", "miracast", "hdr"])
    {
        return Some(SystemNotifyIcon::Display);
    }
    if id.contains("windowsupdate")
        || id.contains("appinitiateddownload")
        || id.contains("serviceinitiatedhealing")
        || id.contains("fodhelper")
        || has_any_phrase(&text, &["pembaruan", "windows update"])
    {
        return Some(SystemNotifyIcon::Update);
    }
    if id.contains("nearshare")
        || id.contains("shareexperience")
        || id.contains("systemtoast.share")
        || id.contains("mobilityexperience")
        || id.contains(".nfp")
    {
        return Some(SystemNotifyIcon::Share);
    }
    win_sys.then_some(SystemNotifyIcon::WindowsGeneric)
}

#[cfg(test)]
mod interaction_tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn volume_scroll_only_runs_in_media_modes_or_volume_hud() {
        let vol_hud = crate::overlay::VolumeHud {
            kind: HudKind::Volume {
                percent: 50,
                muted: false,
            },
            until: Instant::now() + Duration::from_secs(2),
        };
        let bright_hud = crate::overlay::VolumeHud {
            kind: HudKind::Brightness { percent: 80 },
            until: Instant::now() + Duration::from_secs(2),
        };

        assert!(allows_master_volume_scroll(Mode::Mini, 0, None));
        assert!(allows_master_volume_scroll(Mode::Player, 0, None));
        assert!(!allows_master_volume_scroll(Mode::Player, 1, None));
        assert!(!allows_master_volume_scroll(Mode::Player, 2, None));
        assert!(!allows_master_volume_scroll(Mode::Player, 3, None));
        assert!(allows_master_volume_scroll(
            Mode::HudPeek,
            0,
            Some(&vol_hud)
        ));
        assert!(!allows_master_volume_scroll(
            Mode::HudPeek,
            0,
            Some(&bright_hud)
        ));

        for mode in [
            Mode::Idle,
            Mode::Hub,
            Mode::Pomodoro,
            Mode::Timer,
            Mode::Stopwatch,
            Mode::Shelf,
            Mode::Card,
            Mode::Notify,
        ] {
            assert!(
                !allows_master_volume_scroll(mode, 0, Some(&vol_hud)),
                "unexpected volume scroll allowed in {mode:?}"
            );
        }
    }

    #[test]
    fn wheel_accumulator_resets_when_switching_controls_and_merges_half_notches() {
        let mut wheel = WheelAccumulator::default();
        assert_eq!(wheel.take_notches(WheelAction::Pomodoro, 60), 0);
        assert_eq!(wheel.take_notches(WheelAction::Pomodoro, 60), 1);
        assert_eq!(wheel.take_notches(WheelAction::Pomodoro, 60), 0);
        // Pindah kontrol mereset sisa 60 agar tidak bocor ke volume atau stack.
        assert_eq!(wheel.take_notches(WheelAction::Volume, 60), 0);
        assert_eq!(wheel.take_notches(WheelAction::Volume, 60), 1);
        assert_eq!(combine_interval(0, 42_000), 42_000);
        assert_eq!(combine_interval(1_000, 42_000), 1_000);
        assert_eq!(combine_interval(500, 0), 500);
    }

    #[test]
    fn lyric_ease_follows_smooth_cubic_progress() {
        let now = Instant::now();
        assert_eq!(lyric_ease(None, now), 1.0);
        assert_eq!(lyric_ease(Some(now), now), 0.0);
        let mid = lyric_ease(Some(now), now + Duration::from_millis(190));
        assert!(mid > 0.65 && mid < 0.9, "unexpected mid easing: {mid}");
        assert_eq!(lyric_ease(Some(now), now + Duration::from_millis(400)), 1.0);
    }

    #[test]
    fn hovering_split_bubble_or_gap_never_expands_main_island() {
        assert!(!should_expand_main_on_hover(Mode::Mini, true, true));
        assert!(!should_expand_main_on_hover(Mode::Mini, false, false));
        assert!(!should_expand_main_on_hover(Mode::Pomodoro, false, false));
        assert!(!should_expand_main_on_hover(Mode::Timer, false, false));
        assert!(!should_expand_main_on_hover(Mode::Stopwatch, false, false));

        assert!(should_expand_main_on_hover(Mode::Mini, false, true));
        assert!(should_expand_main_on_hover(Mode::Pomodoro, false, true));
        assert!(should_expand_main_on_hover(Mode::Timer, false, true));
        assert!(should_expand_main_on_hover(Mode::Stopwatch, false, true));
    }

    #[test]
    fn classifies_windows_system_notifications_for_vector_icons() {
        assert_eq!(
            classify_system_notify_icon(
                "Windows.SystemToast.Usb.Notification",
                "Windows",
                "Perangkat USB tidak dikenali",
                ""
            ),
            Some(SystemNotifyIcon::Usb)
        );
        assert_eq!(
            classify_system_notify_icon(
                "Windows.SystemToast.Bthprops",
                "Windows",
                "Headset Bluetooth",
                "Headset terhubung"
            ),
            Some(SystemNotifyIcon::Headset { connected: true })
        );
        assert_eq!(
            classify_system_notify_icon(
                "Windows.SystemToast.Bthprops",
                "Windows",
                "Headset Bluetooth",
                "Headset tidak terhubung"
            ),
            Some(SystemNotifyIcon::Headset { connected: false })
        );
        assert_eq!(
            classify_system_notify_icon(
                "Windows.SystemToast.Bthprops",
                "Windows",
                "Bluetooth Headset",
                "Device disconnected"
            ),
            Some(SystemNotifyIcon::Headset { connected: false })
        );
        assert_eq!(
            classify_system_notify_icon(
                "Windows.SystemToast.Bthprops",
                "Windows",
                "Perangkat baru",
                "Mouse terhubung"
            ),
            Some(SystemNotifyIcon::Bluetooth)
        );
        assert_eq!(
            classify_system_notify_icon(
                "Windows.SystemToast.Power",
                "Windows",
                "Baterai lemah",
                "Sisa daya 10%"
            ),
            Some(SystemNotifyIcon::Battery {
                level: BatteryNotice::Low
            })
        );
        assert_eq!(
            classify_system_notify_icon("Windows.System.Audio", "Windows", "Volume Warning", ""),
            Some(SystemNotifyIcon::Audio)
        );
        assert_eq!(
            classify_system_notify_icon(
                "Windows.Defender",
                "Windows Security",
                "Perlindungan aktif",
                ""
            ),
            Some(SystemNotifyIcon::Security)
        );
        assert_eq!(
            classify_system_notify_icon(
                "Windows.SystemToast.Explorer",
                "Windows",
                "Tugas selesai",
                ""
            ),
            Some(SystemNotifyIcon::WindowsGeneric)
        );
        // Aplikasi pihak ketiga tanpa ikon tetap memakai badge huruf awal, bukan ikon sistem.
        assert_eq!(
            classify_system_notify_icon(
                "5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App",
                "WhatsApp",
                "Budi",
                "Headset & USB ku ketinggalan"
            ),
            None
        );
    }

    #[test]
    fn reposition_drops_graphics_across_dpi_display_and_monitor_changes() {
        // DPI berubah (mis. 100% -> 150% pada WM_DPICHANGED): wajib drop graphics.
        assert!(should_drop_graphics_on_reposition(
            RepositionKind::DpiChanged,
            Some(96),
            144,
            10,
            10,
        ));
        // Pindah monitor (mis. eksternal dicabut) meski DPI sama: wajib drop graphics.
        assert!(should_drop_graphics_on_reposition(
            RepositionKind::DpiChanged,
            Some(96),
            96,
            10,
            20,
        ));
        // Monitor dan DPI sama pada WM_DPICHANGED susulan: jangan buang berulang.
        assert!(!should_drop_graphics_on_reposition(
            RepositionKind::DpiChanged,
            Some(96),
            96,
            10,
            10,
        ));
        // WM_DISPLAYCHANGE saat graphics aktif: selalu buang agar swapchain diperbarui.
        assert!(should_drop_graphics_on_reposition(
            RepositionKind::DisplayChanged,
            Some(96),
            96,
            10,
            10,
        ));
        // Belum ada graphics yang dibuat -> tidak perlu drop.
        assert!(!should_drop_graphics_on_reposition(
            RepositionKind::DisplayChanged,
            None,
            144,
            0,
            10,
        ));
    }

    #[test]
    fn target_window_rect_centers_on_positive_and_negative_monitor_origins() {
        // Primary 1920x1080 @ 100% DPI (WIN_W=720, WIN_H=300)
        assert_eq!(target_window_rect(0, 0, 1920, 96), (600, 0, 720, 300));
        // Secondary monitor di kiri (koordinat X negatif) @ 150% DPI (1080x450)
        assert_eq!(target_window_rect(-2560, 0, 0, 144), (-1820, 0, 1080, 450));
        // DPI di bawah 96 dijepit ke minimum 96 (scale >= 1.0)
        assert_eq!(target_window_rect(0, 0, 1920, 0), (600, 0, 720, 300));
    }

    #[test]
    fn drop_drag_tracker_blocks_window_moves_and_allows_file_drags() {
        let zone = Some(PxRect {
            left: 700,
            top: 0,
            right: 1200,
            bottom: 88,
        });
        let win_rect = Some([100, 20, 900, 600]);
        let mut tracker = DropDragTracker::default();

        // 1. Menyeret file dari Explorer di luar zona ke dalam zona -> membuka Shelf.
        assert!(!tracker.step(
            zone,
            DropDragSample {
                pt: (300, 300),
                lbutton_down: true,
                start_hwnd: 10,
                start_rect: win_rect,
                fg_hwnd: 10,
                fg_rect: win_rect,
                ..Default::default()
            }
        ));
        assert!(tracker.step(
            zone,
            DropDragSample {
                pt: (850, 40),
                lbutton_down: true,
                start_hwnd: 10,
                start_rect: win_rect,
                cur_start_rect: win_rect,
                fg_hwnd: 10,
                fg_rect: win_rect,
                cur_fg_rect: win_rect,
                ..Default::default()
            }
        ));

        // Lepas tombol mereset pelacak.
        assert!(!tracker.step(zone, DropDragSample::default()));

        // 2. Menggeser jendela app native (GUI_INMOVESIZE / EVENT_SYSTEM_MOVESIZESTART) -> tidak membuka Shelf.
        assert!(!tracker.step(
            zone,
            DropDragSample {
                pt: (400, 20),
                lbutton_down: true,
                start_hwnd: 20,
                start_rect: win_rect,
                fg_hwnd: 20,
                fg_rect: win_rect,
                ..Default::default()
            }
        ));
        assert!(!tracker.step(
            zone,
            DropDragSample {
                pt: (850, 20),
                lbutton_down: true,
                window_moving_or_sizing: true,
                start_hwnd: 20,
                cur_start_rect: Some([550, 20, 1350, 600]),
                cur_fg_rect: Some([550, 20, 1350, 600]),
                ..Default::default()
            }
        ));
        // Tetap ditahan sampai mouse dilepas meski flag movesize turun lebih dulu.
        assert!(!tracker.step(
            zone,
            DropDragSample {
                pt: (860, 24),
                lbutton_down: true,
                window_moving_or_sizing: false,
                cur_start_rect: Some([550, 20, 1350, 600]),
                cur_fg_rect: Some([550, 20, 1350, 600]),
                ..Default::default()
            }
        ));
        assert!(!tracker.step(zone, DropDragSample::default()));

        // 3. Jendela custom tanpa GUI_INMOVESIZE tetapi posisi RECT bergeser -> tetap diblokir.
        assert!(!tracker.step(
            zone,
            DropDragSample {
                pt: (300, 18),
                lbutton_down: true,
                start_hwnd: 30,
                start_rect: Some([200, 0, 1000, 700]),
                fg_hwnd: 30,
                fg_rect: Some([200, 0, 1000, 700]),
                ..Default::default()
            }
        ));
        assert!(!tracker.step(
            zone,
            DropDragSample {
                pt: (800, 18),
                lbutton_down: true,
                window_moving_or_sizing: false,
                cur_start_rect: Some([700, 0, 1500, 700]),
                cur_fg_rect: Some([700, 0, 1500, 700]),
                ..Default::default()
            }
        ));
        assert!(!tracker.step(zone, DropDragSample::default()));

        // 4. Tekan dari jendela milik pulau sendiri atau pergerakan < 6px -> tidak membuka Shelf.
        assert!(!tracker.step(
            zone,
            DropDragSample {
                pt: (698, 20),
                lbutton_down: true,
                ..Default::default()
            }
        ));
        assert!(!tracker.step(
            zone,
            DropDragSample {
                pt: (702, 20),
                lbutton_down: true,
                ..Default::default()
            }
        ));
    }
}
