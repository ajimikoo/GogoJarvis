//! Penggambar native Mac Dock: dua jendela Win32 tersinkronisasi
//! (`dock-backdrop` blur akrilik real-time + `dock-icons` Direct2D/DirectComposition).

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use windows::core::{w, Error, Interface, Result, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED,
    D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_U,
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
    CreateRectRgn, CreateRoundRectRgn, DeleteObject, EnumDisplayMonitors, GetMonitorInfoW,
    MonitorFromPoint, SetWindowRgn, HDC, HMONITOR, MONITORINFO, MONITORINFOF_PRIMARY,
    MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_numerics::Vector2;

use crate::dock::{self, DockItem, DockItemKind, DockSnapshot};
use crate::dock_anim::{
    base_icon_dip, bounce_offset_dip, compute_dock_layout, compute_rest_centers, hit_test_slot,
    magnification_curve, max_magnification_scale, point_in_dock, DockLayout, DockSmooth,
    AUTO_HIDE_TRIGGER_DIP, BACKDROP_CANVAS_H_DIP, BOUNCE_DURATION_SECS, DOCK_BOTTOM_MARGIN_DIP,
    ICONS_CANVAS_H_DIP,
};
use crate::island::Artwork;
use crate::settings::{DockGlass, DockVisibility, IslandMonitor};

const WM_WAKE: u32 = WM_APP + 1;
const FONT: PCWSTR = w!("Segoe UI");
const OVERLAP_POLL_MS: u64 = 220;
const ZORDER_SYNC_MS: u64 = 1500;
const MONITOR_POLL_MS: u64 = 250;

static STARTED: AtomicBool = AtomicBool::new(false);
static ICONS_HWND_RAW: AtomicIsize = AtomicIsize::new(0);

pub fn ensure_started() {
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let spawned = std::thread::Builder::new()
        .name("jarvis-dock".into())
        .spawn(|| {
            if let Err(e) = run() {
                log::warn!("dock native berhenti: {e}");
            }
            STARTED.store(false, Ordering::SeqCst);
            ICONS_HWND_RAW.store(0, Ordering::SeqCst);
        });
    if let Err(e) = spawned {
        STARTED.store(false, Ordering::SeqCst);
        log::warn!("gagal memulai thread dock: {e}");
    }
}

pub fn wake() {
    let raw = ICONS_HWND_RAW.load(Ordering::Acquire);
    if raw != 0 {
        // SAFETY: ICONS_HWND_RAW selalu diisi HWND aktif milik thread dock dan di-nol-kan sebelum destroy.
        unsafe {
            let _ = PostMessageW(
                Some(HWND(raw as *mut c_void)),
                WM_WAKE,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

pub fn stop() {
    let raw = ICONS_HWND_RAW.swap(0, Ordering::SeqCst);
    if raw != 0 {
        // SAFETY: menutup jendela dock dengan WM_CLOSE agar thread keluar dari message loop dengan bersih.
        unsafe {
            let _ = PostMessageW(
                Some(HWND(raw as *mut c_void)),
                WM_CLOSE,
                WPARAM(0),
                LPARAM(0),
            );
        }
    }
}

// ------------------------------------------------ Blur Akrilik Real-Time (Win32)

#[repr(C)]
struct AccentPolicy {
    accent_state: u32,
    accent_flags: u32,
    gradient_color: u32,
    animation_id: u32,
}

#[repr(C)]
struct WindowCompositionAttribData {
    attrib: u32,
    pv_data: *mut c_void,
    cb_data: usize,
}

#[repr(C)]
struct Margins {
    cx_left_width: i32,
    cx_right_width: i32,
    cy_top_height: i32,
    cy_bottom_height: i32,
}

const WCA_ACCENT_POLICY: u32 = 19;
const ACCENT_DISABLED: u32 = 0;
const ACCENT_ENABLE_BLURBEHIND: u32 = 3;
const ACCENT_ENABLE_ACRYLICBLURBEHIND: u32 = 4;

fn enable_dwm_frame(hwnd: HWND) {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    // SAFETY: memperluas frame kaca DWM ke seluruh area klien jendela backdrop sekali saat dibuat.
    unsafe {
        let dwm = LoadLibraryW(w!("dwmapi.dll").as_ptr());
        if !dwm.is_null() {
            if let Some(p) = GetProcAddress(dwm, b"DwmExtendFrameIntoClientArea\0".as_ptr()) {
                type DwmExtendFn = unsafe extern "system" fn(*mut c_void, *const Margins) -> i32;
                let f = std::mem::transmute::<unsafe extern "system" fn() -> isize, DwmExtendFn>(p);
                let margins = Margins {
                    cx_left_width: -1,
                    cx_right_width: -1,
                    cy_top_height: -1,
                    cy_bottom_height: -1,
                };
                let _ = f(hwnd.0, &margins);
            }
        }
    }
}

fn apply_backdrop_style(hwnd: HWND, glass: DockGlass, opacity: u8, blur: u8) {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    // SAFETY: memperbarui komposisi blur Windows (`SetWindowCompositionAttribute`) sesuai pengaturan GogoDock.
    unsafe {
        let user32 = LoadLibraryW(w!("user32.dll").as_ptr());
        if user32.is_null() {
            return;
        }
        let Some(p) = GetProcAddress(user32, b"SetWindowCompositionAttribute\0".as_ptr()) else {
            return;
        };
        type SetWcaFn =
            unsafe extern "system" fn(*mut c_void, *mut WindowCompositionAttribData) -> i32;
        let set_wca = std::mem::transmute::<unsafe extern "system" fn() -> isize, SetWcaFn>(p);

        let opacity_f = (opacity as f32).clamp(25.0, 95.0);
        let blur_f = (blur as f32).clamp(0.0, 100.0);

        let mut policy = if glass == DockGlass::Solid || blur == 0 {
            AccentPolicy {
                accent_state: ACCENT_DISABLED,
                accent_flags: 0,
                gradient_color: 0,
                animation_id: 0,
            }
        } else if glass == DockGlass::Acrylic && blur < 30 {
            AccentPolicy {
                accent_state: ACCENT_ENABLE_BLURBEHIND,
                accent_flags: 0,
                gradient_color: 0,
                animation_id: 0,
            }
        } else {
            let effective = if glass == DockGlass::Liquid {
                (opacity_f * 0.78 + blur_f * 0.22).clamp(24.0, 95.0)
            } else {
                opacity_f
            };
            let alpha_byte = ((effective / 100.0) * 255.0).round() as u32;
            let tint = match glass {
                DockGlass::Liquid => 0x00F0_F3F5,
                DockGlass::Acrylic => 0x00F7_F2EE,
                DockGlass::Solid => 0,
            };
            AccentPolicy {
                accent_state: ACCENT_ENABLE_ACRYLICBLURBEHIND,
                accent_flags: 2,
                gradient_color: (alpha_byte << 24) | tint,
                animation_id: 0,
            }
        };

        let mut data = WindowCompositionAttribData {
            attrib: WCA_ACCENT_POLICY,
            pv_data: (&mut policy as *mut AccentPolicy).cast(),
            cb_data: std::mem::size_of::<AccentPolicy>(),
        };
        if set_wca(hwnd.0, &mut data) == 0 && policy.accent_state == ACCENT_ENABLE_ACRYLICBLURBEHIND
        {
            let mut fallback = AccentPolicy {
                accent_state: ACCENT_ENABLE_BLURBEHIND,
                accent_flags: 0,
                gradient_color: 0,
                animation_id: 0,
            };
            data.pv_data = (&mut fallback as *mut AccentPolicy).cast();
            let _ = set_wca(hwnd.0, &mut data);
        }
    }
}

// ------------------------------------------------ Waitable Timer & Grafis

struct FrameTimer {
    handle: windows_sys::Win32::Foundation::HANDLE,
    due_at: Option<Instant>,
}

impl FrameTimer {
    fn new() -> Self {
        use windows_sys::Win32::System::Threading::{
            CreateWaitableTimerExW, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
        };
        const TIMER_ALL_ACCESS: u32 = 0x001F_0003;
        // SAFETY: membuat high-res waitable timer Windows.
        let handle = unsafe {
            let h = CreateWaitableTimerExW(
                std::ptr::null(),
                std::ptr::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS,
            );
            if h.is_null() {
                windows_sys::Win32::System::Threading::CreateWaitableTimerW(
                    std::ptr::null(),
                    0,
                    std::ptr::null(),
                )
            } else {
                h
            }
        };
        Self {
            handle,
            due_at: None,
        }
    }

    fn arm(&mut self, wait: Duration) {
        if self.handle.is_null() {
            return;
        }
        let ticks = -((wait.as_nanos() / 100).max(1) as i64);
        // SAFETY: mengatur one-shot waitable timer dalam unit 100-ns relatif.
        unsafe {
            let _ = windows_sys::Win32::System::Threading::SetWaitableTimer(
                self.handle,
                &ticks,
                0,
                None,
                std::ptr::null(),
                0,
            );
        }
        self.due_at = Some(Instant::now() + wait);
    }

    fn arm_if_sooner(&mut self, wait: Duration) {
        let next_due = Instant::now() + wait;
        if self.due_at.is_some_and(|existing| existing <= next_due) {
            return;
        }
        self.arm(wait);
    }

    fn wait_handle(&self) -> Option<windows_sys::Win32::Foundation::HANDLE> {
        self.due_at
            .filter(|_| !self.handle.is_null())
            .map(|_| self.handle)
    }

    fn clear(&mut self) {
        self.due_at = None;
    }
}

impl Drop for FrameTimer {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            // SAFETY: menutup handle waitable timer.
            unsafe {
                let _ = windows_sys::Win32::Foundation::CloseHandle(self.handle);
            }
        }
    }
}

struct Gfx {
    swap: IDXGISwapChain1,
    dc: ID2D1DeviceContext,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    _dcomp: IDCompositionDevice,
    dw: IDWriteFactory,
    px_w: u32,
    px_h: u32,
    dpi: u32,
    icons: HashMap<String, (Arc<Artwork>, ID2D1Bitmap1)>,
    missing_icons: HashMap<String, Instant>,
    tooltip_cache: Option<(String, IDWriteTextLayout, f32, f32)>,
}

impl Gfx {
    fn new(hwnd: HWND, px_w: u32, px_h: u32, dpi: u32) -> Result<Self> {
        // SAFETY: inisialisasi standar D3D11 + D2D1 + DirectComposition untuk swapchain transparan.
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
                Width: px_w.max(1),
                Height: px_h.max(1),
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
            bind_swapchain_target(&dc, &swap, dpi)?;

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
                px_w: px_w.max(1),
                px_h: px_h.max(1),
                dpi,
                icons: HashMap::new(),
                missing_icons: HashMap::new(),
                tooltip_cache: None,
            })
        }
    }

    fn resize_if_needed(&mut self, px_w: u32, px_h: u32, dpi: u32) -> Result<()> {
        let w = px_w.max(1);
        let h = px_h.max(1);
        if self.px_w == w && self.px_h == h && self.dpi == dpi {
            return Ok(());
        }
        // SAFETY: melepaskan target D2D sebelum memanggil ResizeBuffers DXGI.
        unsafe {
            self.dc.SetTarget(None);
            self.swap.ResizeBuffers(
                0,
                w,
                h,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_SWAP_CHAIN_FLAG(0),
            )?;
            bind_swapchain_target(&self.dc, &self.swap, dpi)?;
        }
        self.px_w = w;
        self.px_h = h;
        self.dpi = dpi;
        Ok(())
    }

    fn get_or_load_bitmap(&mut self, key: &str, now: Instant) -> Option<ID2D1Bitmap1> {
        if let Some(retry_at) = self.missing_icons.get(key) {
            if now < *retry_at {
                return None;
            }
        }
        let artwork = crate::app_icon::icon_for_dock(key);
        let Some(artwork) = artwork else {
            self.missing_icons
                .insert(key.to_string(), now + Duration::from_millis(600));
            return None;
        };
        self.missing_icons.remove(key);
        if let Some((loaded, bmp)) = self.icons.get(key) {
            if Arc::ptr_eq(&artwork, loaded) {
                return Some(bmp.clone());
            }
        }
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            ..Default::default()
        };
        // SAFETY: buffer BGRA premultiplied berukuran side * side * 4.
        let created = unsafe {
            self.dc.CreateBitmap(
                D2D_SIZE_U {
                    width: artwork.side,
                    height: artwork.side,
                },
                Some(artwork.pixels.as_ptr().cast()),
                artwork.side * 4,
                &props,
            )
        };
        if let Ok(bmp) = created {
            if self.icons.len() > 96 {
                self.icons.clear();
            }
            self.icons.insert(key.to_string(), (artwork, bmp.clone()));
            Some(bmp)
        } else {
            None
        }
    }

    fn tooltip_layout(&mut self, text: &str) -> Result<(IDWriteTextLayout, f32, f32)> {
        if let Some((cached, layout, w, h)) = &self.tooltip_cache {
            if cached == text {
                return Ok((layout.clone(), *w, *h));
            }
        }
        let wide: Vec<u16> = text.encode_utf16().collect();
        // SAFETY: pembuatan format & layout DirectWrite standar.
        unsafe {
            let fmt = self.dw.CreateTextFormat(
                FONT,
                None,
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                12.5,
                w!("id-ID"),
            )?;
            fmt.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
            let layout = self.dw.CreateTextLayout(&wide, &fmt, 260.0, 40.0)?;
            let mut m = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut m)?;
            let w = m.widthIncludingTrailingWhitespace.min(260.0);
            let h = m.height;
            self.tooltip_cache = Some((text.to_string(), layout.clone(), w, h));
            Ok((layout, w, h))
        }
    }
}

unsafe fn bind_swapchain_target(
    dc: &ID2D1DeviceContext,
    swap: &IDXGISwapChain1,
    dpi: u32,
) -> Result<()> {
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
    let bmp = dc.CreateBitmapFromDxgiSurface(&surface, Some(&props))?;
    dc.SetTarget(&bmp);
    dc.SetDpi(dpi as f32, dpi as f32);
    dc.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
    Ok(())
}

// ------------------------------------------------ State Tampilan Dock

#[derive(Clone, Copy, PartialEq, Eq)]
struct MonitorRect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    work_bottom: i32,
    dpi: u32,
}

impl MonitorRect {
    fn scale(self) -> f32 {
        (self.dpi as f32 / 96.0).max(1.0)
    }

    fn width_px(self) -> i32 {
        (self.right - self.left).max(320)
    }

    fn width_dip(self) -> f32 {
        self.width_px() as f32 / self.scale()
    }

    fn height_dip(self) -> f32 {
        ((self.bottom - self.top).max(240)) as f32 / self.scale()
    }

    fn anchor_bottom(self, hide_taskbar: bool) -> i32 {
        if hide_taskbar {
            self.bottom
        } else {
            self.work_bottom
        }
    }
}

fn resolve_monitor_handle(choice: IslandMonitor) -> HMONITOR {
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

fn resolve_monitor_rect(choice: IslandMonitor, hwnd: HWND) -> MonitorRect {
    // SAFETY: membaca ukuran layar & work area monitor target serta DPI jendela.
    unsafe {
        let hmon = resolve_monitor_handle(choice);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(hmon, &mut mi);
        let dpi = GetDpiForWindow(hwnd).max(96);
        MonitorRect {
            left: mi.rcMonitor.left,
            top: mi.rcMonitor.top,
            right: mi.rcMonitor.right,
            bottom: mi.rcMonitor.bottom,
            work_bottom: mi.rcWork.bottom,
            dpi,
        }
    }
}

struct BounceAnim {
    item_id: String,
    started: Instant,
}

struct TooltipDraw {
    idx: usize,
    layout: IDWriteTextLayout,
    w: f32,
    h: f32,
}

struct View {
    icons_hwnd: HWND,
    backdrop_hwnd: HWND,
    gfx: Option<Gfx>,
    gfx_retry_at: Instant,
    mon: MonitorRect,
    snapshot: DockSnapshot,
    scales: Vec<DockSmooth>,
    cursor_x_smooth: DockSmooth,
    cursor_was_inside: bool,
    slide: DockSmooth,
    tooltip_alpha: DockSmooth,
    hover_idx: Option<usize>,
    last_tooltip_idx: Option<usize>,
    cursor_in_canvas: Option<(f32, f32)>,
    drag_start: Option<(usize, f32, bool)>,
    menu_open: bool,
    bounces: Vec<BounceAnim>,
    last_layout: DockLayout,
    prev_capsule_px: Option<(i32, i32, i32, i32, i32)>,
    prev_icons_rgn_px: Option<(i32, i32, i32, i32)>,
    visible_windows: bool,
    cached_overlap: bool,
    last_overlap_check: Instant,
    last_zorder_sync: Instant,
    last_drawn_revision: u64,
    last_drawn_hover: Option<usize>,
    force_draw: bool,
    last_frame: Instant,
    frame_timer: FrameTimer,
    applied_backdrop: Option<(DockGlass, u8, u8)>,
    applied_monitor_choice: IslandMonitor,
    applied_hide_taskbar: bool,
    last_monitor_check: Instant,
}

impl View {
    fn new(icons_hwnd: HWND, backdrop_hwnd: HWND) -> Self {
        let now = Instant::now();
        let snapshot = dock::snapshot();
        let mon = resolve_monitor_rect(snapshot.config.monitor, icons_hwnd);
        let scales = vec![DockSmooth::new(1.0); snapshot.items.len()];
        let initial_slide = if snapshot.config.enabled { 1.0 } else { 0.0 };
        let empty_scales = vec![1.0; snapshot.items.len()];
        let base = base_icon_dip(
            snapshot.config.size,
            mon.width_dip(),
            mon.height_dip(),
            snapshot.items.len(),
            snapshot.divider_before.len(),
        );
        let last_layout = compute_dock_layout(
            mon.width_dip(),
            ICONS_CANVAS_H_DIP,
            base,
            &empty_scales,
            &snapshot.divider_before,
            initial_slide,
        );
        let applied_monitor_choice = snapshot.config.monitor;
        let applied_hide_taskbar = snapshot.config.hide_taskbar;
        Self {
            icons_hwnd,
            backdrop_hwnd,
            gfx: Gfx::new(
                icons_hwnd,
                mon.width_px() as u32,
                (ICONS_CANVAS_H_DIP * mon.scale()).round() as u32,
                mon.dpi,
            )
            .ok(),
            gfx_retry_at: now + Duration::from_millis(500),
            mon,
            snapshot,
            scales,
            cursor_x_smooth: DockSmooth::new(mon.width_dip() * 0.5),
            cursor_was_inside: false,
            slide: DockSmooth::new(initial_slide),
            tooltip_alpha: DockSmooth::new(0.0),
            hover_idx: None,
            last_tooltip_idx: None,
            cursor_in_canvas: None,
            drag_start: None,
            menu_open: false,
            bounces: Vec::new(),
            last_layout,
            prev_capsule_px: None,
            prev_icons_rgn_px: None,
            visible_windows: false,
            cached_overlap: false,
            last_overlap_check: now - Duration::from_secs(1),
            last_zorder_sync: now - Duration::from_secs(2),
            last_drawn_revision: 0,
            last_drawn_hover: None,
            force_draw: true,
            last_frame: now,
            frame_timer: FrameTimer::new(),
            applied_backdrop: None,
            applied_monitor_choice,
            applied_hide_taskbar,
            last_monitor_check: now,
        }
    }

    fn sync_monitor_geometry(&mut self) {
        let choice = self.snapshot.config.monitor;
        let hide_tb = self.snapshot.config.hide_taskbar;
        let mut next = resolve_monitor_rect(choice, self.icons_hwnd);
        let scale = next.scale();
        let icons_h_px = (ICONS_CANVAS_H_DIP * scale).round() as i32;
        let back_h_px = (BACKDROP_CANVAS_H_DIP * scale).round() as i32;
        let w_px = next.width_px();
        let anchor_bot = next.anchor_bottom(hide_tb);

        // SAFETY: memposisikan kedua jendela sejajar di sisi bawah monitor target tanpa mengambil fokus.
        unsafe {
            let _ = SetWindowPos(
                self.backdrop_hwnd,
                Some(self.icons_hwnd),
                next.left,
                anchor_bot - back_h_px,
                w_px,
                back_h_px,
                SWP_NOACTIVATE,
            );
            let _ = SetWindowPos(
                self.icons_hwnd,
                Some(HWND_TOPMOST),
                next.left,
                anchor_bot - icons_h_px,
                w_px,
                icons_h_px,
                SWP_NOACTIVATE,
            );
            next.dpi = GetDpiForWindow(self.icons_hwnd).max(96);
        }

        let new_scale = next.scale();
        let new_icons_h_px = (ICONS_CANVAS_H_DIP * new_scale).round() as i32;
        let new_back_h_px = (BACKDROP_CANVAS_H_DIP * new_scale).round() as i32;
        if new_icons_h_px != icons_h_px || new_back_h_px != back_h_px {
            let new_anchor_bot = next.anchor_bottom(hide_tb);
            // SAFETY: menyelaraskan ulang tinggi kanvas setelah berpindah monitor dengan DPI berbeda.
            unsafe {
                let _ = SetWindowPos(
                    self.backdrop_hwnd,
                    Some(self.icons_hwnd),
                    next.left,
                    new_anchor_bot - new_back_h_px,
                    w_px,
                    new_back_h_px,
                    SWP_NOACTIVATE,
                );
                let _ = SetWindowPos(
                    self.icons_hwnd,
                    Some(HWND_TOPMOST),
                    next.left,
                    new_anchor_bot - new_icons_h_px,
                    w_px,
                    new_icons_h_px,
                    SWP_NOACTIVATE,
                );
            }
        }

        if let Some(gfx) = self.gfx.as_mut() {
            let _ = gfx.resize_if_needed(w_px as u32, new_icons_h_px as u32, next.dpi);
        }
        self.mon = next;
        self.applied_monitor_choice = choice;
        self.applied_hide_taskbar = hide_tb;
        self.prev_capsule_px = None;
        self.prev_icons_rgn_px = None;
    }

    fn item_id_key(item: &DockItem) -> String {
        match &item.kind {
            DockItemKind::Start => "__start__".to_string(),
            DockItemKind::App { id, .. } => id.clone(),
            DockItemKind::TrayToggle => "__tray_toggle__".to_string(),
            DockItemKind::Downloads { .. } => "__downloads__".to_string(),
            DockItemKind::Trash { .. } => "__trash__".to_string(),
        }
    }

    fn sync_snapshot(&mut self) {
        let latest = dock::snapshot();
        if latest.revision != self.snapshot.revision
            || latest.items.len() != self.snapshot.items.len()
        {
            let mut next_scales = vec![DockSmooth::new(1.0); latest.items.len()];
            for (i, item) in latest.items.iter().enumerate() {
                let k = Self::item_id_key(item);
                if let Some(old_i) = self
                    .snapshot
                    .items
                    .iter()
                    .position(|o| Self::item_id_key(o) == k)
                {
                    if let Some(s) = self.scales.get(old_i) {
                        next_scales[i] = *s;
                    }
                }
            }
            self.scales = next_scales;
            self.snapshot = latest;
        }
    }

    fn poll_cursor_and_visibility(&mut self, now: Instant) -> bool {
        if !self.snapshot.config.enabled {
            self.cursor_in_canvas = None;
            self.hover_idx = None;
            return false;
        }

        let mut pt = POINT::default();
        // SAFETY: membaca posisi kursor layar saat ini.
        let has_pt = unsafe { GetCursorPos(&mut pt) }.is_ok();
        let scale = self.mon.scale();
        let anchor_bot = self.mon.anchor_bottom(self.snapshot.config.hide_taskbar);
        if has_pt {
            let icons_top_px = anchor_bot - (ICONS_CANVAS_H_DIP * scale).round() as i32;
            if pt.x >= self.mon.left
                && pt.x <= self.mon.right
                && pt.y >= icons_top_px
                && pt.y <= anchor_bot
            {
                let cx = (pt.x - self.mon.left) as f32 / scale;
                let cy = (pt.y - icons_top_px) as f32 / scale;
                self.cursor_in_canvas = Some((cx, cy));
            } else {
                self.cursor_in_canvas = None;
            }
        }

        let near_bottom_edge = has_pt
            && pt.x >= self.mon.left
            && pt.x <= self.mon.right
            && pt.y <= anchor_bot
            && (anchor_bot - pt.y) as f32 <= AUTO_HIDE_TRIGGER_DIP * scale;

        let cursor_inside_dock = self.cursor_in_canvas.is_some_and(|(cx, cy)| {
            self.slide.value > 0.25 && point_in_dock(&self.last_layout, cx, cy)
        });

        match self.snapshot.config.visibility {
            DockVisibility::Always => return true,
            DockVisibility::Autohide => {
                return near_bottom_edge || cursor_inside_dock || self.menu_open;
            }
            DockVisibility::Smart => {
                if near_bottom_edge || cursor_inside_dock || self.menu_open {
                    return true;
                }
            }
        }

        if now.duration_since(self.last_overlap_check) >= Duration::from_millis(OVERLAP_POLL_MS) {
            self.last_overlap_check = now;
            self.cached_overlap = self.foreground_overlaps_dock(scale);
        }
        !self.cached_overlap
    }

    fn foreground_overlaps_dock(&self, scale: f32) -> bool {
        use windows_sys::Win32::Foundation::RECT as SysRect;
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            GetClassNameW, GetForegroundWindow, GetWindowRect, IsIconic, IsWindowVisible,
        };

        if crate::island::fullscreen_busy() {
            return true;
        }
        // SAFETY: memeriksa kelas & kotak jendela aktif depan untuk fitur auto-hide cerdas.
        unsafe {
            let fg = GetForegroundWindow();
            if fg.is_null() || IsWindowVisible(fg) == 0 || IsIconic(fg) != 0 {
                return false;
            }
            if fg == self.icons_hwnd.0 || fg == self.backdrop_hwnd.0 {
                return false;
            }
            let mut cls = [0u16; 64];
            let cn = GetClassNameW(fg, cls.as_mut_ptr(), cls.len() as i32);
            let cname = String::from_utf16_lossy(&cls[..cn.max(0) as usize]);
            if matches!(
                cname.as_str(),
                "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
            ) {
                return false;
            }
            let mut r = SysRect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            };
            if GetWindowRect(fg, &mut r) == 0 {
                return false;
            }
            let anchor_bot = self.mon.anchor_bottom(self.snapshot.config.hide_taskbar);
            let strip_h_px = ((self.last_layout.capsule.height() + DOCK_BOTTOM_MARGIN_DIP + 4.0)
                * scale)
                .round() as i32;
            let dock_left_px =
                self.mon.left + (self.last_layout.capsule.left * scale).round() as i32;
            let dock_right_px =
                self.mon.left + (self.last_layout.capsule.right * scale).round() as i32;
            r.bottom >= anchor_bot - strip_h_px
                && r.right > dock_left_px
                && r.left < dock_right_px
        }
    }

    fn step_and_render(&mut self, now: Instant) {
        let dt = (now - self.last_frame).as_secs_f32().clamp(0.001, 0.05);
        self.last_frame = now;
        self.frame_timer.clear();

        self.sync_snapshot();

        let want_backdrop = (
            self.snapshot.config.glass,
            self.snapshot.config.opacity,
            self.snapshot.config.blur,
        );
        if self.applied_backdrop != Some(want_backdrop) {
            apply_backdrop_style(
                self.backdrop_hwnd,
                want_backdrop.0,
                want_backdrop.1,
                want_backdrop.2,
            );
            self.applied_backdrop = Some(want_backdrop);
            self.force_draw = true;
        }

        let monitor_or_tb_changed = self.snapshot.config.monitor != self.applied_monitor_choice
            || self.snapshot.config.hide_taskbar != self.applied_hide_taskbar;
        let follow_check = self.snapshot.config.monitor == IslandMonitor::FollowCursor
            && !self.menu_open
            && self.drag_start.is_none()
            && now.duration_since(self.last_monitor_check) >= Duration::from_millis(MONITOR_POLL_MS);
        if monitor_or_tb_changed {
            self.sync_monitor_geometry();
            self.last_monitor_check = now;
            self.force_draw = true;
        } else if follow_check {
            self.last_monitor_check = now;
            let candidate = resolve_monitor_rect(self.snapshot.config.monitor, self.icons_hwnd);
            if candidate != self.mon {
                self.sync_monitor_geometry();
                self.force_draw = true;
            }
        }

        if self.gfx.is_none() && now >= self.gfx_retry_at {
            self.gfx = Gfx::new(
                self.icons_hwnd,
                self.mon.width_px() as u32,
                (ICONS_CANVAS_H_DIP * self.mon.scale()).round() as u32,
                self.mon.dpi,
            )
            .ok();
            if self.gfx.is_none() {
                self.gfx_retry_at = now + Duration::from_millis(800);
            }
        }

        let want_visible = self.poll_cursor_and_visibility(now);
        let target_slide = if self.snapshot.config.enabled && want_visible {
            1.0
        } else {
            0.0
        };
        self.slide.step(target_slide, 18.0, dt);

        self.bounces
            .retain(|b| now.duration_since(b.started).as_secs_f32() < BOUNCE_DURATION_SECS);

        let base = base_icon_dip(
            self.snapshot.config.size,
            self.mon.width_dip(),
            self.mon.height_dip(),
            self.snapshot.items.len(),
            self.snapshot.divider_before.len(),
        );
        let max_mag = max_magnification_scale(
            self.snapshot.config.size,
            self.snapshot.config.magnification,
        );

        let raw_hover = if self.slide.value > 0.65 {
            self.cursor_in_canvas
                .and_then(|(cx, cy)| hit_test_slot(&self.last_layout, cx, cy))
        } else {
            None
        };
        if !self.menu_open {
            self.hover_idx = raw_hover;
        }
        if self.hover_idx.is_some() {
            self.last_tooltip_idx = self.hover_idx;
        }
        self.tooltip_alpha
            .step(if self.hover_idx.is_some() { 1.0 } else { 0.0 }, 24.0, dt);

        let raw_cursor_x = if self.slide.value > 0.65 {
            self.cursor_in_canvas
                .filter(|&(cx, cy)| point_in_dock(&self.last_layout, cx, cy))
                .map(|(cx, _)| cx)
        } else {
            None
        };
        if let Some(cx) = raw_cursor_x {
            if !self.cursor_was_inside {
                self.cursor_x_smooth = DockSmooth::new(cx);
                self.cursor_was_inside = true;
            } else {
                self.cursor_x_smooth.step(cx, 36.0, dt);
            }
        } else {
            self.cursor_was_inside = false;
        }

        // Gunakan posisi tengah ikon saat diam (`scale = 1.0`) agar gelombang pembesaran tidak berosilasi.
        let rest_centers = compute_rest_centers(
            self.mon.width_dip(),
            base,
            self.snapshot.items.len(),
            &self.snapshot.divider_before,
        );

        for (i, smooth) in self.scales.iter_mut().enumerate() {
            let target = match (raw_cursor_x, rest_centers.get(i)) {
                (Some(_), Some(&rest_cx)) if max_mag > 1.01 => {
                    magnification_curve(self.cursor_x_smooth.value - rest_cx, base, max_mag)
                }
                _ => 1.0,
            };
            smooth.step(target, 20.0, dt);
        }

        let cur_scales: Vec<f32> = self.scales.iter().map(|s| s.value).collect();
        let layout = compute_dock_layout(
            self.mon.width_dip(),
            ICONS_CANVAS_H_DIP,
            base,
            &cur_scales,
            &self.snapshot.divider_before,
            self.slide.value,
        );
        self.last_layout = layout.clone();

        let animating = !self.slide.is_settled(target_slide, 0.002)
            || self.scales.iter().enumerate().any(|(i, s)| {
                let target = match (raw_cursor_x, rest_centers.get(i)) {
                    (Some(_), Some(&rest_cx)) if max_mag > 1.01 => {
                        magnification_curve(self.cursor_x_smooth.value - rest_cx, base, max_mag)
                    }
                    _ => 1.0,
                };
                !s.is_settled(target, 0.002)
            })
            || (raw_cursor_x.is_some_and(|cx| !self.cursor_x_smooth.is_settled(cx, 0.25)))
            || !self
                .tooltip_alpha
                .is_settled(if self.hover_idx.is_some() { 1.0 } else { 0.0 }, 0.005)
            || !self.bounces.is_empty()
            || self.drag_start.is_some();

        self.sync_windows_visibility_and_regions(
            &layout,
            base,
            max_mag,
            &rest_centers,
            now,
            animating,
        );

        let state_changed = self.snapshot.revision != self.last_drawn_revision
            || self.hover_idx != self.last_drawn_hover;
        if self.slide.value > 0.015
            && (animating || state_changed || self.force_draw || self.prev_capsule_px.is_none())
        {
            self.draw(&layout, now);
            self.last_drawn_revision = self.snapshot.revision;
            self.last_drawn_hover = self.hover_idx;
            self.force_draw = false;
        }

        let next_wait = if !self.snapshot.config.enabled {
            None
        } else if animating {
            Some(Duration::from_millis(8))
        } else {
            Some(Duration::from_millis(60))
        };
        if let Some(w) = next_wait {
            self.frame_timer.arm(w);
        }
    }

    fn sync_windows_visibility_and_regions(
        &mut self,
        layout: &DockLayout,
        base: f32,
        max_mag: f32,
        rest_centers: &[f32],
        now: Instant,
        animating: bool,
    ) {
        let scale = self.mon.scale();
        let should_show = self.snapshot.config.enabled && self.slide.value > 0.015;

        if !should_show {
            if self.visible_windows {
                // SAFETY: menyembunyikan kedua jendela dock saat nonaktif/tersembunyi penuh.
                unsafe {
                    let _ = ShowWindow(self.icons_hwnd, SW_HIDE);
                    let _ = ShowWindow(self.backdrop_hwnd, SW_HIDE);
                }
                self.visible_windows = false;
                self.prev_capsule_px = None;
                self.prev_icons_rgn_px = None;
            }
            return;
        }

        let cap = layout.capsule;
        let cl = (cap.left * scale).round() as i32;
        let cr = (cap.right * scale).round() as i32;
        let radius_px = (cap.radius * scale * 2.0).round() as i32;

        // Konversi Y dari kanvas icons_hwnd ke kanvas backdrop_hwnd (sejajar pada sisi bawah monitor).
        let dist_top_dip = ICONS_CANVAS_H_DIP - cap.top;
        let dist_bot_dip = ICONS_CANVAS_H_DIP - cap.bottom;
        let back_top_px = ((BACKDROP_CANVAS_H_DIP - dist_top_dip) * scale).round() as i32;
        let back_bot_px = ((BACKDROP_CANVAS_H_DIP - dist_bot_dip) * scale).round() as i32;

        let use_backdrop =
            self.snapshot.config.glass != DockGlass::Solid && self.snapshot.config.blur > 0;
        if use_backdrop {
            let cap_px = (cl, back_top_px, cr + 1, back_bot_px + 1, radius_px);
            if self.prev_capsule_px != Some(cap_px) {
                // SAFETY: CreateRoundRectRgn diserahkan ke SetWindowRgn bila berhasil; jika gagal dihapus manual.
                unsafe {
                    let rgn = CreateRoundRectRgn(
                        cap_px.0, cap_px.1, cap_px.2, cap_px.3, cap_px.4, cap_px.4,
                    );
                    if !rgn.is_invalid() {
                        if SetWindowRgn(self.backdrop_hwnd, Some(rgn), false) != 0 {
                            self.prev_capsule_px = Some(cap_px);
                        } else {
                            let _ = DeleteObject(rgn.into());
                        }
                    }
                }
            }
        } else {
            self.prev_capsule_px = Some((cl, back_top_px, cr + 1, back_bot_px + 1, radius_px));
        }

        // Hit-test region pada jendela ikon memakai batas terpad agar tidak memicu invalidasi region per-frame.
        let rest_left = rest_centers
            .first()
            .map_or(cap.left, |cx| cx - base * 0.5 - 24.0);
        let rest_right = rest_centers
            .last()
            .map_or(cap.right, |cx| cx + base * 0.5 + 24.0);
        let max_pop_top =
            (ICONS_CANVAS_H_DIP - DOCK_BOTTOM_MARGIN_DIP - base * max_mag - 52.0).max(0.0);
        let il = ((rest_left.min(cap.left) - 48.0) * scale).round() as i32;
        let it = (max_pop_top * scale).round() as i32;
        let ir = ((rest_right.max(cap.right) + 48.0) * scale).round() as i32;
        let ib = (ICONS_CANVAS_H_DIP * scale).round() as i32;
        let icon_rgn_px = (il.max(0), it, ir, ib);
        if self.prev_icons_rgn_px != Some(icon_rgn_px) {
            // SAFETY: memotong area jendela ikon agar ruang transparan di sekitar Dock tetap tembus klik.
            unsafe {
                let r1 = CreateRectRgn(icon_rgn_px.0, icon_rgn_px.1, icon_rgn_px.2, icon_rgn_px.3);
                if !r1.is_invalid() {
                    if SetWindowRgn(self.icons_hwnd, Some(r1), false) != 0 {
                        self.prev_icons_rgn_px = Some(icon_rgn_px);
                    } else {
                        let _ = DeleteObject(r1.into());
                    }
                }
            }
        }

        let need_zorder = !self.visible_windows
            || (!animating
                && now.duration_since(self.last_zorder_sync)
                    >= Duration::from_millis(ZORDER_SYNC_MS));
        if need_zorder {
            self.last_zorder_sync = now;
            // SAFETY: menampilkan kedua jendela tanpa fokus dan menjaga urutan Z (backdrop tepat di belakang icons).
            unsafe {
                if !self.visible_windows {
                    if use_backdrop {
                        let _ = ShowWindow(self.backdrop_hwnd, SW_SHOWNOACTIVATE);
                    }
                    let _ = ShowWindow(self.icons_hwnd, SW_SHOWNOACTIVATE);
                    self.visible_windows = true;
                } else if use_backdrop {
                    let _ = ShowWindow(self.backdrop_hwnd, SW_SHOWNOACTIVATE);
                } else {
                    let _ = ShowWindow(self.backdrop_hwnd, SW_HIDE);
                }
                let _ = SetWindowPos(
                    self.icons_hwnd,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                );
                if use_backdrop {
                    let _ = SetWindowPos(
                        self.backdrop_hwnd,
                        Some(self.icons_hwnd),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
                    );
                }
            }
        }
    }

    fn bounce_for(&self, index: usize, now: Instant) -> f32 {
        let Some(item) = self.snapshot.items.get(index) else {
            return 0.0;
        };
        let key = Self::item_id_key(item);
        self.bounces
            .iter()
            .filter(|b| b.item_id == key)
            .map(|b| bounce_offset_dip(now.duration_since(b.started).as_secs_f32()))
            .fold(0.0_f32, f32::max)
    }

    fn draw(&mut self, layout: &DockLayout, now: Instant) {
        if self.gfx.is_none() {
            return;
        }
        // Siapkan bitmap ikon & layout tooltip sebelum mulai menggambar.
        let mut bitmaps: Vec<Option<ID2D1Bitmap1>> = Vec::with_capacity(self.snapshot.items.len());
        let item_keys: Vec<String> = self
            .snapshot
            .items
            .iter()
            .map(|it| it.icon_key.clone())
            .collect();
        if let Some(gfx) = self.gfx.as_mut() {
            for (i, key) in item_keys.iter().enumerate() {
                let is_special = matches!(
                    self.snapshot.items[i].kind,
                    DockItemKind::Start
                        | DockItemKind::TrayToggle
                        | DockItemKind::Downloads { .. }
                        | DockItemKind::Trash { .. }
                );
                if is_special {
                    bitmaps.push(None);
                } else {
                    bitmaps.push(gfx.get_or_load_bitmap(key, now));
                }
            }
        }

        let tip_idx = self.hover_idx.or(self.last_tooltip_idx);
        let tip_data = if self.tooltip_alpha.value > 0.02 {
            tip_idx
                .and_then(|i| self.snapshot.items.get(i).map(|it| (i, it.label.clone())))
                .and_then(|(i, lbl)| {
                    self.gfx
                        .as_mut()
                        .and_then(|g| g.tooltip_layout(&lbl).ok())
                        .map(|(layout, w, h)| TooltipDraw {
                            idx: i,
                            layout,
                            w,
                            h,
                        })
                })
        } else {
            None
        };

        let Some(gfx) = self.gfx.as_ref() else {
            return;
        };
        let dc = &gfx.dc;
        let dw = &gfx.dw;
        // SAFETY: siklus BeginDraw/EndDraw + DXGI Present pada jendela DirectComposition.
        let ok = unsafe {
            dc.BeginDraw();
            dc.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
            let res = self.paint_scene(dc, dw, layout, &bitmaps, tip_data.as_ref(), now);
            let end_res = dc.EndDraw(None, None);
            res.and(end_res)
        };
        if ok.is_err() {
            self.gfx = None;
            return;
        }
        // SAFETY: mempresentasikan backbuffer swapchain ke kompositor.
        let present = unsafe { gfx.swap.Present(0, DXGI_PRESENT(0)) };
        if present.is_err() {
            self.gfx = None;
        }
    }

    unsafe fn paint_scene(
        &self,
        dc: &ID2D1DeviceContext,
        dw: &IDWriteFactory,
        layout: &DockLayout,
        bitmaps: &[Option<ID2D1Bitmap1>],
        tip_data: Option<&TooltipDraw>,
        now: Instant,
    ) -> Result<()> {
        let cap = layout.capsule;
        let alpha = self.slide.value.clamp(0.0, 1.0);
        let op = (self.snapshot.config.opacity as f32 / 100.0).clamp(0.25, 0.95);

        // Bayangan lembut + gaya kapsul sesuai konfigurasi kaca (Liquid Glass, Acrylic, atau Solid).
        fill_round_rect(
            dc,
            [
                cap.left - 1.5,
                cap.top + 3.0,
                cap.right + 1.5,
                cap.bottom + 7.0,
            ],
            cap.radius + 2.0,
            0x000000,
            0.20 * alpha,
        )?;
        match self.snapshot.config.glass {
            DockGlass::Liquid => {
                fill_round_rect(
                    dc,
                    [cap.left, cap.top, cap.right, cap.bottom],
                    cap.radius,
                    0xFFFFFF,
                    0.22 * op * alpha,
                )?;
                stroke_round_rect(
                    dc,
                    [
                        cap.left + 0.5,
                        cap.top + 0.5,
                        cap.right - 0.5,
                        cap.bottom - 0.5,
                    ],
                    cap.radius,
                    0xFFFFFF,
                    0.85 * alpha,
                    1.25,
                )?;
                let spec_br = dc.CreateSolidColorBrush(&rgba(0xFFFFFF, 0.92 * alpha), None)?;
                dc.DrawLine(
                    Vector2 {
                        X: cap.left + cap.radius,
                        Y: cap.top + 1.0,
                    },
                    Vector2 {
                        X: (cap.right - cap.radius).max(cap.left + cap.radius),
                        Y: cap.top + 1.0,
                    },
                    &spec_br,
                    1.0,
                    None,
                );
                stroke_round_rect(
                    dc,
                    [cap.left, cap.top, cap.right, cap.bottom],
                    cap.radius,
                    0x000000,
                    0.14 * alpha,
                    0.8,
                )?;
            }
            DockGlass::Acrylic => {
                fill_round_rect(
                    dc,
                    [cap.left, cap.top, cap.right, cap.bottom],
                    cap.radius,
                    0xF5F7FC,
                    0.18 * op * alpha,
                )?;
                stroke_round_rect(
                    dc,
                    [
                        cap.left + 0.5,
                        cap.top + 0.5,
                        cap.right - 0.5,
                        cap.bottom - 0.5,
                    ],
                    cap.radius,
                    0xFFFFFF,
                    0.48 * alpha,
                    1.0,
                )?;
                stroke_round_rect(
                    dc,
                    [cap.left, cap.top, cap.right, cap.bottom],
                    cap.radius,
                    0x000000,
                    0.14 * alpha,
                    0.8,
                )?;
            }
            DockGlass::Solid => {
                fill_round_rect(
                    dc,
                    [cap.left, cap.top, cap.right, cap.bottom],
                    cap.radius,
                    0xF8FAFC,
                    op.max(0.84) * alpha,
                )?;
                stroke_round_rect(
                    dc,
                    [
                        cap.left + 0.5,
                        cap.top + 0.5,
                        cap.right - 0.5,
                        cap.bottom - 0.5,
                    ],
                    cap.radius,
                    0xCBD5E1,
                    0.85 * alpha,
                    1.0,
                )?;
            }
        }

        // Garis pemisah vertikal frosted antara kelompok aplikasi dan utilitas kanan.
        let div_brush = dc.CreateSolidColorBrush(&rgba(0x1C202A, 0.20 * alpha), None)?;
        for &dx in &layout.dividers_x {
            dc.DrawLine(
                Vector2 {
                    X: dx,
                    Y: cap.top + 10.0,
                },
                Vector2 {
                    X: dx,
                    Y: cap.bottom - 12.0,
                },
                &div_brush,
                1.2,
                None,
            );
        }

        // Gambar setiap slot ikon + titik indikator aplikasi aktif.
        for (i, slot) in layout.slots.iter().enumerate() {
            let Some(item) = self.snapshot.items.get(i) else {
                continue;
            };
            let bounce = self.bounce_for(i, now);
            let bottom = slot.bottom_y - bounce;
            let half = slot.size * 0.5;
            let rect = [slot.cx - half, bottom - slot.size, slot.cx + half, bottom];

            match &item.kind {
                DockItemKind::Start => {
                    draw_start_icon(dc, rect, alpha)?;
                }
                DockItemKind::TrayToggle => {
                    draw_tray_toggle_icon(dc, rect, alpha)?;
                }
                DockItemKind::Downloads { .. } => {
                    draw_downloads_icon(dc, rect, alpha)?;
                }
                DockItemKind::Trash { non_empty } => {
                    draw_trash_icon(dc, rect, *non_empty, alpha)?;
                }
                DockItemKind::App { hwnds, active, .. } => {
                    if let Some(Some(bmp)) = bitmaps.get(i) {
                        let drect = D2D_RECT_F {
                            left: rect[0],
                            top: rect[1],
                            right: rect[2],
                            bottom: rect[3],
                        };
                        dc.DrawBitmap(
                            bmp,
                            Some(&drect),
                            alpha,
                            D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                            None,
                            None,
                        );
                    } else {
                        draw_fallback_badge(dc, dw, rect, &item.label, alpha)?;
                    }
                    if !hwnds.is_empty() {
                        let dot_y = cap.bottom - 5.2;
                        if *active {
                            fill_round_rect(
                                dc,
                                [slot.cx - 5.5, dot_y - 1.7, slot.cx + 5.5, dot_y + 1.7],
                                1.7,
                                0x262B34,
                                0.88 * alpha,
                            )?;
                        } else {
                            let dot_br =
                                dc.CreateSolidColorBrush(&rgba(0x262B34, 0.55 * alpha), None)?;
                            dc.FillEllipse(
                                &D2D1_ELLIPSE {
                                    point: Vector2 {
                                        X: slot.cx,
                                        Y: dot_y,
                                    },
                                    radiusX: 2.0,
                                    radiusY: 2.0,
                                },
                                &dot_br,
                            );
                        }
                    }
                }
            }
        }

        // Tooltip pil frosted terang di atas ikon yang disorot.
        if let Some(tip) = tip_data {
            if let Some(slot) = layout.slots.get(tip.idx) {
                let ta = (self.tooltip_alpha.value * alpha).clamp(0.0, 1.0);
                if ta > 0.02 {
                    let bounce = self.bounce_for(tip.idx, now);
                    let icon_top = slot.bottom_y - slot.size - bounce;
                    let pill_w = tip.w + 22.0;
                    let pill_h = tip.h + 10.0;
                    let pill_cx = slot.cx.clamp(
                        pill_w * 0.5 + 8.0,
                        self.mon.width_dip() - pill_w * 0.5 - 8.0,
                    );
                    let pill_bot = (icon_top - 10.0).max(pill_h + 6.0);
                    let pill_top = pill_bot - pill_h;
                    let pl = pill_cx - pill_w * 0.5;
                    let pr = pill_cx + pill_w * 0.5;

                    fill_round_rect(dc, [pl, pill_top, pr, pill_bot], 8.0, 0xF8FAFC, 0.95 * ta)?;
                    stroke_round_rect(
                        dc,
                        [pl + 0.5, pill_top + 0.5, pr - 0.5, pill_bot - 0.5],
                        8.0,
                        0x000000,
                        0.12 * ta,
                        1.0,
                    )?;
                    let tbrush = dc.CreateSolidColorBrush(&rgba(0x181C24, 0.96 * ta), None)?;
                    dc.DrawTextLayout(
                        Vector2 {
                            X: pl + 11.0,
                            Y: pill_top + 5.0,
                        },
                        &tip.layout,
                        &tbrush,
                        D2D1_DRAW_TEXT_OPTIONS_NONE,
                    );
                }
            }
        }
        Ok(())
    }

    fn handle_left_down(&mut self, x_dip: f32, y_dip: f32) {
        if let Some(idx) = hit_test_slot(&self.last_layout, x_dip, y_dip) {
            self.drag_start = Some((idx, x_dip, false));
        }
    }

    fn handle_mouse_move(&mut self, x_dip: f32, y_dip: f32) {
        self.cursor_in_canvas = Some((x_dip, y_dip));
        if let Some((start_idx, start_x, mut dragged)) = self.drag_start {
            if !dragged && (x_dip - start_x).abs() > 10.0 {
                dragged = true;
                self.drag_start = Some((start_idx, start_x, true));
            }
            if dragged {
                if let Some(target_idx) = hit_test_slot(&self.last_layout, x_dip, y_dip) {
                    let is_start_pin = matches!(
                        self.snapshot.items.get(start_idx),
                        Some(DockItem {
                            kind: DockItemKind::App { pinned: true, .. },
                            ..
                        })
                    );
                    let is_target_pin = matches!(
                        self.snapshot.items.get(target_idx),
                        Some(DockItem {
                            kind: DockItemKind::App { pinned: true, .. },
                            ..
                        })
                    );
                    if start_idx != target_idx && is_start_pin && is_target_pin {
                        dock::reorder_pinned_slot(start_idx, target_idx);
                        self.drag_start = Some((target_idx, x_dip, true));
                        self.sync_snapshot();
                    }
                }
            }
        }
        let now = Instant::now();
        if now.duration_since(self.last_frame) >= Duration::from_millis(8) {
            self.step_and_render(now);
        } else {
            self.frame_timer.arm_if_sooner(Duration::from_millis(8));
        }
    }

    fn prepare_quick_utilities_menu(
        &mut self,
    ) -> Option<windows_sys::Win32::UI::WindowsAndMessaging::HMENU> {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            AppendMenuW, CreatePopupMenu, MF_SEPARATOR, MF_STRING,
        };
        const CMD_QUICK_SETTINGS: u32 = 301;
        const CMD_NOTIF_CENTER: u32 = 302;
        const CMD_TASKMGR: u32 = 303;
        const CMD_SETTINGS: u32 = 201;
        const CMD_DISABLE_DOCK: u32 = 202;

        // SAFETY: membuat HMENU lokal pada thread UI; loop modal dijalankan setelah RefCell dilepas.
        let hmenu = unsafe {
            let hmenu = CreatePopupMenu();
            if hmenu.is_null() {
                return None;
            }
            let append_str = |id: u32, text: &str| {
                let w: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
                let _ = AppendMenuW(hmenu, MF_STRING, id as usize, w.as_ptr());
            };
            append_str(CMD_QUICK_SETTINGS, "Quick Settings Windows (Win+A)");
            append_str(CMD_NOTIF_CENTER, "Pusat Notifikasi & Kalender (Win+N)");
            append_str(CMD_TASKMGR, "Task Manager");
            let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, std::ptr::null());
            append_str(CMD_SETTINGS, "Pengaturan GogoDock…");
            append_str(CMD_DISABLE_DOCK, "Matikan GogoDock (Pulihkan Taskbar)");
            hmenu
        };
        self.menu_open = true;
        Some(hmenu)
    }

    fn handle_left_up(
        &mut self,
        x_dip: f32,
        y_dip: f32,
    ) -> Option<windows_sys::Win32::UI::WindowsAndMessaging::HMENU> {
        let drag = self.drag_start.take();
        if let Some((idx, _, was_drag)) = drag {
            if !was_drag {
                if let Some(hit) = hit_test_slot(&self.last_layout, x_dip, y_dip) {
                    if hit == idx {
                        if matches!(
                            self.snapshot.items.get(idx).map(|it| &it.kind),
                            Some(DockItemKind::TrayToggle)
                        ) {
                            return self.prepare_quick_utilities_menu();
                        }
                        let bounced = dock::activate_item(idx);
                        if bounced {
                            if let Some(item) = self.snapshot.items.get(idx) {
                                self.bounces.push(BounceAnim {
                                    item_id: Self::item_id_key(item),
                                    started: Instant::now(),
                                });
                            }
                        }
                        self.frame_timer.arm_if_sooner(Duration::from_millis(8));
                    }
                }
            }
        }
        None
    }

    fn apply_quick_utilities_choice(&mut self, chosen: u32) {
        self.menu_open = false;
        match chosen {
            301 => dock::open_quick_settings(),
            302 => dock::open_notification_center(),
            303 => dock::open_task_manager(),
            201 => dock::open_dock_settings(),
            202 => dock::set_enabled_from_ui(false),
            _ => {}
        }
        self.frame_timer.arm_if_sooner(Duration::from_millis(8));
    }

    fn prepare_context_menu(
        &mut self,
        x_dip: f32,
        y_dip: f32,
    ) -> (
        Option<usize>,
        Option<windows_sys::Win32::UI::WindowsAndMessaging::HMENU>,
    ) {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            AppendMenuW, CreatePopupMenu, MF_GRAYED, MF_SEPARATOR, MF_STRING,
        };

        let slot_idx = hit_test_slot(&self.last_layout, x_dip, y_dip);
        const CMD_OPEN: u32 = 101;
        const CMD_NEW_WINDOW: u32 = 102;
        const CMD_PIN_TOGGLE: u32 = 103;
        const CMD_MOVE_LEFT: u32 = 104;
        const CMD_MOVE_RIGHT: u32 = 105;
        const CMD_CLOSE: u32 = 106;
        const CMD_EMPTY_TRASH: u32 = 107;
        const CMD_MINIMIZE: u32 = 108;
        const CMD_SETTINGS: u32 = 201;
        const CMD_DISABLE_DOCK: u32 = 202;

        // SAFETY: membuat HMENU lokal dan mengisinya dari snapshot saat ini; tidak memanggil modal loop di sini.
        let hmenu = unsafe {
            let hmenu = CreatePopupMenu();
            if hmenu.is_null() {
                return (slot_idx, None);
            }
            let append_str = |id: u32, text: &str, disabled: bool| {
                let w: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
                let flags = if disabled {
                    MF_STRING | MF_GRAYED
                } else {
                    MF_STRING
                };
                let _ = AppendMenuW(hmenu, flags, id as usize, w.as_ptr());
            };
            let append_sep = || {
                let _ = AppendMenuW(hmenu, MF_SEPARATOR, 0, std::ptr::null());
            };

            if let Some(idx) = slot_idx {
                if let Some(item) = self.snapshot.items.get(idx) {
                    match &item.kind {
                        DockItemKind::Start => {
                            append_str(CMD_OPEN, "Buka Menu Start", false);
                            append_sep();
                        }
                        DockItemKind::TrayToggle => {}
                        DockItemKind::App { pinned, hwnds, .. } => {
                            let open_lbl = if hwnds.is_empty() {
                                "Buka"
                            } else {
                                "Tampilkan"
                            };
                            append_str(CMD_OPEN, open_lbl, false);
                            append_str(CMD_NEW_WINDOW, "Jendela Baru", false);
                            append_sep();
                            append_str(
                                CMD_PIN_TOGGLE,
                                if *pinned {
                                    "Lepas dari Dock"
                                } else {
                                    "Sematkan di Dock"
                                },
                                false,
                            );
                            if *pinned {
                                let prev_is_pin = idx > 0
                                    && matches!(
                                        self.snapshot.items.get(idx - 1),
                                        Some(DockItem {
                                            kind: DockItemKind::App { pinned: true, .. },
                                            ..
                                        })
                                    );
                                append_str(CMD_MOVE_LEFT, "Geser ke Kiri", !prev_is_pin);
                                let next_is_pin = matches!(
                                    self.snapshot.items.get(idx + 1),
                                    Some(DockItem {
                                        kind: DockItemKind::App { pinned: true, .. },
                                        ..
                                    })
                                );
                                append_str(CMD_MOVE_RIGHT, "Geser ke Kanan", !next_is_pin);
                            }
                            if !hwnds.is_empty() {
                                append_sep();
                                append_str(CMD_MINIMIZE, "Perkecil", false);
                                append_str(CMD_CLOSE, "Tutup Aplikasi", false);
                            }
                            append_sep();
                        }
                        DockItemKind::Downloads { .. } => {
                            append_str(CMD_OPEN, "Buka Folder Downloads", false);
                            append_sep();
                        }
                        DockItemKind::Trash { non_empty } => {
                            append_str(CMD_OPEN, "Buka Recycle Bin", false);
                            append_str(CMD_EMPTY_TRASH, "Kosongkan Recycle Bin…", !*non_empty);
                            append_sep();
                        }
                    }
                }
            }

            append_str(CMD_SETTINGS, "Pengaturan GogoDock…", false);
            append_str(
                CMD_DISABLE_DOCK,
                "Matikan GogoDock (Pulihkan Taskbar)",
                false,
            );
            hmenu
        };
        self.menu_open = true;
        (slot_idx, Some(hmenu))
    }

    fn apply_context_menu_choice(&mut self, slot_idx: Option<usize>, chosen: u32) {
        self.menu_open = false;
        const CMD_OPEN: u32 = 101;
        const CMD_NEW_WINDOW: u32 = 102;
        const CMD_PIN_TOGGLE: u32 = 103;
        const CMD_MOVE_LEFT: u32 = 104;
        const CMD_MOVE_RIGHT: u32 = 105;
        const CMD_CLOSE: u32 = 106;
        const CMD_EMPTY_TRASH: u32 = 107;
        const CMD_MINIMIZE: u32 = 108;
        const CMD_SETTINGS: u32 = 201;
        const CMD_DISABLE_DOCK: u32 = 202;

        match chosen {
            CMD_OPEN => {
                if let Some(idx) = slot_idx {
                    if dock::activate_item(idx) {
                        if let Some(item) = self.snapshot.items.get(idx) {
                            self.bounces.push(BounceAnim {
                                item_id: Self::item_id_key(item),
                                started: Instant::now(),
                            });
                        }
                    }
                }
            }
            CMD_NEW_WINDOW => {
                if let Some(idx) = slot_idx {
                    if dock::launch_new_window(idx) {
                        if let Some(item) = self.snapshot.items.get(idx) {
                            self.bounces.push(BounceAnim {
                                item_id: Self::item_id_key(item),
                                started: Instant::now(),
                            });
                        }
                    }
                }
            }
            CMD_PIN_TOGGLE => {
                if let Some(idx) = slot_idx {
                    dock::toggle_pin(idx);
                }
            }
            CMD_MOVE_LEFT => {
                if let Some(idx) = slot_idx {
                    dock::move_pin(idx, -1);
                }
            }
            CMD_MOVE_RIGHT => {
                if let Some(idx) = slot_idx {
                    dock::move_pin(idx, 1);
                }
            }
            CMD_CLOSE => {
                if let Some(idx) = slot_idx {
                    dock::close_app(idx);
                    dock::request_refresh();
                }
            }
            CMD_MINIMIZE => {
                if let Some(idx) = slot_idx {
                    dock::minimize_app(idx);
                }
            }
            CMD_EMPTY_TRASH => {
                dock::empty_trash(self.icons_hwnd.0 as isize);
            }
            CMD_SETTINGS => dock::open_dock_settings(),
            CMD_DISABLE_DOCK => dock::set_enabled_from_ui(false),
            _ => {}
        }
        self.frame_timer.arm_if_sooner(Duration::from_millis(8));
    }
}

// ------------------------------------------------ Pembantu Gambar Direct2D

fn rgba(hex: u32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((hex >> 16) & 0xFF) as f32 / 255.0,
        g: ((hex >> 8) & 0xFF) as f32 / 255.0,
        b: (hex & 0xFF) as f32 / 255.0,
        a: a.clamp(0.0, 1.0),
    }
}

unsafe fn fill_round_rect(
    dc: &ID2D1DeviceContext,
    [l, t, r, b]: [f32; 4],
    radius: f32,
    hex: u32,
    alpha: f32,
) -> Result<()> {
    let br = dc.CreateSolidColorBrush(&rgba(hex, alpha), None)?;
    dc.FillRoundedRectangle(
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
    Ok(())
}

unsafe fn stroke_round_rect(
    dc: &ID2D1DeviceContext,
    [l, t, r, b]: [f32; 4],
    radius: f32,
    hex: u32,
    alpha: f32,
    width: f32,
) -> Result<()> {
    let br = dc.CreateSolidColorBrush(&rgba(hex, alpha), None)?;
    dc.DrawRoundedRectangle(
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
    Ok(())
}

unsafe fn draw_fallback_badge(
    dc: &ID2D1DeviceContext,
    dw: &IDWriteFactory,
    rect: [f32; 4],
    label: &str,
    alpha: f32,
) -> Result<()> {
    let w = rect[2] - rect[0];
    let radius = w * 0.24;
    let hash = label
        .bytes()
        .fold(0u32, |acc, b| acc.wrapping_mul(31).wrapping_add(b as u32));
    const PALETTE: [u32; 6] = [0x2F7CF6, 0x34C759, 0xAF52DE, 0xFF9500, 0xFF3B30, 0x00A8C6];
    let bg = PALETTE[(hash as usize) % PALETTE.len()];
    fill_round_rect(dc, rect, radius, bg, 0.92 * alpha)?;
    stroke_round_rect(dc, rect, radius, 0xFFFFFF, 0.28 * alpha, 1.0)?;

    let initial: String = label
        .chars()
        .find(|c| c.is_alphanumeric())
        .unwrap_or('A')
        .to_uppercase()
        .collect();
    let wide: Vec<u16> = initial.encode_utf16().collect();
    let fmt = dw.CreateTextFormat(
        FONT,
        None,
        DWRITE_FONT_WEIGHT_BOLD,
        DWRITE_FONT_STYLE_NORMAL,
        DWRITE_FONT_STRETCH_NORMAL,
        (w * 0.44).clamp(12.0, 34.0),
        w!("id-ID"),
    )?;
    fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
    fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
    let layout = dw.CreateTextLayout(&wide, &fmt, w, w)?;
    let br = dc.CreateSolidColorBrush(&rgba(0xFFFFFF, 0.96 * alpha), None)?;
    dc.DrawTextLayout(
        Vector2 {
            X: rect[0],
            Y: rect[1],
        },
        &layout,
        &br,
        D2D1_DRAW_TEXT_OPTIONS_NONE,
    );
    Ok(())
}

unsafe fn draw_start_icon(dc: &ID2D1DeviceContext, rect: [f32; 4], alpha: f32) -> Result<()> {
    let [l, t, r, b] = rect;
    let w = r - l;
    let h = b - t;
    let pad = w * 0.14;
    let gap = (w * 0.055).max(1.5);
    let tile_w = (w - pad * 2.0 - gap) * 0.5;
    let tile_h = (h - pad * 2.0 - gap) * 0.5;
    let x0 = l + pad;
    let y0 = t + pad;
    let x1 = x0 + tile_w + gap;
    let y1 = y0 + tile_h + gap;
    let rad = (tile_w * 0.14).max(1.5);

    fill_round_rect(dc, [x0, y0, x0 + tile_w, y0 + tile_h], rad, 0x33A1FF, alpha)?;
    fill_round_rect(dc, [x1, y0, x1 + tile_w, y0 + tile_h], rad, 0x1D88F5, alpha)?;
    fill_round_rect(dc, [x0, y1, x0 + tile_w, y1 + tile_h], rad, 0x1478EA, alpha)?;
    fill_round_rect(dc, [x1, y1, x1 + tile_w, y1 + tile_h], rad, 0x0062CF, alpha)?;
    Ok(())
}

unsafe fn draw_tray_toggle_icon(dc: &ID2D1DeviceContext, rect: [f32; 4], alpha: f32) -> Result<()> {
    let [l, t, r, b] = rect;
    let w = r - l;
    let cx = (l + r) * 0.5;
    let cy = (t + b) * 0.5;
    let rad = w * 0.42;

    let bg = dc.CreateSolidColorBrush(&rgba(0x2D323A, 0.94 * alpha), None)?;
    dc.FillEllipse(
        &D2D1_ELLIPSE {
            point: Vector2 { X: cx, Y: cy },
            radiusX: rad,
            radiusY: rad,
        },
        &bg,
    );
    let rim = dc.CreateSolidColorBrush(&rgba(0xFFFFFF, 0.16 * alpha), None)?;
    dc.DrawEllipse(
        &D2D1_ELLIPSE {
            point: Vector2 { X: cx, Y: cy },
            radiusX: rad,
            radiusY: rad,
        },
        &rim,
        1.0,
        None,
    );

    let chev = dc.CreateSolidColorBrush(&rgba(0xFFFFFF, 0.95 * alpha), None)?;
    let sw = (w * 0.055).clamp(1.6, 2.8);
    let dx = w * 0.14;
    let dy = w * 0.08;
    dc.DrawLine(
        Vector2 {
            X: cx - dx,
            Y: cy + dy * 0.45,
        },
        Vector2 {
            X: cx,
            Y: cy - dy * 0.85,
        },
        &chev,
        sw,
        None,
    );
    dc.DrawLine(
        Vector2 {
            X: cx + dx,
            Y: cy + dy * 0.45,
        },
        Vector2 {
            X: cx,
            Y: cy - dy * 0.85,
        },
        &chev,
        sw,
        None,
    );
    Ok(())
}

unsafe fn draw_downloads_icon(dc: &ID2D1DeviceContext, rect: [f32; 4], alpha: f32) -> Result<()> {
    let [l, t, r, b] = rect;
    let w = r - l;
    let h = b - t;
    // Tab belakang folder teal
    fill_round_rect(
        dc,
        [l + w * 0.08, t + h * 0.15, l + w * 0.46, t + h * 0.40],
        w * 0.08,
        0x249BAE,
        alpha,
    )?;
    // Badan utama folder teal cerah seperti referensi
    fill_round_rect(
        dc,
        [l + w * 0.06, t + h * 0.24, r - w * 0.06, b - h * 0.10],
        w * 0.14,
        0x48C7D7,
        alpha,
    )?;
    stroke_round_rect(
        dc,
        [l + w * 0.06, t + h * 0.24, r - w * 0.06, b - h * 0.10],
        w * 0.14,
        0xFFFFFF,
        0.35 * alpha,
        1.0,
    )?;
    let cx = (l + r) * 0.5;
    let cy = t + h * 0.57;
    let arrow = dc.CreateSolidColorBrush(&rgba(0xFFFFFF, 0.96 * alpha), None)?;
    let sw = (w * 0.070).clamp(1.8, 3.6);
    dc.DrawLine(
        Vector2 {
            X: cx,
            Y: cy - h * 0.11,
        },
        Vector2 {
            X: cx,
            Y: cy + h * 0.09,
        },
        &arrow,
        sw,
        None,
    );
    dc.DrawLine(
        Vector2 {
            X: cx - w * 0.09,
            Y: cy + h * 0.01,
        },
        Vector2 {
            X: cx,
            Y: cy + h * 0.10,
        },
        &arrow,
        sw,
        None,
    );
    dc.DrawLine(
        Vector2 {
            X: cx + w * 0.09,
            Y: cy + h * 0.01,
        },
        Vector2 {
            X: cx,
            Y: cy + h * 0.10,
        },
        &arrow,
        sw,
        None,
    );
    Ok(())
}

unsafe fn draw_trash_icon(
    dc: &ID2D1DeviceContext,
    rect: [f32; 4],
    non_empty: bool,
    alpha: f32,
) -> Result<()> {
    let [l, t, r, b] = rect;
    let w = r - l;
    let h = b - t;

    if non_empty {
        fill_round_rect(
            dc,
            [l + w * 0.26, t + h * 0.12, l + w * 0.56, t + h * 0.34],
            w * 0.05,
            0xFFFFFF,
            0.96 * alpha,
        )?;
        fill_round_rect(
            dc,
            [l + w * 0.45, t + h * 0.15, r - w * 0.23, t + h * 0.34],
            w * 0.05,
            0xDFE6F0,
            0.94 * alpha,
        )?;
    }

    // Badan keranjang putih perak terang ala macOS.
    let factory = dc.GetFactory()?;
    let geo = factory.CreatePathGeometry()?;
    let sink = geo.Open()?;
    sink.BeginFigure(
        Vector2 {
            X: l + w * 0.20,
            Y: t + h * 0.27,
        },
        D2D1_FIGURE_BEGIN_FILLED,
    );
    sink.AddLine(Vector2 {
        X: r - w * 0.20,
        Y: t + h * 0.27,
    });
    sink.AddLine(Vector2 {
        X: r - w * 0.27,
        Y: b - h * 0.10,
    });
    sink.AddLine(Vector2 {
        X: l + w * 0.27,
        Y: b - h * 0.10,
    });
    sink.EndFigure(D2D1_FIGURE_END_CLOSED);
    sink.Close()?;

    let body_br = dc.CreateSolidColorBrush(&rgba(0xF3F6FA, 0.94 * alpha), None)?;
    dc.FillGeometry(&geo, &body_br, None);
    let edge_br = dc.CreateSolidColorBrush(&rgba(0x8F98AA, 0.72 * alpha), None)?;
    dc.DrawGeometry(&geo, &edge_br, 1.2, None);

    // Bibir atas keranjang + garis rusuk bersih.
    fill_round_rect(
        dc,
        [l + w * 0.17, t + h * 0.22, r - w * 0.17, t + h * 0.29],
        w * 0.04,
        0xFFFFFF,
        0.98 * alpha,
    )?;
    stroke_round_rect(
        dc,
        [l + w * 0.17, t + h * 0.22, r - w * 0.17, t + h * 0.29],
        w * 0.04,
        0x8F98AA,
        0.55 * alpha,
        1.0,
    )?;
    let rib_br = dc.CreateSolidColorBrush(&rgba(0x8F98AA, 0.55 * alpha), None)?;
    for frac in [0.39_f32, 0.50, 0.61] {
        dc.DrawLine(
            Vector2 {
                X: l + w * frac,
                Y: t + h * 0.34,
            },
            Vector2 {
                X: l + w * (0.5 + (frac - 0.5) * 0.76),
                Y: b - h * 0.15,
            },
            &rib_br,
            1.3,
            None,
        );
    }
    Ok(())
}

// ------------------------------------------------ Loop Jendela & WndProc

fn run() -> Result<()> {
    // SAFETY: membuat dua jendela native pada satu thread UI dedicated lalu menjalankan loop pesan.
    unsafe {
        let instance = GetModuleHandleW(None)?;
        let back_class = w!("GogoJarvisDockBackdrop");
        let icons_class = w!("GogoJarvisDockIcons");

        let back_wc = WNDCLASSW {
            lpfnWndProc: Some(backdrop_wndproc),
            hInstance: instance.into(),
            lpszClassName: back_class,
            ..Default::default()
        };
        let icons_wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance.into(),
            lpszClassName: icons_class,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        RegisterClassW(&back_wc);
        RegisterClassW(&icons_wc);

        let backdrop_hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            back_class,
            w!("GogoJarvisDockBackdrop"),
            WS_POPUP,
            0,
            0,
            320,
            120,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        enable_dwm_frame(backdrop_hwnd);
        let initial_cfg = dock::snapshot().config;
        apply_backdrop_style(
            backdrop_hwnd,
            initial_cfg.glass,
            initial_cfg.opacity,
            initial_cfg.blur,
        );

        let icons_hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW
                | WS_EX_TOPMOST
                | WS_EX_NOACTIVATE
                | WS_EX_NOREDIRECTIONBITMAP
                | WS_EX_LAYERED,
            icons_class,
            w!("GogoJarvisDock"),
            WS_POPUP,
            0,
            0,
            320,
            220,
            None,
            None,
            Some(instance.into()),
            None,
        )?;
        SetLayeredWindowAttributes(icons_hwnd, Default::default(), 255, LWA_ALPHA)?;

        let mut view = Box::new(RefCell::new(View::new(icons_hwnd, backdrop_hwnd)));
        view.get_mut().applied_backdrop =
            Some((initial_cfg.glass, initial_cfg.opacity, initial_cfg.blur));
        view.get_mut().sync_monitor_geometry();
        view.get_mut().step_and_render(Instant::now());

        SetWindowLongPtrW(icons_hwnd, GWLP_USERDATA, Box::into_raw(view) as isize);
        ICONS_HWND_RAW.store(icons_hwnd.0 as isize, Ordering::SeqCst);

        let mut msg = MSG::default();
        'msg_loop: loop {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    break 'msg_loop;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            let wait_handle = (GetWindowLongPtrW(icons_hwnd, GWLP_USERDATA)
                as *const RefCell<View>)
                .as_ref()
                .and_then(|cell| {
                    cell.try_borrow_mut().ok().and_then(|mut v| {
                        if v.frame_timer.due_at.is_some_and(|d| Instant::now() >= d) {
                            v.step_and_render(Instant::now());
                        }
                        v.frame_timer.wait_handle()
                    })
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
            if res == windows_sys::Win32::Foundation::WAIT_OBJECT_0 && count == 1 {
                if let Some(cell) =
                    (GetWindowLongPtrW(icons_hwnd, GWLP_USERDATA) as *const RefCell<View>).as_ref()
                {
                    if let Ok(mut v) = cell.try_borrow_mut() {
                        v.step_and_render(Instant::now());
                    }
                }
            }
        }
        ICONS_HWND_RAW.store(0, Ordering::SeqCst);
        let raw = SetWindowLongPtrW(icons_hwnd, GWLP_USERDATA, 0) as *mut RefCell<View>;
        if !raw.is_null() {
            drop(Box::from_raw(raw));
        }
        let _ = DestroyWindow(backdrop_hwnd);
    }
    Ok(())
}

fn lparam_dip(lparam: LPARAM, scale: f32) -> (f32, f32) {
    let x = (lparam.0 & 0xFFFF) as i16 as f32 / scale;
    let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as f32 / scale;
    (x, y)
}

unsafe extern "system" fn backdrop_wndproc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

unsafe fn show_popup_menu(
    hwnd: HWND,
    hmenu: windows_sys::Win32::UI::WindowsAndMessaging::HMENU,
) -> u32 {
    use windows_sys::Win32::Foundation::POINT as SysPoint;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DestroyMenu, GetCursorPos, TrackPopupMenuEx, TPM_BOTTOMALIGN, TPM_LEFTALIGN, TPM_RETURNCMD,
        TPM_RIGHTBUTTON,
    };
    let mut pt = SysPoint { x: 0, y: 0 };
    let _ = GetCursorPos(&mut pt);
    let _ = SetForegroundWindow(hwnd);
    // Borrow RefCell telah dilepas sebelum TrackPopupMenuEx memompa pesan bersarang.
    let chosen = TrackPopupMenuEx(
        hmenu,
        TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_LEFTALIGN,
        pt.x,
        pt.y,
        hwnd.0,
        std::ptr::null(),
    ) as u32;
    let _ = DestroyMenu(hmenu);
    chosen
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let cell = (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const RefCell<View>).as_ref();
    match msg {
        WM_WAKE => {
            if let Some(c) = cell {
                if let Ok(mut v) = c.try_borrow_mut() {
                    v.force_draw = true;
                    v.step_and_render(Instant::now());
                }
            }
            LRESULT(0)
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED => {
            if let Some(c) = cell {
                if let Ok(mut v) = c.try_borrow_mut() {
                    v.sync_monitor_geometry();
                    v.force_draw = true;
                    v.step_and_render(Instant::now());
                }
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            if let Some(c) = cell {
                if let Ok(mut v) = c.try_borrow_mut() {
                    let (x, y) = lparam_dip(lparam, v.mon.scale());
                    v.handle_mouse_move(x, y);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONDOWN => {
            if let Some(c) = cell {
                if let Ok(mut v) = c.try_borrow_mut() {
                    let (x, y) = lparam_dip(lparam, v.mon.scale());
                    v.handle_left_down(x, y);
                }
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if let Some(c) = cell {
                let maybe_tray_menu = c.try_borrow_mut().ok().and_then(|mut v| {
                    let (x, y) = lparam_dip(lparam, v.mon.scale());
                    v.handle_left_up(x, y)
                });
                if let Some(hmenu) = maybe_tray_menu {
                    let chosen = show_popup_menu(hwnd, hmenu);
                    if let Ok(mut v) = c.try_borrow_mut() {
                        v.apply_quick_utilities_choice(chosen);
                    }
                }
            }
            LRESULT(0)
        }
        WM_RBUTTONUP => {
            if let Some(c) = cell {
                let prepared = c.try_borrow_mut().ok().map(|mut v| {
                    let (x, y) = lparam_dip(lparam, v.mon.scale());
                    v.prepare_context_menu(x, y)
                });
                if let Some((slot_idx, Some(hmenu))) = prepared {
                    let chosen = show_popup_menu(hwnd, hmenu);
                    if let Ok(mut v) = c.try_borrow_mut() {
                        v.apply_context_menu_choice(slot_idx, chosen);
                    }
                }
            }
            LRESULT(0)
        }
        WM_CLOSE => {
            ICONS_HWND_RAW.store(0, Ordering::SeqCst);
            let _ = DestroyWindow(hwnd);
            LRESULT(0)
        }
        WM_NCDESTROY => {
            let ptr = SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0) as *mut RefCell<View>;
            if !ptr.is_null() {
                drop(Box::from_raw(ptr));
            }
            PostQuitMessage(0);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}
