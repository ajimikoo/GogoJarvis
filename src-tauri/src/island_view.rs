//! Penggambar overlay Jarvis native: jendela Win32 + DirectComposition + Direct2D/DirectWrite.
//!
//! Hanya aktif saat fitur Jarvis membutuhkannya (mendengar, memproses, bicara, dikte,
//! alarm berbunyi, hitung mundur timer, progres unduhan, ajakan suara, atau sapaan).
//! Saat Jarvis diam dan tidak ada aktivitas, jendela disembunyikan sepenuhnya (0% CPU).

use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::OnceLock;
use std::time::Instant;

use tauri::AppHandle;
use windows::core::{w, Error, Interface, Result};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F,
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
    GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_numerics::{Matrix3x2, Vector2};

use crate::assistant::AssistantState;
use crate::island_anim::{
    frame_interval_ms, pick_mode, wave, Mode, Smooth, ALARM_WIDTH, BUBBLE_WIDTH, CARD_WIDTH,
    DOWNLOAD_WIDTH, TIMER_WIDTH, TOP_MARGIN, WIN_H, WIN_W,
};
use crate::mascot::{self, Animator, Eyes, Inputs, Mood, Mouth, Pose};
use crate::overlay::{self, DownloadPhase, Model};

const WM_MODEL: u32 = WM_APP + 1;
const FRAME_TIMER: usize = 1;
const GRAPHICS_RETRY_MS: u32 = 500;
const MINI_H: f32 = 38.0;

const BG_DARK: u32 = 0x0a0a0c;
const BORDER_SUBTLE: u32 = 0xffffff;
const WHITE: u32 = 0xffffff;
const SIGNAL: u32 = 0xff6a33;
const INDIGO: u32 = 0x6366f1;
const GREEN: u32 = 0x30d158;
const RED: u32 = 0xff453a;

static TARGET_HWND: AtomicIsize = AtomicIsize::new(0);
static APP: OnceLock<AppHandle> = OnceLock::new();

pub fn wake() {
    let raw = TARGET_HWND.load(Ordering::Relaxed);
    if raw != 0 {
        // SAFETY: HWND dimiliki thread penggambar dan pesan WM_MODEL aman dikirim lintas thread.
        unsafe {
            let _ = PostMessageW(Some(HWND(raw as *mut _)), WM_MODEL, WPARAM(0), LPARAM(0));
        }
    }
}

pub fn start(app: AppHandle) {
    let _ = APP.set(app);
    let _ = std::thread::Builder::new()
        .name("jarvis-overlay".into())
        .spawn(run_thread);
}

fn fullscreen_busy() -> bool {
    use windows_sys::Win32::UI::Shell::{
        SHQueryUserNotificationState, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
    };
    let mut state = 0;
    // SAFETY: menulis satu nilai enum ke variabel lokal.
    let hr = unsafe { SHQueryUserNotificationState(&mut state) };
    hr == 0 && matches!(state, QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE)
}

fn color(rgb: u32, a: f32) -> D2D1_COLOR_F {
    D2D1_COLOR_F {
        r: ((rgb >> 16) & 0xff) as f32 / 255.0,
        g: ((rgb >> 8) & 0xff) as f32 / 255.0,
        b: (rgb & 0xff) as f32 / 255.0,
        a: a.clamp(0.0, 1.0),
    }
}

struct Gfx {
    swap: IDXGISwapChain1,
    dc: ID2D1DeviceContext,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    _dcomp: IDCompositionDevice,
    dw: IDWriteFactory,
    _dpi: u32,
}

impl Gfx {
    fn new(hwnd: HWND) -> Result<Self> {
        unsafe {
            let dpi = GetDpiForWindow(hwnd).max(96);
            let scale = dpi as f32 / 96.0;
            let pw = (WIN_W * scale).round().max(1.0) as u32;
            let ph = (WIN_H * scale).round().max(1.0) as u32;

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
                _dpi: dpi,
            })
        }
    }
}

struct View {
    hwnd: HWND,
    gfx: Option<Gfx>,
    model: Model,
    mode: Mode,
    w: Smooth,
    h: Smooth,
    alpha: Smooth,
    animator: Animator,
    started: Instant,
    last_frame: Instant,
    last_clickthrough: Option<bool>,
    visible: bool,
    alarm_rect: Option<D2D_RECT_F>,
    invite_rect: Option<D2D_RECT_F>,
}

impl View {
    fn new(hwnd: HWND) -> Self {
        let model = overlay::snapshot();
        let mode = pick_mode(&model);
        Self {
            hwnd,
            gfx: Gfx::new(hwnd).ok(),
            model,
            mode,
            w: Smooth::new(180.0),
            h: Smooth::new(MINI_H),
            alpha: Smooth::new(0.0),
            animator: Animator::new(Instant::now()),
            started: Instant::now(),
            last_frame: Instant::now(),
            last_clickthrough: None,
            visible: false,
            alarm_rect: None,
            invite_rect: None,
        }
    }

    fn position_window(&self) {
        unsafe {
            let dpi = GetDpiForWindow(self.hwnd).max(96);
            let scale = dpi as f32 / 96.0;
            let pw = (WIN_W * scale).round() as i32;
            let ph = (WIN_H * scale).round() as i32;
            let mon = MonitorFromPoint(
                windows::Win32::Foundation::POINT { x: 0, y: 0 },
                MONITOR_DEFAULTTOPRIMARY,
            );
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let _ = GetMonitorInfoW(mon, &mut info);
            let x = info.rcMonitor.left + ((info.rcMonitor.right - info.rcMonitor.left) - pw) / 2;
            let y = info.rcMonitor.top;
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                x,
                y,
                pw,
                ph,
                SWP_NOACTIVATE | SWP_NOOWNERZORDER,
            );
        }
    }

    fn set_clickthrough(&mut self, through: bool) {
        if self.last_clickthrough == Some(through) {
            return;
        }
        self.last_clickthrough = Some(through);
        unsafe {
            let style = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            let next = if through {
                style | WS_EX_TRANSPARENT.0 as isize
            } else {
                style & !(WS_EX_TRANSPARENT.0 as isize)
            };
            if next != style {
                SetWindowLongPtrW(self.hwnd, GWL_EXSTYLE, next);
            }
        }
    }

    fn refresh_model(&mut self) {
        let now = Instant::now();
        overlay::clear_expired_greeting(now);
        overlay::clear_expired_voice_invite(now);
        self.model = overlay::snapshot();
        self.mode = pick_mode(&self.model);

        let mood = match self.mode {
            Mode::Alarm => Mood::Oops,
            Mode::Compact | Mode::Card => match self.model.assistant.state {
                AssistantState::Listening => Mood::Listen,
                AssistantState::Thinking => Mood::Think,
                AssistantState::Speaking => Mood::Speak,
                AssistantState::Idle => Mood::Idle,
            },
            Mode::Greeting => Mood::Greet,
            _ => Mood::Idle,
        };
        self.animator.set_mood(mood, now);

        let (tw, th, ta) = match self.mode {
            Mode::Hidden => (self.w.value, self.h.value, 0.0),
            Mode::Alarm => (ALARM_WIDTH, 76.0, 1.0),
            Mode::Compact => (210.0, MINI_H, 1.0),
            Mode::Card => (CARD_WIDTH, self.estimate_card_height(), 1.0),
            Mode::VoiceInvite => (BUBBLE_WIDTH, 52.0, 1.0),
            Mode::Greeting => (BUBBLE_WIDTH, 44.0, 1.0),
            Mode::Download => (DOWNLOAD_WIDTH, 44.0, 1.0),
            Mode::Timer => (TIMER_WIDTH, MINI_H, 1.0),
        };
        let hide_for_fs = self.mode == Mode::Timer && fullscreen_busy();
        self.w.target = tw;
        self.h.target = th;
        self.alpha.target = if hide_for_fs { 0.0 } else { ta };

        let clickable = matches!(self.mode, Mode::Alarm | Mode::VoiceInvite);
        self.set_clickthrough(!clickable);

        if self.mode != Mode::Hidden && !hide_for_fs {
            self.position_window();
            if !self.visible {
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                }
                self.visible = true;
            }
            self.schedule_timer(frame_interval_ms(self.model.mascot_fps));
        } else if !self.visible {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), FRAME_TIMER);
            }
        } else {
            self.schedule_timer(frame_interval_ms(self.model.mascot_fps));
        }
    }

    fn estimate_card_height(&self) -> f32 {
        let a = &self.model.assistant;
        let reply_len = a.reply.trim().chars().count();
        let heard_len = a.partial.trim().chars().count();
        let mut h = 58.0;
        if heard_len > 0 {
            h += 22.0;
        }
        if reply_len > 0 {
            let lines = ((reply_len as f32) / 56.0).ceil().clamp(1.0, 5.0);
            h += lines * 20.0 + 10.0;
        } else if a.state == AssistantState::Thinking {
            h += 22.0;
        }
        if a.action.is_some() {
            h += 20.0;
        }
        h.clamp(72.0, WIN_H - TOP_MARGIN - 12.0)
    }

    fn schedule_timer(&self, ms: u32) {
        unsafe {
            let _ = SetTimer(Some(self.hwnd), FRAME_TIMER, ms.max(16), None);
        }
    }

    fn on_tick(&mut self) {
        let now = Instant::now();
        overlay::clear_expired_greeting(now);
        overlay::clear_expired_voice_invite(now);
        let latest = overlay::snapshot();
        if pick_mode(&latest) != self.mode {
            self.model = latest;
            self.refresh_model();
        } else {
            self.model = latest;
        }

        if self.gfx.is_none() {
            self.gfx = Gfx::new(self.hwnd).ok();
            if self.gfx.is_none() {
                self.schedule_timer(GRAPHICS_RETRY_MS);
                return;
            }
        }

        let dt = now
            .saturating_duration_since(self.last_frame)
            .as_secs_f32()
            .clamp(0.001, 0.05);
        self.last_frame = now;
        let rm = self.model.reduce_motion;
        let animating_w = self.w.step(dt, 14.0, rm);
        let animating_h = self.h.step(dt, 14.0, rm);
        let animating_a = self.alpha.step(dt, 16.0, rm);

        if self.alpha.value <= 0.01 && self.alpha.target == 0.0 {
            if self.visible {
                unsafe {
                    let _ = ShowWindow(self.hwnd, SW_HIDE);
                    let _ = KillTimer(Some(self.hwnd), FRAME_TIMER);
                }
                self.visible = false;
            }
            return;
        }

        let _ = self.render(now);

        let keep_animating = animating_w
            || animating_h
            || animating_a
            || matches!(
                self.mode,
                Mode::Alarm | Mode::Compact | Mode::Card | Mode::Timer | Mode::Download
            );
        if keep_animating {
            self.schedule_timer(frame_interval_ms(self.model.mascot_fps));
        } else {
            unsafe {
                let _ = KillTimer(Some(self.hwnd), FRAME_TIMER);
            }
        }
    }

    fn render(&mut self, now: Instant) -> Result<()> {
        let Some(gfx) = self.gfx.as_ref() else {
            return Ok(());
        };
        let t = now.saturating_duration_since(self.started).as_secs_f32();
        let a = self.alpha.value.clamp(0.0, 1.0);
        let w = self.w.value.clamp(60.0, WIN_W - 8.0);
        let h = self.h.value.clamp(28.0, WIN_H - TOP_MARGIN - 4.0);
        let x0 = (WIN_W - w) / 2.0;
        let y0 = TOP_MARGIN;
        let rect = D2D_RECT_F {
            left: x0,
            top: y0,
            right: x0 + w,
            bottom: y0 + h,
        };
        let radius = (h / 2.0).min(24.0);
        let rr = D2D1_ROUNDED_RECT {
            rect,
            radiusX: radius,
            radiusY: radius,
        };

        self.alarm_rect = None;
        self.invite_rect = None;
        let level = match self.model.assistant.state {
            AssistantState::Listening => mascot::mic_level(),
            AssistantState::Speaking => mascot::speaker_level(),
            _ => 0.0,
        };
        let (pose, _wait_ms) = self.animator.update(
            now,
            Inputs {
                gaze: (0.0, 0.0),
                level,
                expressive: self.model.mascot_expressive,
                fps: u32::from(self.model.mascot_fps),
            },
        );

        unsafe {
            let dc = &gfx.dc;
            dc.BeginDraw();
            dc.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));

            let bg = dc.CreateSolidColorBrush(&color(BG_DARK, 0.94 * a), None)?;
            dc.FillRoundedRectangle(&rr, &bg);
            let border = dc.CreateSolidColorBrush(&color(BORDER_SUBTLE, 0.14 * a), None)?;
            dc.DrawRoundedRectangle(&rr, &border, 1.0, None);

            match self.mode {
                Mode::Alarm => {
                    self.alarm_rect = Some(rect);
                    self.draw_alarm(dc, &gfx.dw, rect, a)?;
                }
                Mode::Compact => {
                    self.draw_mascot(dc, &pose, x0 + 22.0, y0 + h / 2.0, 22.0, a)?;
                    let label = if self.model.language == "id" {
                        "Mendengarkan..."
                    } else {
                        "Listening..."
                    };
                    let text = if self.model.assistant.partial.trim().is_empty() {
                        label
                    } else {
                        self.model.assistant.partial.trim()
                    };
                    self.draw_text(
                        dc,
                        &gfx.dw,
                        text,
                        x0 + 44.0,
                        y0 + 10.0,
                        w - 92.0,
                        13.0,
                        DWRITE_FONT_WEIGHT_MEDIUM,
                        WHITE,
                        a,
                    )?;
                    self.draw_wave(dc, x0 + w - 34.0, y0 + h / 2.0, t, 0.7, a)?;
                }
                Mode::Card => {
                    self.draw_card(dc, &gfx.dw, &pose, rect, t, a)?;
                }
                Mode::VoiceInvite => {
                    self.invite_rect = Some(rect);
                    self.draw_mascot(dc, &pose, x0 + 22.0, y0 + h / 2.0, 22.0, a)?;
                    let msg = if self.model.language == "id" {
                        "Model siap — klik untuk bicara"
                    } else {
                        "Voice model ready — click to talk"
                    };
                    self.draw_text(
                        dc,
                        &gfx.dw,
                        msg,
                        x0 + 46.0,
                        y0 + 16.0,
                        w - 60.0,
                        13.0,
                        DWRITE_FONT_WEIGHT_MEDIUM,
                        WHITE,
                        a,
                    )?;
                }
                Mode::Greeting => {
                    self.draw_mascot(dc, &pose, x0 + 22.0, y0 + h / 2.0, 22.0, a)?;
                    let msg = self
                        .model
                        .greeting
                        .as_ref()
                        .map(|g| g.text.as_str())
                        .unwrap_or("");
                    self.draw_text(
                        dc,
                        &gfx.dw,
                        msg,
                        x0 + 46.0,
                        y0 + 13.0,
                        w - 60.0,
                        13.0,
                        DWRITE_FONT_WEIGHT_MEDIUM,
                        WHITE,
                        a,
                    )?;
                }
                Mode::Download => {
                    self.draw_download(dc, &gfx.dw, rect, a)?;
                }
                Mode::Timer => {
                    self.draw_timer(dc, &gfx.dw, rect, now, a)?;
                }
                Mode::Hidden => {}
            }

            dc.EndDraw(None, None)?;
            let _ = gfx.swap.Present(1, DXGI_PRESENT(0));
        }
        Ok(())
    }

    fn draw_alarm(
        &self,
        dc: &ID2D1DeviceContext,
        dw: &IDWriteFactory,
        rect: D2D_RECT_F,
        a: f32,
    ) -> Result<()> {
        let Some(alarm) = &self.model.alarm_ringing else {
            return Ok(());
        };
        let hint = if alarm.en {
            "Click to stop"
        } else {
            "Klik untuk berhenti"
        };
        self.draw_text(
            dc,
            dw,
            &alarm.title,
            rect.left + 18.0,
            rect.top + 14.0,
            rect.right - rect.left - 36.0,
            15.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            RED,
            a,
        )?;
        self.draw_text(
            dc,
            dw,
            if alarm.body.is_empty() {
                hint
            } else {
                &alarm.body
            },
            rect.left + 18.0,
            rect.top + 38.0,
            rect.right - rect.left - 36.0,
            12.5,
            DWRITE_FONT_WEIGHT_NORMAL,
            WHITE,
            a * 0.85,
        )?;
        Ok(())
    }

    fn draw_card(
        &self,
        dc: &ID2D1DeviceContext,
        dw: &IDWriteFactory,
        pose: &Pose,
        rect: D2D_RECT_F,
        t: f32,
        a: f32,
    ) -> Result<()> {
        let ass = &self.model.assistant;
        let x0 = rect.left;
        let y0 = rect.top;
        let w = rect.right - rect.left;

        self.draw_mascot(dc, pose, x0 + 24.0, y0 + 24.0, 24.0, a)?;
        let id = self.model.language == "id";
        let status = match ass.state {
            AssistantState::Listening => {
                if id {
                    "Mendengarkan"
                } else {
                    "Listening"
                }
            }
            AssistantState::Thinking => {
                if id {
                    "Berpikir..."
                } else {
                    "Thinking..."
                }
            }
            AssistantState::Speaking => {
                if id {
                    "Berbicara"
                } else {
                    "Speaking"
                }
            }
            AssistantState::Idle => "Jarvis",
        };
        let accent = match ass.state {
            AssistantState::Speaking => GREEN,
            AssistantState::Thinking => INDIGO,
            _ => SIGNAL,
        };
        self.draw_text(
            dc,
            dw,
            status,
            x0 + 46.0,
            y0 + 14.0,
            w - 110.0,
            12.5,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            accent,
            a,
        )?;
        if matches!(
            ass.state,
            AssistantState::Listening | AssistantState::Speaking
        ) {
            self.draw_wave(dc, x0 + w - 42.0, y0 + 22.0, t, 0.8, a)?;
        }

        let mut cy = y0 + 40.0;
        let heard = ass.partial.trim();
        if !heard.is_empty() {
            self.draw_text(
                dc,
                dw,
                heard,
                x0 + 18.0,
                cy,
                w - 36.0,
                12.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                WHITE,
                a * 0.62,
            )?;
            cy += 20.0;
        }
        let reply = ass.reply.trim();
        if !reply.is_empty() {
            self.draw_text(
                dc,
                dw,
                reply,
                x0 + 18.0,
                cy,
                w - 36.0,
                13.5,
                DWRITE_FONT_WEIGHT_NORMAL,
                WHITE,
                a,
            )?;
        }
        if let Some(action) = &ass.action {
            self.draw_text(
                dc,
                dw,
                action,
                x0 + 18.0,
                rect.bottom - 24.0,
                w - 36.0,
                11.5,
                DWRITE_FONT_WEIGHT_MEDIUM,
                SIGNAL,
                a * 0.9,
            )?;
        }
        Ok(())
    }

    fn draw_download(
        &self,
        dc: &ID2D1DeviceContext,
        dw: &IDWriteFactory,
        rect: D2D_RECT_F,
        a: f32,
    ) -> Result<()> {
        let Some(dl) = &self.model.download else {
            return Ok(());
        };
        let label = match dl.phase {
            DownloadPhase::Failed => format!("{} (!)", dl.label),
            DownloadPhase::Verifying => format!("{}…", dl.label),
            DownloadPhase::Ready => dl.label.clone(),
            DownloadPhase::Downloading => match dl.percent {
                Some(p) => format!("{} {}%", dl.label, p),
                None => format!("{}…", dl.label),
            },
        };
        let col = if dl.phase == DownloadPhase::Failed {
            RED
        } else {
            INDIGO
        };
        self.draw_text(
            dc,
            dw,
            &label,
            rect.left + 16.0,
            rect.top + 13.0,
            rect.right - rect.left - 32.0,
            12.5,
            DWRITE_FONT_WEIGHT_MEDIUM,
            col,
            a,
        )?;
        Ok(())
    }

    fn draw_timer(
        &self,
        dc: &ID2D1DeviceContext,
        dw: &IDWriteFactory,
        rect: D2D_RECT_F,
        now: Instant,
        a: f32,
    ) -> Result<()> {
        let Some(timer) = &self.model.timer else {
            return Ok(());
        };
        let rem = timer.remaining(now).as_secs();
        let mins = rem / 60;
        let secs = rem % 60;
        let clock = format!("{mins:02}:{secs:02}");
        self.draw_text(
            dc,
            dw,
            &timer.label,
            rect.left + 16.0,
            rect.top + 10.0,
            rect.right - rect.left - 78.0,
            12.0,
            DWRITE_FONT_WEIGHT_NORMAL,
            WHITE,
            a * 0.8,
        )?;
        self.draw_text(
            dc,
            dw,
            &clock,
            rect.right - 64.0,
            rect.top + 9.0,
            52.0,
            13.5,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            SIGNAL,
            a,
        )?;
        Ok(())
    }

    fn draw_wave(
        &self,
        dc: &ID2D1DeviceContext,
        x0: f32,
        cy: f32,
        t: f32,
        level: f32,
        a: f32,
    ) -> Result<()> {
        unsafe {
            let brush = dc.CreateSolidColorBrush(&color(SIGNAL, a), None)?;
            for i in 0..4 {
                let bh = wave(t, level, i);
                let bx = x0 + i as f32 * 6.0;
                let rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: bx,
                        top: cy - bh / 2.0,
                        right: bx + 3.0,
                        bottom: cy + bh / 2.0,
                    },
                    radiusX: 1.5,
                    radiusY: 1.5,
                };
                dc.FillRoundedRectangle(&rr, &brush);
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_text(
        &self,
        dc: &ID2D1DeviceContext,
        dw: &IDWriteFactory,
        text: &str,
        x: f32,
        y: f32,
        max_w: f32,
        size: f32,
        weight: DWRITE_FONT_WEIGHT,
        rgb: u32,
        a: f32,
    ) -> Result<()> {
        unsafe {
            let fmt = dw.CreateTextFormat(
                w!("Segoe UI"),
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("en-us"),
            )?;
            let utf16: Vec<u16> = text.encode_utf16().collect();
            let layout = dw.CreateTextLayout(&utf16, &fmt, max_w.max(1.0), 120.0)?;
            let brush = dc.CreateSolidColorBrush(&color(rgb, a), None)?;
            dc.DrawTextLayout(
                Vector2 { X: x, Y: y },
                &layout,
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }
        Ok(())
    }

    fn draw_mascot(
        &self,
        dc: &ID2D1DeviceContext,
        pose: &Pose,
        cx: f32,
        cy: f32,
        size: f32,
        alpha: f32,
    ) -> Result<()> {
        let (ox, oy) = mascot::CENTER;
        let k = size / mascot::CANVAS;
        unsafe {
            let mut base = Matrix3x2::default();
            dc.GetTransform(&mut base);
            let local = Matrix3x2::translation(-ox, -oy)
                * Matrix3x2::rotation(pose.tilt)
                * Matrix3x2::translation(0.0, -pose.hop)
                * Matrix3x2::scale(k, k)
                * Matrix3x2::translation(cx, cy)
                * base;
            dc.SetTransform(&local);

            let u = mascot::CANVAS / 24.0;
            let (gx, gy) = (pose.ex * 0.32 * u, pose.ey * 0.28 * u);
            let eye_w = 2.6 * u;
            let eye_h = if pose.blink > 0.6 {
                0.8 * u
            } else if pose.mouth == Mouth::O {
                5.4 * u
            } else if pose.eyes == Eyes::Happy {
                2.2 * u
            } else {
                4.4 * u
            };
            let brush = dc.CreateSolidColorBrush(&color(mascot::EYE_MID, alpha), None)?;
            for sign in [-1.0f32, 1.0f32] {
                let ex = ox + sign * 4.8 * u + gx;
                let ey = oy + gy;
                let rr = D2D1_ROUNDED_RECT {
                    rect: D2D_RECT_F {
                        left: ex - eye_w,
                        top: ey - eye_h,
                        right: ex + eye_w,
                        bottom: ey + eye_h,
                    },
                    radiusX: eye_w,
                    radiusY: eye_w.min(eye_h),
                };
                dc.FillRoundedRectangle(&rr, &brush);
            }
            dc.SetTransform(&base);
        }
        Ok(())
    }

    fn on_click(&mut self, x: f32, y: f32) {
        let hit = |r: Option<D2D_RECT_F>| {
            r.is_some_and(|r| x >= r.left && x <= r.right && y >= r.top && y <= r.bottom)
        };
        if hit(self.alarm_rect) {
            if let Some(alarm) = &self.model.alarm_ringing {
                overlay::stop_alarm_ringing(alarm.id);
            }
        } else if hit(self.invite_rect) {
            overlay::dismiss_voice_invite();
            if let Some(app) = APP.get() {
                crate::assistant::talk_from_island(app);
            }
        }
    }
}

static VIEW_PTR: AtomicIsize = AtomicIsize::new(0);

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let ptr = VIEW_PTR.load(Ordering::Relaxed) as *mut View;
    if !ptr.is_null() {
        let view = &mut *ptr;
        match msg {
            WM_MODEL => {
                view.refresh_model();
                return LRESULT(0);
            }
            WM_TIMER if wparam.0 == FRAME_TIMER => {
                view.on_tick();
                return LRESULT(0);
            }
            WM_LBUTTONUP => {
                let dpi = GetDpiForWindow(hwnd).max(96) as f32;
                let scale = dpi / 96.0;
                let x = (lparam.0 & 0xffff) as i16 as f32 / scale;
                let y = ((lparam.0 >> 16) & 0xffff) as i16 as f32 / scale;
                view.on_click(x, y);
                return LRESULT(0);
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                return LRESULT(0);
            }
            _ => {}
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

fn run_thread() {
    unsafe {
        let hinst = match GetModuleHandleW(None) {
            Ok(h) => h,
            Err(_) => return,
        };
        let class_name = w!("GogoJarvisOverlay");
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wnd_proc),
            hInstance: hinst.into(),
            lpszClassName: class_name,
            ..Default::default()
        };
        RegisterClassExW(&wc);

        let ex_style = WS_EX_LAYERED
            | WS_EX_TOPMOST
            | WS_EX_TOOLWINDOW
            | WS_EX_NOACTIVATE
            | WS_EX_NOREDIRECTIONBITMAP
            | WS_EX_TRANSPARENT;
        let Ok(hwnd) = CreateWindowExW(
            ex_style,
            class_name,
            w!("Jarvis"),
            WS_POPUP,
            0,
            0,
            WIN_W as i32,
            WIN_H as i32,
            None,
            None,
            Some(hinst.into()),
            None,
        ) else {
            log::warn!("gagal membuat jendela overlay Jarvis");
            return;
        };

        TARGET_HWND.store(hwnd.0 as isize, Ordering::SeqCst);
        let mut view = Box::new(View::new(hwnd));
        VIEW_PTR.store(&mut *view as *mut View as isize, Ordering::SeqCst);
        view.refresh_model();

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).into() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        VIEW_PTR.store(0, Ordering::SeqCst);
        TARGET_HWND.store(0, Ordering::SeqCst);
    }
}
