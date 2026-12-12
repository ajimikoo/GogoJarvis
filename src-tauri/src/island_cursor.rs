//! Pengamat kursor dan deteksi seret-lepas latar untuk Dynamic Island.
//!
//! Berjalan di thread terpisah yang diam pada `Condvar` (0% CPU) saat tidak diperlukan.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONEAREST};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    GetAncestor, GetCursorPos, GetForegroundWindow, GetGUIThreadInfo, GetWindowRect, PostMessageW,
    WindowFromPoint, GA_ROOT, GUITHREADINFO, GUI_INMOVESIZE,
};

use crate::island_anim::PxRect;
use crate::island_view::{
    WM_CURSOR_GAZE, WM_CURSOR_LINE_ENTER, WM_CURSOR_LINE_LEAVE, WM_DRAG_NEAR, WM_REPOSITION,
};

pub(crate) static WINDOW_MOVESIZE_ACTIVE: AtomicBool = AtomicBool::new(false);

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum WatchMode {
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
pub(crate) struct CursorWatch {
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

pub(crate) fn is_window_movesize_active() -> bool {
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
    pub(crate) fn start(hwnd: HWND) -> Self {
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

    pub(crate) fn set(&self, mode: WatchMode) {
        if let Ok(mut guard) = self.shared.0.lock() {
            if guard.mode != mode {
                guard.mode = mode;
                self.shared.1.notify_all();
            }
        }
    }

    pub(crate) fn set_drag_and_follow(&self, drag_zone: Option<PxRect>, follow_monitor: bool) {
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

#[cfg(test)]
mod tests {
    use super::*;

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
