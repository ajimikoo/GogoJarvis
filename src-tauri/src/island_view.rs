//! Penggambar pulau native: jendela Win32 + DirectComposition + Direct2D/DirectWrite.
//!
//! - Satu thread dengan antrean pesan sendiri. Model diubah lewat `overlay::update`, lalu
//!   `wake()` mengirim pesan ke thread ini.
//! - Frame hanya digambar selama ada yang bergerak (ukuran berubah, logo beranimasi saat
//!   Jarvis aktif, equalizer saat musik bermain, dan kedipan maskot sesekali).
//! - Saat siaga, padamkan frame di antara kedipan. Layar penuh menyembunyikan maskot.
//! - Saat Jarvis aktif jendelanya tembus klik. Pemutar mini bisa diklik, dan region jendela
//!   dipotong seukuran pulau supaya area di sekitarnya tetap bisa diklik seperti biasa.

use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Arc;
use std::time::Instant;

use windows::core::{w, Interface, Result, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_FIGURE_BEGIN_FILLED, D2D1_FIGURE_END_CLOSED,
    D2D1_FIGURE_END_OPEN, D2D1_PIXEL_FORMAT, D2D_RECT_F, D2D_SIZE_F, D2D_SIZE_U,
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
    CreateRectRgn, GetMonitorInfoW, MonitorFromPoint, SetWindowRgn, MONITORINFO,
    MONITOR_DEFAULTTOPRIMARY,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{TrackMouseEvent, TME_LEAVE, TRACKMOUSEEVENT};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows_numerics::{Matrix3x2, Vector2};

use crate::assistant::AssistantState;
use crate::island::{self, Artwork, NowPlaying};
use crate::island_anim::{bar_scales, idle_blink, mode_of, wave, Mode, Smooth};
use crate::overlay::{self, Model};

/// Ukuran jendela (DIP). Pulau digambar di dalamnya, menempel di tepi atas.
const WIN_W: f32 = 600.0;
const WIN_H: f32 = 300.0;
/// Jari-jari "telinga" cekung yang menyambung pulau ke tepi layar.
const EAR: f32 = 14.0;
const WM_MODEL: u32 = WM_APP + 1;
const FRAME_TIMER: usize = 1;
/// Kursor keluar dari jendela (dikirim setelah TrackMouseEvent).
const MOUSE_LEAVE: u32 = 0x02A3;

static HWND_RAW: AtomicIsize = AtomicIsize::new(0);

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

pub fn start() {
    std::thread::Builder::new()
        .name("pulau".into())
        .spawn(|| {
            if let Err(e) = run() {
                log::error!("pulau: gagal dimulai: {e}");
            }
        })
        .ok();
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

const ISL: u32 = 0x0b0c0e;
const WHITE: u32 = 0xffffff;
const SIGNAL: u32 = 0xff6a33;
const MIC_DOT: u32 = 0xf4f5f6;
const J_PAPER: u32 = 0xf4f5f6;
const SPOTIFY: u32 = 0x1ed760;
const BROWSER: u32 = 0xd6dde8;

// ---------------------------------------------------------------- tampilan

struct Gfx {
    swap: IDXGISwapChain1,
    dc: ID2D1DeviceContext,
    _target: IDCompositionTarget,
    _visual: IDCompositionVisual,
    dcomp: IDCompositionDevice,
    dw: IDWriteFactory,
    dpi: u32,
    cover: Option<(Arc<Artwork>, ID2D1Bitmap1)>,
}

struct View {
    hwnd: HWND,
    gfx: Option<Gfx>,
    model: Model,
    mode: Mode,
    w: Smooth,
    h: Smooth,
    r: Smooth,
    /// Geser vertikal: 0 = tampil, negatif = masih/sudah naik ke luar layar.
    y: Smooth,
    shown: bool,
    hover: bool,
    tracking: bool,
    started: Instant,
    last_frame: Instant,
    timer_ms: u32,
    /// Hitung mundur menunggu jawaban dimulai kapan (kunci: balasan + detik).
    wait_key: String,
    wait_since: Instant,
    idle_since: Instant,
    awake_from_idle: Option<Instant>,
    gaze: (f32, f32),
    /// Lagu terakhir diterima (untuk memperkirakan posisi progres).
    media_at: Instant,
    /// Tombol pemutar (x, y, ukuran, aksi) dalam DIP, dari frame terakhir.
    buttons: Vec<(f32, f32, f32, &'static str)>,
    seek_area: Option<(D2D_RECT_F, u64)>,
    transparent: bool,
}

fn run() -> Result<()> {
    // SAFETY: semua panggilan Win32 di bawah memakai jendela milik thread ini.
    unsafe {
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
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW
                | WS_EX_TOPMOST
                | WS_EX_NOACTIVATE
                | WS_EX_NOREDIRECTIONBITMAP
                | WS_EX_TRANSPARENT
                | WS_EX_LAYERED,
            class,
            w!("Jarvis"),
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
        let now = Instant::now();
        let view = Box::new(View {
            hwnd,
            gfx: None,
            model: Model::default(),
            mode: Mode::None,
            w: Smooth::new(140.0),
            h: Smooth::new(36.0),
            r: Smooth::new(18.0),
            y: Smooth::new(-60.0),
            shown: false,
            hover: false,
            tracking: false,
            started: now,
            last_frame: now,
            timer_ms: 0,
            wait_key: String::new(),
            wait_since: now,
            idle_since: now,
            awake_from_idle: None,
            gaze: (0.0, 0.0),
            media_at: now,
            buttons: Vec::new(),
            seek_area: None,
            transparent: true,
        });
        // Jendela berlapis yang benar-benar tembus klik saat WS_EX_TRANSPARENT; isinya
        // tetap dari DirectComposition (alfa 255 = tidak mengubah apa pun).
        SetLayeredWindowAttributes(hwnd, Default::default(), 255, LWA_ALPHA)?;
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, Box::into_raw(view) as isize);
        HWND_RAW.store(hwnd.0 as isize, Ordering::SeqCst);
        // Model mungkin sudah berubah sebelum jendela siap.
        let _ = PostMessageW(Some(hwnd), WM_MODEL, WPARAM(0), LPARAM(0));

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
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
        WM_TIMER if wp.0 == FRAME_TIMER => {
            view.frame();
            LRESULT(0)
        }
        // Klik di pemutar mini tidak boleh merebut fokus dari aplikasi yang sedang dipakai.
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
                unsafe {
                    let _ = TrackMouseEvent(&mut tme);
                }
                view.tracking = true;
            }
            if view.mode == Mode::Idle {
                let scale = view.scale();
                let x = (lp.0 & 0xffff) as i16 as f32 / scale;
                let y = ((lp.0 >> 16) & 0xffff) as i16 as f32 / scale;
                view.gaze = (
                    ((x - WIN_W / 2.0) / 9.0).clamp(-5.0, 5.0),
                    ((y - 11.5) / 5.0).clamp(-2.0, 2.0),
                );
                view.schedule(16);
            } else if !view.hover {
                view.hover = true;
                view.on_model();
            }
            LRESULT(0)
        }
        MOUSE_LEAVE => {
            view.tracking = false;
            if view.mode == Mode::Idle {
                view.gaze = (0.0, 0.0);
                view.schedule(16);
            }
            if view.hover {
                view.hover = false;
                view.on_model();
            }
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
        self.gfx.as_ref().map(|g| g.dpi).unwrap_or(96) as f32 / 96.0
    }

    fn on_model(&mut self) {
        let model = overlay::snapshot();
        let was = self.mode;
        if model.media != self.model.media {
            self.media_at = Instant::now();
        }
        if model.media.is_none() {
            self.hover = false;
        }
        self.model = model;
        self.mode = mode_of(&self.model, self.hover);
        if self.mode == Mode::Idle && island::fullscreen_busy() {
            self.mode = Mode::None;
        }
        if self.mode == Mode::Idle && was != Mode::Idle {
            self.idle_since = Instant::now();
            self.gaze = (0.0, 0.0);
        }
        if was == Mode::Idle && matches!(self.mode, Mode::Compact | Mode::Card) {
            self.awake_from_idle = Some(Instant::now());
        } else if !matches!(self.mode, Mode::Compact | Mode::Card) {
            self.awake_from_idle = None;
        }
        if self.model.media.is_none() {
            if let Some(gfx) = self.gfx.as_mut() {
                gfx.cover = None;
            }
        }

        if self.mode == Mode::None {
            // Naik kembali ke luar layar, lalu jendela disembunyikan (lihat frame()).
            self.y.target = -(self.h.value + 30.0);
        } else {
            if !self.shown {
                self.appear(was);
            }
            self.y.target = 0.0;
        }
        self.set_click_through(matches!(self.mode, Mode::Compact | Mode::Card | Mode::None));
        self.schedule(16);
    }

    /// Tampilkan jendela di monitor tempat kursor berada, mulai dari luar layar (turun).
    fn appear(&mut self, _was: Mode) {
        // SAFETY: jendela milik thread ini.
        unsafe {
            let mut cursor = POINT::default();
            let _ = GetCursorPos(&mut cursor);
            let mon = MonitorFromPoint(cursor, MONITOR_DEFAULTTOPRIMARY);
            let mut info = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let _ = GetMonitorInfoW(mon, &mut info);
            let rc = info.rcMonitor;
            // Pindah dulu supaya DPI monitor tujuan terbaca.
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                rc.left,
                rc.top,
                0,
                0,
                SWP_NOSIZE | SWP_NOACTIVATE,
            );
            let dpi = GetDpiForWindow(self.hwnd).max(96);
            let scale = dpi as f32 / 96.0;
            let (pw, ph) = ((WIN_W * scale) as i32, (WIN_H * scale) as i32);
            let x = rc.left + ((rc.right - rc.left) - pw) / 2;
            let _ = SetWindowPos(
                self.hwnd,
                Some(HWND_TOPMOST),
                x,
                rc.top,
                pw,
                ph,
                SWP_NOACTIVATE,
            );
            if self.gfx.as_ref().map(|g| g.dpi) != Some(dpi) {
                self.gfx = None;
            }
            if self.gfx.is_none() {
                match Gfx::new(self.hwnd, dpi) {
                    Ok(g) => self.gfx = Some(g),
                    Err(e) => log::warn!("pulau: grafis gagal dibuat: {e}"),
                }
            }
            self.y = Smooth::new(-(self.h.value + 30.0));
            self.region();
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
        self.shown = true;
    }

    fn set_click_through(&mut self, on: bool) {
        if on == self.transparent {
            return;
        }
        self.transparent = on;
        // SAFETY: hanya mengubah satu bit gaya jendela milik thread ini.
        unsafe {
            let ex = GetWindowLongPtrW(self.hwnd, GWL_EXSTYLE);
            let bit = WS_EX_TRANSPARENT.0 as isize;
            SetWindowLongPtrW(
                self.hwnd,
                GWL_EXSTYLE,
                if on { ex | bit } else { ex & !bit },
            );
        }
    }

    /// Nyalakan timer frame dengan selang `ms` (0 = matikan).
    fn schedule(&mut self, ms: u32) {
        if ms == self.timer_ms {
            return;
        }
        // SAFETY: timer milik jendela ini.
        unsafe {
            if ms == 0 {
                let _ = KillTimer(Some(self.hwnd), FRAME_TIMER);
            } else {
                SetTimer(Some(self.hwnd), FRAME_TIMER, ms, None);
            }
        }
        if ms != 0 {
            self.last_frame = Instant::now();
        }
        self.timer_ms = ms;
    }

    fn frame(&mut self) {
        if self.mode == Mode::None && !self.shown {
            if island::fullscreen_busy() {
                self.schedule(2000);
            } else {
                self.on_model();
            }
            return;
        }
        if self.mode == Mode::Idle && island::fullscreen_busy() {
            self.on_model();
            return;
        }
        let now = Instant::now();
        let dt = now.duration_since(self.last_frame).as_secs_f32().min(0.1);
        self.last_frame = now;

        let size = self.draw();
        if let Some((w, h, r)) = size {
            self.w.target = w;
            self.h.target = h;
            self.r.target = r;
        }
        let previous = (self.w.value, self.h.value, self.y.value);
        let mut moving = false;
        for s in [&mut self.w, &mut self.h, &mut self.r, &mut self.y] {
            moving |= s.step(dt);
        }
        if previous != (self.w.value, self.h.value, self.y.value) {
            self.region();
        }

        if self.mode == Mode::None && !self.y.moving() {
            // Sudah naik ke luar layar: sembunyikan dan berhenti menggambar.
            // SAFETY: jendela milik thread ini.
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.shown = false;
            self.schedule(2000);
            return;
        }

        // Berapa sering frame berikutnya diperlukan; 0 = semuanya diam.
        let busy = moving || self.w.moving() || self.h.moving() || self.y.moving();
        let next = if busy {
            16
        } else {
            match self.mode {
                Mode::Compact | Mode::Card => 33,
                Mode::Idle => idle_blink(self.idle_since.elapsed()).1,
                Mode::Mini if self.model.media.as_ref().is_some_and(|m| m.playing) => 80,
                Mode::Player if self.model.media.as_ref().is_some_and(|m| m.playing) => 1000,
                _ => 0,
            }
        };
        self.schedule(next);
    }

    /// Potong region jendela seukuran pulau (+ telinga dan bayangan): di luar itu klik
    /// tembus ke jendela di bawahnya.
    fn region(&self) {
        let s = self.scale();
        let cx = WIN_W / 2.0;
        let half = self.w.value / 2.0 + EAR + 4.0;
        let bottom = (self.h.value + self.y.value + 10.0).max(1.0);
        // SAFETY: region baru diserahkan ke Windows (SetWindowRgn mengambil alih).
        unsafe {
            let rgn = CreateRectRgn(
                ((cx - half) * s) as i32,
                0,
                ((cx + half) * s).ceil() as i32,
                (bottom * s).ceil() as i32,
            );
            SetWindowRgn(self.hwnd, Some(rgn), false);
        }
    }

    fn click(&mut self, x: f32, y: f32) {
        if let Some((r, duration)) = self.seek_area {
            if (r.left..=r.right).contains(&x) && (r.top..=r.bottom).contains(&y) {
                let fraction = (x - r.left) / (r.right - r.left);
                let position = (duration as f64 * f64::from(fraction)) as u64;
                tauri::async_runtime::spawn_blocking(move || {
                    if let Err(e) = island::seek(position) {
                        log::warn!("pulau: {e}");
                    }
                });
                return;
            }
        }
        let hit = self
            .buttons
            .iter()
            .find(|(bx, by, s, _)| x >= *bx && x <= bx + s && y >= *by && y <= by + s)
            .map(|b| b.3);
        if let Some(action) = hit {
            match island::media_control(action.to_string()) {
                Ok(()) if action == "toggle" => overlay::toggled_locally(),
                Ok(()) => {}
                Err(e) => log::warn!("pulau: {e}"),
            }
        }
    }

    /// Gambar satu frame. Hasil: ukuran pulau yang diinginkan (lebar, tinggi, jari-jari).
    fn draw(&mut self) -> Option<(f32, f32, f32)> {
        if self.gfx.is_none() {
            // Perangkat grafis sempat hilang: coba buat ulang.
            // SAFETY: jendela milik thread ini.
            let dpi = unsafe { GetDpiForWindow(self.hwnd) }.max(96);
            self.gfx = Gfx::new(self.hwnd, dpi).ok();
        }
        self.gfx.as_ref()?;
        let result = self.draw_inner();
        match result {
            Ok(size) => size,
            Err(e) => {
                // Perangkat grafis hilang (driver diperbarui, layar penuh): buat ulang nanti.
                log::warn!("pulau: gagal menggambar: {e}");
                self.gfx = None;
                None
            }
        }
    }

    fn draw_inner(&mut self) -> Result<Option<(f32, f32, f32)>> {
        let t = self.started.elapsed().as_secs_f32();
        let mode = self.mode;
        let g = self.gfx.as_mut().expect("gfx");
        if mode == Mode::Player {
            g.load_cover(self.model.media.as_ref().and_then(|m| m.artwork.as_ref()));
        }
        let dc = &g.dc;
        let p = Painter {
            dc,
            dw: &g.dw,
            cover: g.cover.as_ref().map(|(_, bitmap)| bitmap),
        };
        let mut buttons = Vec::new();
        let mut seek_area = None;
        // SAFETY: menggambar ke target milik swap chain jendela ini.
        let want = unsafe {
            dc.BeginDraw();
            dc.Clear(Some(&rgba(0, 0.0)));
            let x0 = (WIN_W - self.w.value) / 2.0;
            let x1 = x0 + self.w.value;
            dc.SetTransform(&Matrix3x2::translation(0.0, self.y.value));
            p.island(x0, x1, self.h.value, self.r.value)?;
            // Isi digambar dalam lebar pulau saat ini; yang melebihi dipotong.
            dc.PushAxisAlignedClip(
                &D2D_RECT_F {
                    left: x0,
                    top: 0.0,
                    right: x1,
                    bottom: self.h.value,
                },
                D2D1_ANTIALIAS_MODE_PER_PRIMITIVE,
            );
            let waking = self
                .awake_from_idle
                .map(|at| (at.elapsed().as_secs_f32() / 0.22).min(1.0));
            let want = match mode {
                Mode::Idle => {
                    p.mascot(
                        WIN_W / 2.0,
                        self.gaze,
                        idle_blink(self.idle_since.elapsed()).0,
                        1.0,
                    )?;
                    Some((88.0, 23.0, 10.0))
                }
                Mode::Compact => {
                    p.active_mark(x0 + 12.0, 9.0, 26.0, AssistantState::Listening, t, waking)?;
                    Some(p.compact(&self.model, x0, x1)?)
                }
                Mode::Card => {
                    let (since, key) = (&mut self.wait_since, &mut self.wait_key);
                    p.active_mark(x0 + 22.0, 10.0, 24.0, self.model.assistant.state, t, waking)?;
                    Some(p.card(&self.model, x0, x1, t, since, key)?)
                }
                Mode::Mini => Some(p.mini(self.model.media.as_ref().expect("media"), x0, x1, t)?),
                Mode::Player => Some(p.player(
                    self.model.media.as_ref().expect("media"),
                    self.media_at,
                    x0,
                    x1,
                    &mut buttons,
                    &mut seek_area,
                )?),
                Mode::None => None,
            };
            dc.PopAxisAlignedClip();
            dc.SetTransform(&Matrix3x2::identity());
            dc.EndDraw(None, None)?;
            g.swap.Present(1, DXGI_PRESENT(0)).ok()?;
            g.dcomp.Commit()?;
            want
        };
        self.buttons = buttons;
        self.seek_area = seek_area;
        Ok(want)
    }
}

impl Gfx {
    fn load_cover(&mut self, artwork: Option<&Arc<Artwork>>) {
        let Some(artwork) = artwork else {
            self.cover = None;
            return;
        };
        if self
            .cover
            .as_ref()
            .is_some_and(|(loaded, _)| Arc::ptr_eq(artwork, loaded))
        {
            return;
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
        self.cover = unsafe {
            self.dc.CreateBitmap(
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
        .map(|bitmap| (artwork.clone(), bitmap));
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
            let d3d = d3d.expect("d3d11");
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
                dcomp,
                dw,
                dpi,
                cover: None,
            })
        }
    }
}

// ---------------------------------------------------------------- menggambar

struct Painter<'a> {
    dc: &'a ID2D1DeviceContext,
    dw: &'a IDWriteFactory,
    cover: Option<&'a ID2D1Bitmap1>,
}

/// Teks satu gaya untuk diukur/digambar.
struct Text {
    layout: IDWriteTextLayout,
    w: f32,
    h: f32,
}

/// Ada di Windows 10 dan 11 (Segoe UI Variable hanya di Windows 11).
const FONT: PCWSTR = w!("Segoe UI");

impl Painter<'_> {
    fn brush(&self, hex: u32, a: f32) -> Result<ID2D1SolidColorBrush> {
        // SAFETY: membuat brush di device context yang sedang dipakai.
        unsafe { self.dc.CreateSolidColorBrush(&rgba(hex, a), None) }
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
        let wide: Vec<u16> = s.encode_utf16().collect();
        // SAFETY: format dan layout DirectWrite dari string lokal.
        unsafe {
            let format = self.dw.CreateTextFormat(
                FONT,
                None,
                weight,
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                w!("id-ID"),
            )?;
            if !wrap {
                format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                let sign = self.dw.CreateEllipsisTrimmingSign(&format)?;
                let trim = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    delimiter: 0,
                    delimiterCount: 0,
                };
                format.SetTrimming(&trim, &sign)?;
            }
            let layout = self
                .dw
                .CreateTextLayout(&wide, &format, max_w.max(1.0), 1000.0)?;
            let mut m = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut m)?;
            Ok(Text {
                layout,
                w: m.widthIncludingTrailingWhitespace.min(max_w),
                h: m.height,
            })
        }
    }

    /// Warnai sebagian teks (mis. bagian balasan yang belum diucapkan).
    fn color_range(&self, t: &Text, from_utf16: u32, len: u32, hex: u32, a: f32) -> Result<()> {
        let b = self.brush(hex, a)?;
        // SAFETY: rentang dalam panjang teks layout.
        unsafe {
            t.layout.SetDrawingEffect(
                &b,
                DWRITE_TEXT_RANGE {
                    startPosition: from_utf16,
                    length: len,
                },
            )
        }
    }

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

    /// Bentuk pulau: atas rata menempel tepi layar, sudut bawah bulat, telinga cekung.
    fn island(&self, x0: f32, x1: f32, h: f32, r: f32) -> Result<()> {
        let r = r.min(h / 2.0).max(0.0);
        let shape = self.path(|s| {
            use D2D1_SWEEP_DIRECTION_CLOCKWISE as CW;
            use D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE as CCW;
            // SAFETY: sink terbuka.
            unsafe {
                s.BeginFigure(
                    Vector2 {
                        X: x0 - EAR,
                        Y: 0.0,
                    },
                    D2D1_FIGURE_BEGIN_FILLED,
                )
            };
            Self::line(s, x1 + EAR, 0.0);
            Self::arc(s, x1, EAR.min(h), EAR, CCW);
            Self::line(s, x1, h - r);
            Self::arc(s, x1 - r, h, r, CW);
            Self::line(s, x0 + r, h);
            Self::arc(s, x0, h - r, r, CW);
            Self::line(s, x0, EAR.min(h));
            Self::arc(s, x0 - EAR, 0.0, EAR, CCW);
            // SAFETY: sink terbuka.
            unsafe { s.EndFigure(D2D1_FIGURE_END_CLOSED) };
        })?;
        let fill = self.brush(ISL, 1.0)?;
        // SAFETY: menggambar di dalam BeginDraw/EndDraw.
        unsafe { self.dc.FillGeometry(&shape, &fill, None) };
        Ok(())
    }

    fn mascot(&self, center: f32, gaze: (f32, f32), scale: f32, alpha: f32) -> Result<()> {
        let (x, y) = (center + gaze.0, 11.5 + gaze.1);
        for offset in [-6.0, 6.0] {
            let eye = x + offset;
            self.fill_round(
                [eye - 2.5, y - 4.0 * scale, eye + 2.5, y + 4.0 * scale],
                2.0,
                J_PAPER,
                alpha,
            )?;
        }
        Ok(())
    }

    fn active_mark(
        &self,
        x: f32,
        y: f32,
        size: f32,
        state: AssistantState,
        t: f32,
        wake_progress: Option<f32>,
    ) -> Result<()> {
        let p = wake_progress.unwrap_or(1.0);
        let center = (WIN_W / 2.0) * (1.0 - p) + (x + size / 2.0) * p;
        if p < 1.0 {
            self.mascot(
                center,
                (0.0, 0.0),
                1.0 + 0.25 * (p * std::f32::consts::PI).sin(),
                1.0 - p,
            )?;
        }
        self.logo(center - size / 2.0, y, size, state, t, p)
    }

    /// Logo J-Wave (viewBox 5 0 50 56) setinggi `size` di (x, y): tiga bar oranye bergerak
    /// sesuai status, titik putih saat mikrofon mendengarkan.
    fn logo(
        &self,
        x: f32,
        y: f32,
        size: f32,
        state: AssistantState,
        t: f32,
        alpha: f32,
    ) -> Result<()> {
        let k = size / 56.0;
        let px = |vx: f32| x + (vx - 5.0) * k;
        let py = |vy: f32| y + vy * k;
        let scales = bar_scales(state, t);
        let bars = [(10.0, 26.0, 38.0), (21.0, 16.0, 46.0), (32.0, 22.0, 32.0)];
        let stroke = self.stroke()?;
        // Glow tipis: garis oranye transparan yang sedikit lebih lebar di bawah bar.
        let glow = self.brush(SIGNAL, 0.16 * alpha)?;
        let signal = self.brush(SIGNAL, alpha)?;
        for ((bx, top, bottom), s) in bars.into_iter().zip(scales) {
            let mid = (top + bottom) / 2.0;
            let half = (bottom - top) / 2.0 * s;
            let (a, b) = (
                Vector2 {
                    X: px(bx),
                    Y: py(mid - half),
                },
                Vector2 {
                    X: px(bx),
                    Y: py(mid + half),
                },
            );
            // SAFETY: menggambar di dalam BeginDraw/EndDraw.
            unsafe {
                self.dc.DrawLine(a, b, &glow, 10.0 * k, &stroke);
                self.dc.DrawLine(a, b, &signal, 6.0 * k, &stroke);
            }
        }
        let thinking = state == AssistantState::Thinking;
        let j_alpha = if thinking {
            0.75 + 0.25 * wave(t, 1.2, 0.0)
        } else {
            1.0
        };
        let j = self.path(|s| {
            // SAFETY: sink terbuka.
            unsafe {
                s.BeginFigure(
                    Vector2 {
                        X: px(50.0),
                        Y: py(15.0),
                    },
                    D2D1_FIGURE_BEGIN_FILLED,
                )
            };
            Self::line(s, px(50.0), py(42.0));
            Self::arc(
                s,
                px(30.0),
                py(42.0),
                10.0 * k,
                D2D1_SWEEP_DIRECTION_CLOCKWISE,
            );
            Self::line(s, px(30.0), py(39.0));
            // SAFETY: sink terbuka.
            unsafe { s.EndFigure(D2D1_FIGURE_END_OPEN) };
        })?;
        let jb = self.brush(J_PAPER, j_alpha * alpha)?;
        // SAFETY: menggambar di dalam BeginDraw/EndDraw.
        unsafe { self.dc.DrawGeometry(&j, &jb, 6.0 * k, &stroke) };
        if state == AssistantState::Listening {
            let a = 0.7 + 0.3 * wave(t, 1.6, 0.0);
            self.circle(px(50.0), py(5.5), 3.6 * k + 1.5, ISL, alpha)?;
            self.circle(px(50.0), py(5.5), 3.6 * k, MIC_DOT, a * alpha)?;
        }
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

    /// Mendengarkan (satu baris): logo, label, lalu ucapanmu yang sedang terdengar.
    fn compact(&self, m: &Model, x0: f32, x1: f32) -> Result<(f32, f32, f32)> {
        let h = 44.0;
        let label = self.text(
            "Mendengarkan…",
            13.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            200.0,
            false,
        )?;
        self.draw_text(&label, x0 + 44.0, (h - label.h) / 2.0, WHITE, 1.0)?;
        let partial = m.assistant.partial.trim();
        if !partial.is_empty() {
            let left = x0 + 44.0 + label.w + 10.0;
            let heard = self.text(
                partial,
                14.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                (x1 - 18.0 - left).max(1.0),
                false,
            )?;
            self.draw_text(&heard, left, (h - heard.h) / 2.0, WHITE, 0.62)?;
        }
        Ok((if partial.is_empty() { 240.0 } else { 460.0 }, h, 22.0))
    }

    /// Kartu: memproses, bicara, atau menunggu jawaban (dengan hitung mundur).
    fn card(
        &self,
        m: &Model,
        x0: f32,
        x1: f32,
        t: f32,
        wait_since: &mut Instant,
        wait_key: &mut String,
    ) -> Result<(f32, f32, f32)> {
        let a = &m.assistant;
        let asking = a.state == AssistantState::Listening;
        let (pad, top) = (22.0, 10.0);
        let status = match a.state {
            _ if asking => "Menunggu jawabanmu…",
            AssistantState::Thinking => "Memproses",
            _ => "Berbicara",
        };
        let st = self.text(status, 12.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 300.0, false)?;
        self.draw_text(&st, x0 + pad + 32.0, top + (24.0 - st.h) / 2.0, WHITE, 1.0)?;

        // Kanan atas: lama respons, atau cincin hitung mundur saat menunggu jawaban.
        match (asking, a.wait_secs) {
            (true, Some(secs)) if a.partial.is_empty() => {
                let key = format!("{}|{secs}", a.reply);
                if *wait_key != key {
                    *wait_key = key;
                    *wait_since = Instant::now();
                }
                let left = 1.0 - wait_since.elapsed().as_secs_f32() / secs.max(1) as f32;
                self.ring(x1 - pad - 9.0, top + 12.0, left.clamp(0.0, 1.0))?;
            }
            _ => {
                wait_key.clear();
                if let Some(ms) = a.latency_ms.filter(|_| !asking) {
                    let txt = format!("{:.1} dtk", ms as f32 / 1000.0).replace('.', ",");
                    let meta = self.text(&txt, 12.0, DWRITE_FONT_WEIGHT_NORMAL, 120.0, false)?;
                    self.draw_text(
                        &meta,
                        x1 - pad - meta.w,
                        top + (24.0 - meta.h) / 2.0,
                        WHITE,
                        0.62,
                    )?;
                }
            }
        }

        let label_w = 60.0;
        let text_x = x0 + pad + label_w;
        let text_w = x1 - pad - text_x;
        let mut y = top + 24.0 + 10.0;
        let you = |y: f32| -> Result<f32> {
            let lbl = self.text("KAMU", 11.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, label_w, false)?;
            let body = if a.partial.is_empty() {
                " "
            } else {
                a.partial.as_str()
            };
            let txt = self.text(body, 15.0, DWRITE_FONT_WEIGHT_NORMAL, text_w, true)?;
            self.draw_text(&lbl, x0 + pad, y + 3.0, WHITE, 0.4)?;
            self.draw_text(&txt, text_x, y, WHITE, 0.62)?;
            Ok(txt.h)
        };
        let jarvis = |y: f32| -> Result<f32> {
            let lbl = self.text("JARVIS", 11.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, label_w, false)?;
            self.draw_text(&lbl, x0 + pad, y + 5.0, WHITE, 0.4)?;
            if a.state == AssistantState::Thinking {
                for i in 0..3 {
                    let alpha = 0.25 + 0.75 * wave(t, 1.2, i as f32 * 0.12);
                    self.circle(
                        text_x + 3.0 + i as f32 * 9.0,
                        y + 12.0,
                        2.5,
                        WHITE,
                        alpha * 0.62,
                    )?;
                }
                return Ok(24.0);
            }
            let txt = self.text(&a.reply, 17.0, DWRITE_FONT_WEIGHT_MEDIUM, text_w, true)?;
            if a.state == AssistantState::Speaking {
                // Bagian yang belum diucapkan lebih redup.
                let said: u32 = a
                    .reply
                    .chars()
                    .take(a.reply_shown)
                    .map(|c| c.len_utf16() as u32)
                    .sum();
                let total = a.reply.encode_utf16().count() as u32;
                if said < total {
                    self.color_range(&txt, said, total - said, WHITE, 0.38)?;
                }
            }
            self.draw_text(&txt, text_x, y, WHITE, 1.0)?;
            Ok(txt.h)
        };
        if asking {
            y += jarvis(y)? + 8.0;
            y += you(y)?;
        } else {
            y += you(y)? + 8.0;
            y += jarvis(y)?;
        }

        if let Some(action) = a
            .action
            .as_deref()
            .filter(|_| a.state == AssistantState::Speaking)
        {
            y += 10.0;
            let chip = self.text(action, 12.0, DWRITE_FONT_WEIGHT_NORMAL, text_w, false)?;
            let (cw, ch) = (chip.w + 20.0, chip.h + 6.0);
            self.fill_round([x0 + pad, y, x0 + pad + cw, y + ch], ch / 2.0, WHITE, 0.1)?;
            self.draw_text(&chip, x0 + pad + 10.0, y + 3.0, WHITE, 1.0)?;
            y += ch;
        }
        Ok((520.0, (y + 18.0).ceil(), 28.0))
    }

    fn ring(&self, cx: f32, cy: f32, left: f32) -> Result<()> {
        let r = 8.0;
        let bg = self.brush(WHITE, 0.14)?;
        let fg = self.brush(SIGNAL, 1.0)?;
        let stroke = self.stroke()?;
        // SAFETY: menggambar di dalam BeginDraw/EndDraw.
        unsafe {
            self.dc.DrawEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 { X: cx, Y: cy },
                    radiusX: r,
                    radiusY: r,
                },
                &bg,
                2.4,
                &stroke,
            );
        }
        if left <= 0.001 {
            return Ok(());
        }
        // Busur sisa waktu dari jam 12 searah jarum jam.
        let ang = left.min(0.9999) * std::f32::consts::TAU;
        let end = Vector2 {
            X: cx + r * ang.sin(),
            Y: cy - r * ang.cos(),
        };
        let arc = self.path(|s| {
            // SAFETY: sink terbuka.
            unsafe {
                s.BeginFigure(Vector2 { X: cx, Y: cy - r }, D2D1_FIGURE_BEGIN_FILLED);
                s.AddArc(&D2D1_ARC_SEGMENT {
                    point: end,
                    size: D2D_SIZE_F {
                        width: r,
                        height: r,
                    },
                    rotationAngle: 0.0,
                    sweepDirection: D2D1_SWEEP_DIRECTION_CLOCKWISE,
                    arcSize: if left > 0.5 {
                        D2D1_ARC_SIZE_LARGE
                    } else {
                        D2D1_ARC_SIZE_SMALL
                    },
                });
                s.EndFigure(D2D1_FIGURE_END_OPEN);
            }
        })?;
        // SAFETY: menggambar di dalam BeginDraw/EndDraw.
        unsafe { self.dc.DrawGeometry(&arc, &fg, 2.4, &stroke) };
        Ok(())
    }

    fn source_color(np: &NowPlaying) -> u32 {
        if np.spotify {
            SPOTIFY
        } else {
            BROWSER
        }
    }

    /// Pemutar mini ringkas: titik sumber, judul · artis, equalizer di kanan.
    fn mini(&self, np: &NowPlaying, x0: f32, x1: f32, t: f32) -> Result<(f32, f32, f32)> {
        let h = 36.0;
        let color = Self::source_color(np);
        self.circle(x0 + 20.0, h / 2.0, 6.0, color, 0.18)?;
        self.circle(x0 + 20.0, h / 2.0, 4.0, color, 1.0)?;
        let line = if np.artist.is_empty() {
            np.title.clone()
        } else {
            format!("{} · {}", np.title, np.artist)
        };
        let txt = self.text(
            &line,
            13.0,
            DWRITE_FONT_WEIGHT_SEMI_BOLD,
            x1 - 44.0 - (x0 + 34.0),
            false,
        )?;
        if !np.artist.is_empty() {
            let start = np.title.encode_utf16().count() as u32;
            let len = line.encode_utf16().count() as u32 - start;
            // SAFETY: rentang dalam panjang teks.
            unsafe {
                txt.layout.SetFontWeight(
                    DWRITE_FONT_WEIGHT_NORMAL,
                    DWRITE_TEXT_RANGE {
                        startPosition: start,
                        length: len,
                    },
                )?;
            }
            self.color_range(&txt, start, len, WHITE, 0.62)?;
        }
        self.draw_text(&txt, x0 + 34.0, (h - txt.h) / 2.0, WHITE, 1.0)?;
        // Equalizer tetap bergerak selama media sedang diputar.
        let stroke = self.stroke()?;
        let b = self.brush(color, 1.0)?;
        for i in 0..4 {
            let level = if np.playing {
                0.25 + 0.75 * wave(t, 1.1, [0.0, 0.18, 0.36, 0.09][i])
            } else {
                [0.45, 0.8, 0.6, 0.35][i]
            };
            let bx = x1 - 30.0 + i as f32 * 4.0;
            let bh = 12.0 * level;
            // SAFETY: menggambar di dalam BeginDraw/EndDraw.
            unsafe {
                self.dc.DrawLine(
                    Vector2 {
                        X: bx,
                        Y: h / 2.0 + 6.0,
                    },
                    Vector2 {
                        X: bx,
                        Y: h / 2.0 + 6.0 - bh,
                    },
                    &b,
                    2.0,
                    &stroke,
                );
            }
        }
        Ok((300.0, h, 18.0))
    }

    fn draw_cover(&self, cover: &ID2D1Bitmap1, tile: D2D_RECT_F) -> Result<()> {
        // SAFETY: bitmap dan geometri hidup hingga layer dilepas di dalam BeginDraw/EndDraw.
        unsafe {
            let round =
                self.dc
                    .GetFactory()?
                    .CreateRoundedRectangleGeometry(&D2D1_ROUNDED_RECT {
                        rect: tile,
                        radiusX: 10.0,
                        radiusY: 10.0,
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
                1.0,
                D2D1_INTERPOLATION_MODE_LINEAR,
                None,
                None,
            );
            self.dc.PopLayer();
            std::mem::ManuallyDrop::drop(&mut layer.geometricMask);
        }
        Ok(())
    }

    /// Pemutar saat kursor di atas pulau: sampul, judul, artis · sumber, tombol, progres.
    fn player(
        &self,
        np: &NowPlaying,
        at: Instant,
        x0: f32,
        x1: f32,
        buttons: &mut Vec<(f32, f32, f32, &'static str)>,
        seek_area: &mut Option<(D2D_RECT_F, u64)>,
    ) -> Result<(f32, f32, f32)> {
        let (pad, top) = (18.0, 10.0);
        let color = Self::source_color(np);
        let tile = D2D_RECT_F {
            left: x0 + pad,
            top,
            right: x0 + pad + 40.0,
            bottom: top + 40.0,
        };
        if let Some(cover) = self.cover {
            self.draw_cover(cover, tile)?;
        } else {
            self.fill_round(
                [tile.left, tile.top, tile.right, tile.bottom],
                10.0,
                color,
                0.28,
            )?;
            let note = self.text("♪", 20.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, 40.0, false)?;
            self.draw_text(
                &note,
                tile.left + (40.0 - note.w) / 2.0,
                tile.top + (40.0 - note.h) / 2.0,
                WHITE,
                0.95,
            )?;
        }

        let ctrl_w = 3.0 * 32.0 + 4.0;
        let tx = x0 + pad + 52.0;
        let tw = x1 - pad - ctrl_w - 8.0 - tx;
        let title = self.text(&np.title, 14.0, DWRITE_FONT_WEIGHT_SEMI_BOLD, tw, false)?;
        let sub_line = [np.artist.as_str(), np.source.as_str()]
            .iter()
            .filter(|s| !s.is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join(" · ");
        let sub = self.text(&sub_line, 12.0, DWRITE_FONT_WEIGHT_NORMAL, tw, false)?;
        let block = title.h + sub.h;
        self.draw_text(&title, tx, top + (40.0 - block) / 2.0, WHITE, 1.0)?;
        self.draw_text(&sub, tx, top + (40.0 - block) / 2.0 + title.h, WHITE, 0.62)?;

        // Tombol: sebelumnya, putar/jeda, berikutnya.
        let white = self.brush(WHITE, 1.0)?;
        let mut bx = x1 - pad - ctrl_w;
        let by = top + 4.0;
        for action in ["prev", "toggle", "next"] {
            let (cx, cy) = (bx + 16.0, by + 16.0);
            if action == "toggle" {
                self.circle(cx, cy, 16.0, WHITE, 0.12)?;
            }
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
                let bar = |s: &ID2D1GeometrySink, l: f32, w: f32| {
                    // SAFETY: sink terbuka.
                    unsafe {
                        s.BeginFigure(Vector2 { X: l, Y: cy - 6.0 }, D2D1_FIGURE_BEGIN_FILLED);
                        Self::line(s, l + w, cy - 6.0);
                        Self::line(s, l + w, cy + 6.0);
                        Self::line(s, l, cy + 6.0);
                        s.EndFigure(D2D1_FIGURE_END_CLOSED);
                    }
                };
                match action {
                    "prev" => {
                        bar(s, cx - 6.0, 2.0);
                        tri(
                            s,
                            [(cx + 6.0, cy - 6.0), (cx + 6.0, cy + 6.0), (cx - 3.0, cy)],
                        );
                    }
                    "next" => {
                        bar(s, cx + 4.0, 2.0);
                        tri(
                            s,
                            [(cx - 6.0, cy - 6.0), (cx - 6.0, cy + 6.0), (cx + 3.0, cy)],
                        );
                    }
                    _ if np.playing => {
                        bar(s, cx - 5.0, 3.5);
                        bar(s, cx + 1.5, 3.5);
                    }
                    _ => tri(
                        s,
                        [(cx - 4.0, cy - 7.0), (cx - 4.0, cy + 7.0), (cx + 7.0, cy)],
                    ),
                }
            })?;
            // SAFETY: menggambar di dalam BeginDraw/EndDraw.
            unsafe { self.dc.FillGeometry(&icon, &white, None) };
            buttons.push((bx, by, 32.0, action));
            bx += 34.0;
        }

        let mut h = top + 40.0 + 14.0;
        if np.duration_ms > 0 {
            let elapsed = if np.playing {
                at.elapsed().as_millis() as u64
            } else {
                0
            };
            let pos = (np.position_ms + elapsed).min(np.duration_ms);
            let clock = |ms: u64| format!("{}:{:02}", ms / 60_000, ms / 1000 % 60);
            let a = self.text(&clock(pos), 11.0, DWRITE_FONT_WEIGHT_NORMAL, 60.0, false)?;
            let b = self.text(
                &clock(np.duration_ms),
                11.0,
                DWRITE_FONT_WEIGHT_NORMAL,
                60.0,
                false,
            )?;
            let y = top + 40.0 + 10.0;
            self.draw_text(&a, x0 + pad, y, WHITE, 0.4)?;
            self.draw_text(&b, x1 - pad - b.w, y, WHITE, 0.4)?;
            let (l, r) = (x0 + pad + a.w + 8.0, x1 - pad - b.w - 8.0);
            let mid = y + a.h / 2.0;
            if np.can_seek && r > l {
                *seek_area = Some((
                    D2D_RECT_F {
                        left: l,
                        right: r,
                        top: mid - 8.0,
                        bottom: mid + 8.0,
                    },
                    np.duration_ms,
                ));
            }
            self.fill_round([l, mid - 1.5, r, mid + 1.5], 1.5, WHITE, 0.12)?;
            let frac = pos as f32 / np.duration_ms as f32;
            self.fill_round(
                [l, mid - 1.5, l + (r - l) * frac, mid + 1.5],
                1.5,
                WHITE,
                1.0,
            )?;
            h = y + a.h + 12.0;
        }
        Ok((380.0, h.ceil(), 26.0))
    }
}
