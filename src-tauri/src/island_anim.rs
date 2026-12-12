//! Bagian pulau yang tidak bergantung Windows: animasi dan pilihan tampilan.
//! Dipisah dari `island_view` supaya bisa dites di semua platform.
#![cfg_attr(not(windows), allow(dead_code))]

use crate::assistant::AssistantState;
use crate::overlay::{Model, UpdateNotice};
use crate::settings::{IslandPhysics, IslandStyle, IslandVisibility};

pub const ANIMATION_MS: u32 = 16;

/// Normalisasi setelan FPS UI Dynamic Island (`30` atau `60`; default `60`).
pub fn effective_island_fps(fps: u8) -> u8 {
    match fps {
        30 | 60 => fps,
        15 => 30,
        _ => 60,
    }
}

/// Selang frame dalam mikrodetik agar pace 60 / 30 fps tepat tanpa kuantisasi kasar.
pub fn frame_interval_us(fps: u8) -> u32 {
    1_000_000 / u32::from(effective_island_fps(fps))
}

/// Selang frame dalam milidetik (untuk batas minimal interval konten seperti timeline/lirik).
pub fn frame_interval_ms(fps: u8) -> u32 {
    match effective_island_fps(fps) {
        30 => 33,
        _ => ANIMATION_MS,
    }
}

/// Nilai yang bergerak halus menuju target (pegas teredam gaya Apple atau eksponensial).
#[derive(Debug, Clone, Copy)]
pub struct Smooth {
    pub value: f32,
    pub target: f32,
    pub vel: f32,
}

impl Smooth {
    pub fn new(v: f32) -> Self {
        Self {
            value: v,
            target: v,
            vel: 0.0,
        }
    }

    /// Maju `dt` detik; true kalau masih bergerak.
    #[cfg(test)]
    pub fn step(&mut self, dt: f32) -> bool {
        self.step_with(dt, IslandPhysics::Smooth)
    }

    pub fn step_with(&mut self, dt: f32, physics: IslandPhysics) -> bool {
        match physics {
            IslandPhysics::Spring => self.step_spring(dt, SPRING_OMEGA, SPRING_ZETA, 0.25, 2.0),
            IslandPhysics::Smooth => {
                self.vel = 0.0;
                self.step_to(dt, 0.4)
            }
        }
    }

    /// Pegas teredam analitik (solusi tertutup), jadi hasilnya sama persis di 30 maupun
    /// 60 fps. Integrasi Euler per frame membuat animasi melambat dan memantul beda
    /// tergantung FPS.
    fn step_spring(&mut self, dt: f32, omega: f32, zeta: f32, pos_tol: f32, vel_tol: f32) -> bool {
        let dt = dt.min(0.1);
        let x0 = self.value - self.target;
        if x0.abs() < f32::EPSILON {
            self.value = self.target;
            self.vel = 0.0;
            return false;
        }
        let v0 = self.vel;
        let wd = omega * (1.0 - zeta * zeta).max(0.0).sqrt();
        if wd < f32::EPSILON {
            return self.step_critically_damped(dt, omega, pos_tol, vel_tol);
        }
        let decay = (-zeta * omega * dt).exp();
        let cos = (wd * dt).cos();
        let sin = (wd * dt).sin();
        let x = decay * (x0 * cos + ((v0 + zeta * omega * x0) / wd) * sin);
        let v = decay * (v0 * cos - ((omega * omega * x0 + zeta * omega * v0) / wd) * sin);
        self.value = self.target + x;
        self.vel = v;
        if x.abs() < pos_tol && v.abs() < vel_tol {
            self.value = self.target;
            self.vel = 0.0;
            return false;
        }
        true
    }

    pub fn snap(&mut self, target: f32) {
        self.value = target;
        self.target = target;
        self.vel = 0.0;
    }

    pub fn step_with_motion(
        &mut self,
        dt: f32,
        physics: IslandPhysics,
        reduce_motion: bool,
    ) -> bool {
        if reduce_motion {
            self.value = self.target;
            self.vel = 0.0;
            false
        } else {
            self.step_with(dt, physics)
        }
    }

    pub fn step_to(&mut self, dt: f32, tolerance: f32) -> bool {
        self.step_to_tau(dt, 0.075, tolerance)
    }

    /// `step_to` dengan time constant sendiri (detik), untuk fade antar scene.
    pub fn step_to_tau(&mut self, dt: f32, tau: f32, tolerance: f32) -> bool {
        let k = 1.0 - (-dt / tau.max(0.001)).exp();
        self.value += (self.target - self.value) * k;
        self.vel = 0.0;
        if (self.target - self.value).abs() < tolerance {
            self.value = self.target;
            return false;
        }
        true
    }

    /// Pegas teredam kritis analitik (tanpa pantulan/overshoot, selalu stabil di semua fps).
    pub fn step_critically_damped(
        &mut self,
        dt: f32,
        omega: f32,
        pos_tol: f32,
        vel_tol: f32,
    ) -> bool {
        let dt = dt.min(0.05);
        let x = self.value - self.target;
        if x.abs() < f32::EPSILON {
            self.value = self.target;
            self.vel = 0.0;
            return false;
        }
        // Jika target baru berada di arah berlawanan atau laju lama bakal melompati target, jangan overshoot.
        let v = if x * self.vel > 0.0 { 0.0 } else { self.vel };
        let e = (-omega * dt).exp();
        let next_x = (x + (v + omega * x) * dt) * e;
        let next_v = (v - (v + omega * x) * omega * dt) * e;
        if next_x == 0.0 || (x > 0.0) != (next_x > 0.0) {
            self.value = self.target;
            self.vel = 0.0;
            return false;
        }
        self.value = self.target + next_x;
        self.vel = next_v;
        if next_x.abs() < pos_tol && next_v.abs() < vel_tol {
            self.value = self.target;
            self.vel = 0.0;
            return false;
        }
        true
    }

    pub fn moving(&self) -> bool {
        self.value != self.target
    }
}

pub const MINI_LYRIC_WIDTH_OMEGA: f32 = 11.5;
pub const LYRIC_TRANSITION_SECS: f32 = 0.38;

/// Parameter pegas gaya Apple: sedikit overshoot (sekitar 2-5 px) lalu tenang,
/// selesai dalam ~0.4 detik.
pub const SPRING_OMEGA: f32 = 22.0;
pub const SPRING_ZETA: f32 = 0.72;

/// Time constant fade-in scene baru dan fade-out scene lama (detik). Scene lama
/// menghilang lebih dulu supaya dua tata letak tidak saling tembus saat mode berganti.
pub const SCENE_FADE_IN_SECS: f32 = 0.06;
pub const SCENE_FADE_OUT_SECS: f32 = 0.045;

/// Kurva halus pergantian baris lirik: lembut di awal dan akhir tanpa hentakan mendadak.
pub fn lyric_curve(raw: f32) -> f32 {
    let p = raw.clamp(0.0, 1.0);
    let smooth = p * p * (3.0 - 2.0 * p);
    let ease_out = 1.0 - (1.0 - p).powi(3);
    0.45 * smooth + 0.55 * ease_out
}

/// 0..1 naik-turun halus dengan periode `p` detik.
pub fn wave(t: f32, p: f32, delay: f32) -> f32 {
    0.5 - 0.5 * (std::f32::consts::TAU * (t / p - delay)).cos()
}

pub const MINI_LEFT_PAD: f32 = 40.0;
pub const MINI_RIGHT_PAD: f32 = 16.0;
pub const MINI_CONTENT_GAP: f32 = 14.0;
pub const MINI_MIN_WIDTH: f32 = 148.0;
pub const PLAYER_WIDTH: f32 = 396.0;
pub const MINI_MAX_WIDTH: f32 = 316.0;
pub const MINI_LYRIC_MAX_WIDTH: f32 = 560.0;
pub const NOTIFY_WIDTH: f32 = 396.0;
pub const HUD_WIDTH: f32 = 232.0;
pub const BT_HUD_WIDTH: f32 = 296.0;
pub const HUB_WIDTH: f32 = 376.0;
pub const SHELF_WIDTH: f32 = 448.0;
pub const CALENDAR_WIDTH: f32 = 292.0;
pub const MEETING_WIDTH: f32 = 308.0;
pub const TIMER_COMPACT_WIDTH: f32 = 244.0;
pub const TIMER_EXPANDED_WIDTH: f32 = 376.0;
pub const POMODORO_COMPACT_WIDTH: f32 = 268.0;
pub const POMODORO_EXPANDED_WIDTH: f32 = 376.0;
pub const SPLIT_GAP: f32 = 6.0;
pub const SPLIT_NOTCH_SIZE: f32 = 30.0;
pub const SPLIT_CAPSULE_SIZE: f32 = 36.0;
pub const DROP_WIDTH: f32 = 448.0;
pub const DROP_REACH: f32 = 88.0;
pub const CAPSULE_TOP_GAP: f32 = 8.0;
pub const CAPSULE_LINE_GAP: f32 = 6.0;
pub const ISLAND_WIN_WIDTH: f32 = 720.0;
pub const ISLAND_EAR: f32 = 14.0;
pub const COLLAPSED_LINE_WIDTH: f32 = 84.0;
pub const COLLAPSED_LINE_HEIGHT: f32 = 4.0;
pub const COLLAPSED_LINE_HOVER_PAD_X: f32 = 10.0;
pub const COLLAPSED_LINE_HOVER_PAD_BOTTOM: f32 = 6.0;
pub const COLLAPSED_LINE_REGION_MARGIN: f32 = 2.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DipRect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PxRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl PxRect {
    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.left && x <= self.right && y >= self.top && y <= self.bottom
    }

    pub fn union(self, other: Self) -> Self {
        Self {
            left: self.left.min(other.left),
            top: self.top.min(other.top),
            right: self.right.max(other.right),
            bottom: self.bottom.max(other.bottom),
        }
    }
}

/// Area deteksi strip garis tipis (dalam DIP relatif terhadap jendela pulau).
pub fn collapsed_line_watch_dip(style: IslandStyle) -> DipRect {
    let cx = ISLAND_WIN_WIDTH / 2.0;
    let half_w = COLLAPSED_LINE_WIDTH / 2.0 + COLLAPSED_LINE_HOVER_PAD_X;
    let bottom = target_y(style, Mode::CollapsedLine, COLLAPSED_LINE_HEIGHT)
        + COLLAPSED_LINE_HEIGHT
        + COLLAPSED_LINE_HOVER_PAD_BOTTOM;
    DipRect {
        left: cx - half_w,
        top: 0.0,
        right: cx + half_w,
        bottom,
    }
}

/// Konversi area deteksi strip ke koordinat piksel layar inklusif untuk `CursorWatch`.
pub fn collapsed_line_watch_px(
    style: IslandStyle,
    win_left: i32,
    win_top: i32,
    scale: f32,
) -> PxRect {
    let s = scale.max(1.0);
    let dip = collapsed_line_watch_dip(style);
    PxRect {
        left: win_left + (dip.left * s) as i32,
        top: win_top + (dip.top * s) as i32,
        right: win_left + (dip.right * s).ceil() as i32,
        bottom: win_top + (dip.bottom * s).ceil() as i32,
    }
}

/// Batas `SetWindowRgn` (piksel relatif jendela, setengah terbuka `[left, top, right, bottom)`)
/// agar area deteksi strip garis tipis selalu tercakup saat `CollapsedLine` atau `line_hover`.
pub fn window_region_bounds_px(
    style: IslandStyle,
    mode: Mode,
    line_hover: bool,
    w_value: f32,
    h_value: f32,
    y_value: f32,
    scale: f32,
) -> (i32, i32, i32, i32) {
    let s = scale.max(1.0);
    let cx = ISLAND_WIN_WIDTH / 2.0;
    let base_pad_x = match style {
        IslandStyle::Notch => ISLAND_EAR + 4.0,
        IslandStyle::Capsule => 4.0,
    };
    let strip = collapsed_line_watch_dip(style);
    let strip_half_with_margin = (strip.right - strip.left) / 2.0 + COLLAPSED_LINE_REGION_MARGIN;
    let line_active = mode == Mode::CollapsedLine || line_hover;
    let half = if line_active {
        (w_value / 2.0 + base_pad_x).max(strip_half_with_margin)
    } else {
        w_value / 2.0 + base_pad_x
    };
    let mut bottom = (h_value + y_value + 10.0).max(1.0);
    if line_active {
        bottom = bottom.max(strip.bottom + COLLAPSED_LINE_REGION_MARGIN);
    }
    let bottom_px = (bottom * s).ceil() as i32;
    let top_px = match style {
        IslandStyle::Notch => 0,
        IslandStyle::Capsule => {
            if line_active {
                0
            } else {
                (((y_value - 4.0).max(0.0) * s) as i32).min((bottom_px - 1).max(0))
            }
        }
    };
    (
        ((cx - half) * s) as i32,
        top_px,
        ((cx + half) * s).ceil() as i32,
        bottom_px,
    )
}

/// Tinggi adaptif Drop Shelf hingga 3 baris (maks 254 DIP), sisanya di-scroll.
pub fn shelf_target_height(file_count: usize) -> f32 {
    if file_count == 0 {
        return 128.0;
    }
    let rows = file_count.div_ceil(2).min(3) as f32;
    (76.0 + rows * 52.0 + (rows - 1.0) * 8.0).min(254.0)
}

/// Zona piksel di atas layar tempat seretan file OLE dari Explorer membuka Drop Shelf.
pub fn drop_drag_zone_px(win_left: i32, win_top: i32, scale: f32) -> PxRect {
    let s = scale.max(1.0);
    let cx = ISLAND_WIN_WIDTH / 2.0;
    let half = DROP_WIDTH / 2.0 + 18.0;
    PxRect {
        left: win_left + ((cx - half) * s) as i32,
        top: win_top,
        right: win_left + ((cx + half) * s).ceil() as i32,
        bottom: win_top + (DROP_REACH * s).ceil() as i32,
    }
}

/// Batas piksel layar inklusif untuk mempertahankan `line_hover` sebelum `TrackMouseEvent` aktif:
/// gabungan kotak deteksi strip dan region jendela pulau yang sedang terbuka.
pub fn line_hover_watch_px(
    style: IslandStyle,
    win_left: i32,
    win_top: i32,
    region_bounds: (i32, i32, i32, i32),
    scale: f32,
) -> PxRect {
    let strip = collapsed_line_watch_px(style, win_left, win_top, scale);
    let region = PxRect {
        left: win_left + region_bounds.0,
        top: win_top + region_bounds.1,
        right: win_left + (region_bounds.2 - 1).max(region_bounds.0),
        bottom: win_top + (region_bounds.3 - 1).max(region_bounds.1),
    };
    strip.union(region)
}

/// Posisi vertikal `y.target` pulau sesuai gaya (`Notch` di y=0 atau `Capsule` mengambang).
pub fn target_y(style: IslandStyle, mode: Mode, h: f32) -> f32 {
    if mode == Mode::None {
        return -(h + 30.0);
    }
    match style {
        IslandStyle::Notch => 0.0,
        IslandStyle::Capsule => {
            if mode == Mode::CollapsedLine {
                CAPSULE_LINE_GAP
            } else {
                CAPSULE_TOP_GAP
            }
        }
    }
}

/// Opasitas latar hitam pulau menurut tingginya: penuh mulai 16 DIP, habis di tinggi garis
/// (`CollapsedLine`), jadi garis tipis tampil sendiri tanpa balok hitam di belakangnya.
pub fn backdrop_alpha(h: f32) -> f32 {
    ((h - COLLAPSED_LINE_HEIGHT) / 12.0).clamp(0.0, 1.0)
}

/// Radius sudut bentuk pulau; pada `Capsule` kartu tinggi dibatasi 22 px agar sudut atas tidak
/// memotong ikon aplikasi, sementara pil pendek membulat penuh.
pub fn shape_corner_radius(style: IslandStyle, h: f32, r: f32) -> f32 {
    let base = r.min(h / 2.0).max(0.0);
    match style {
        IslandStyle::Notch => base,
        IslandStyle::Capsule if h > 60.0 => base.min(22.0),
        IslandStyle::Capsule => base,
    }
}

/// Tata letak sisi kanan pemutar mini yang dihitung dari tepi kanan ke dalam.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MiniRightLayout {
    pub right_reserve: f32,
    pub clock_right_offset: Option<f32>,
    pub battery_center_offset: Option<f32>,
    pub paused_center_offset: Option<f32>,
}

/// Hitung posisi elemen sisi kanan pemutar mini (jam, baterai, titik jeda) agar rapat
/// ke tepi kanan tanpa menyisakan ruang kosong saat indikator tertentu tidak aktif.
pub fn mini_right_layout(
    clock_w: Option<f32>,
    show_battery: bool,
    paused: bool,
) -> MiniRightLayout {
    let mut cursor = 0.0f32;
    let paused_center_offset = if paused {
        cursor = 29.5;
        Some(22.0)
    } else {
        None
    };
    let battery_center_offset = if show_battery {
        let batt_right = if cursor > 0.0 { cursor + 8.0 } else { 16.0 };
        cursor = batt_right + 36.0;
        Some(batt_right + 18.0)
    } else {
        None
    };
    let clock_right_offset = if let Some(cw) = clock_w {
        let right_off = if cursor > 0.0 { cursor + 8.0 } else { 16.0 };
        cursor = right_off + cw.max(0.0);
        Some(right_off)
    } else {
        None
    };
    let right_reserve = if cursor > 0.0 {
        cursor + MINI_CONTENT_GAP
    } else {
        MINI_RIGHT_PAD
    };
    MiniRightLayout {
        right_reserve,
        clock_right_offset,
        battery_center_offset,
        paused_center_offset,
    }
}

/// Batas maksimum lebar teks judul/lirik pada pemutar mini agar tidak menabrak sisi kanan.
pub fn mini_max_text_width(right: MiniRightLayout) -> f32 {
    mini_max_text_width_for(right, MINI_MAX_WIDTH)
}

pub fn mini_max_text_width_for(right: MiniRightLayout, max_w: f32) -> f32 {
    (max_w - MINI_LEFT_PAD - right.right_reserve).max(24.0)
}

/// Lebar dinamis pemutar mini mengikuti panjang konten teks serta elemen sisi kanan yang aktif.
pub fn mini_width(content_w: f32, right: MiniRightLayout) -> f32 {
    mini_width_for(content_w, right, MINI_MAX_WIDTH)
}

pub fn mini_width_for(content_w: f32, right: MiniRightLayout, max_w: f32) -> f32 {
    (MINI_LEFT_PAD + content_w.max(0.0) + right.right_reserve).clamp(MINI_MIN_WIDTH, max_w)
}

/// Lebar baris kabar pembaruan (36 px, satu baris).
pub fn update_line_width(n: &UpdateNotice) -> f32 {
    match n {
        UpdateNotice::Done { .. } => 250.0,
        UpdateNotice::Failed => 310.0,
        _ => 300.0,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitSide {
    Left,
    Right,
}

/// Ukuran dan posisi DIP detached bubble saat Split Live Activity aktif.
pub fn split_bubble_dip_rect(
    side: SplitSide,
    style: IslandStyle,
    w_value: f32,
    y_value: f32,
    split_both_priv: bool,
) -> DipRect {
    let base = if style == IslandStyle::Capsule {
        SPLIT_CAPSULE_SIZE
    } else {
        SPLIT_NOTCH_SIZE
    };
    let bw = if split_both_priv { base + 12.0 } else { base };
    let bh = base;
    let bx0 = match side {
        SplitSide::Right => (ISLAND_WIN_WIDTH + w_value) / 2.0 + SPLIT_GAP,
        SplitSide::Left => (ISLAND_WIN_WIDTH - w_value) / 2.0 - SPLIT_GAP - bw,
    };
    let by0 = match style {
        IslandStyle::Capsule => y_value,
        IslandStyle::Notch => 3.0,
    };
    DipRect {
        left: bx0,
        top: by0,
        right: bx0 + bw,
        bottom: by0 + bh,
    }
}

pub fn split_bubble_bounds_px(
    side: SplitSide,
    style: IslandStyle,
    w_value: f32,
    y_value: f32,
    split_both_priv: bool,
    scale: f32,
) -> (i32, i32, i32, i32) {
    let s = scale.max(1.0);
    let r = split_bubble_dip_rect(side, style, w_value, y_value, split_both_priv);
    (
        ((r.left - 3.0) * s) as i32,
        ((r.top - 3.0).max(0.0) * s) as i32,
        ((r.right + 3.0) * s).ceil() as i32,
        ((r.bottom + 3.0) * s).ceil() as i32,
    )
}

/// Ukuran pulau saat siaga berdasarkan kombinasi jam dan ikon baterai yang tampil.
pub fn idle_dimensions(show_clock: bool, show_battery: bool) -> (f32, f32, f32) {
    match (show_clock, show_battery) {
        (true, true) => (178.0, 28.0, 14.0),
        (true, false) => (142.0, 28.0, 14.0),
        (false, true) => (122.0, 28.0, 14.0),
        (false, false) => (62.0, 28.0, 14.0),
    }
}

/// Ukuran pulau siaga dengan dukungan ikon privasi langsung (kamera / mikrofon).
pub fn idle_dimensions_with_privacy(
    show_clock: bool,
    show_battery: bool,
    cam: bool,
    mic: bool,
) -> (f32, f32, f32) {
    let (mut w, h, r) = idle_dimensions(show_clock, show_battery);
    if cam && mic {
        w += 34.0;
    } else if cam || mic {
        w += 18.0;
    }
    (w, h, r)
}

/// Milidetik hingga pergantian menit berikutnya (untuk memperbarui jam tanpa polling boros).
pub fn ms_until_next_minute(second: u32, millis: u32) -> u32 {
    let passed = u64::from(second.min(59)) * 1000 + u64::from(millis.min(999));
    60_000u64.saturating_sub(passed).clamp(50, 60_000) as u32
}

/// Campuran konten mengikuti animasi hover, termasuk saat arahnya berbalik.
pub fn player_reveal(progress: f32) -> f32 {
    let p = progress.clamp(0.0, 1.0);
    p * p * (3.0 - 2.0 * p)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    None,
    CollapsedLine,
    Idle,
    Hub,
    Compact,
    Card,
    /// Alarm berbunyi dengan tombol Hentikan (prioritas tertinggi setelah asisten aktif).
    Alarm,
    Notify,
    HudPeek,
    Mini,
    Player,
    /// Hitung mundur alarm/timer.
    Timer,
    Stopwatch,
    Pomodoro,
    Calendar,
    Meeting,
    VoiceInvite,
    Shelf,
    /// Kartu "Update tersedia" dengan tombol Pasang / Nanti.
    UpdateCard,
    /// Satu baris kabar pembaruan: mengunduh, memasang, selesai, gagal.
    UpdateLine,
    /// Sapaan singkat maskot saat aplikasi dibuka ("Siang, Kak!").
    Greet,
}

impl Mode {
    pub fn is_media(self) -> bool {
        matches!(self, Self::Mini | Self::Player)
    }

    pub fn is_timer_or_sw(self) -> bool {
        matches!(self, Self::Timer | Self::Stopwatch)
    }

    pub fn is_pomodoro(self) -> bool {
        self == Self::Pomodoro
    }

    pub fn player_target(self) -> f32 {
        if self == Self::Player {
            1.0
        } else {
            0.0
        }
    }

    pub fn scene_key(self, state: AssistantState) -> (Self, Option<AssistantState>) {
        match self {
            Self::Card => (self, Some(state)),
            Self::Player => (Self::Mini, None),
            _ => (self, None),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StackPage {
    Hub,
    Pomodoro,
    Timer,
    Shelf,
    HwMonitor,
}

/// Halaman Smart Stack yang sedang aktif, selalu dimulai dari Hub lalu halaman lain yang menyala.
pub fn stack_pages(m: &Model) -> Vec<StackPage> {
    let mut pages = vec![StackPage::Hub];
    if m.pomodoro_enabled {
        pages.push(StackPage::Pomodoro);
    }
    if m.timer_enabled {
        pages.push(StackPage::Timer);
    }
    if m.shelf_enabled {
        pages.push(StackPage::Shelf);
    }
    if m.hw_monitor_enabled {
        pages.push(StackPage::HwMonitor);
    }
    pages
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitSecondary {
    Pomodoro,
    Timer,
    Privacy,
    Download,
    Meeting,
}

/// Bubble unduhan di kiri pill utama; disembunyikan saat kartu Hub/Pomodoro/Timer terbuka.
pub fn split_left(m: &Model, mode: Mode, window: WindowMode) -> Option<SplitSecondary> {
    if !m.enabled
        || window == WindowMode::Fullscreen
        || window.shows_line(m.effective_visibility())
        || matches!(
            mode,
            Mode::None
                | Mode::CollapsedLine
                | Mode::Hub
                | Mode::Pomodoro
                | Mode::Timer
                | Mode::Stopwatch
                | Mode::Shelf
                | Mode::Card
                | Mode::Alarm
                | Mode::UpdateCard
                | Mode::Notify
                | Mode::VoiceInvite
        )
    {
        return None;
    }
    m.download.as_ref().map(|_| SplitSecondary::Download)
}

pub fn split_secondary(m: &Model, mode: Mode, window: WindowMode) -> Option<SplitSecondary> {
    // Visible lyrics can keep Mini on screen even when split destinations are suppressed.
    if window == WindowMode::Fullscreen || window.shows_line(m.effective_visibility()) {
        return None;
    }
    let privacy = m.privacy_enabled && m.privacy.any_visible();
    let timer_active = m.timer.is_some() || (m.timer_enabled && m.stopwatch.active);
    let pomo_active = m.pomodoro_enabled && m.pomodoro.active;
    let meeting_active = m.meeting_enabled && m.meeting.is_some();
    match mode {
        Mode::Player | Mode::Hub => {
            if meeting_active {
                Some(SplitSecondary::Meeting)
            } else {
                None
            }
        }
        Mode::Mini => {
            if pomo_active {
                Some(SplitSecondary::Pomodoro)
            } else if timer_active {
                Some(SplitSecondary::Timer)
            } else if privacy {
                Some(SplitSecondary::Privacy)
            } else {
                None
            }
        }
        Mode::Pomodoro => {
            if meeting_active {
                Some(SplitSecondary::Meeting)
            } else if timer_active {
                Some(SplitSecondary::Timer)
            } else if privacy {
                Some(SplitSecondary::Privacy)
            } else {
                None
            }
        }
        Mode::Timer | Mode::Stopwatch => {
            if meeting_active {
                Some(SplitSecondary::Meeting)
            } else if pomo_active {
                Some(SplitSecondary::Pomodoro)
            } else if privacy {
                Some(SplitSecondary::Privacy)
            } else {
                None
            }
        }
        Mode::Meeting => {
            if pomo_active {
                Some(SplitSecondary::Pomodoro)
            } else if timer_active {
                Some(SplitSecondary::Timer)
            } else if privacy {
                Some(SplitSecondary::Privacy)
            } else {
                None
            }
        }
        _ => None,
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub struct UiHints {
    pub media_hover: bool,
    pub idle_hover: bool,
    pub line_hover: bool,
    pub hub_pinned: bool,
    pub timer_focus: bool,
    pub pomodoro_focus: bool,
    pub meeting_focus: bool,
    pub shelf_drag: bool,
    pub lyrics_hidden: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowMode {
    Desktop,
    Normal,
    Maximized,
    Fullscreen,
}

impl WindowMode {
    pub fn shows_line(self, vis: IslandVisibility) -> bool {
        vis == IslandVisibility::CollapseOnMaximize
            && matches!(self, Self::Maximized | Self::Fullscreen)
    }

    pub fn has_app(self) -> bool {
        self != Self::Desktop
    }
}

#[cfg(test)]
pub fn mode_with_display(
    m: &Model,
    media_hover: bool,
    window: WindowMode,
    line_hover: bool,
) -> Mode {
    mode_with_hints(
        m,
        UiHints {
            media_hover,
            line_hover,
            ..Default::default()
        },
        window,
    )
}

fn has_visible_lyrics(m: &Model, hints: UiHints) -> bool {
    !hints.lyrics_hidden
        && m.lyrics.is_some()
        && m.media
            .as_ref()
            .is_some_and(|np| !np.source.to_ascii_lowercase().contains("youtube"))
}

pub fn mode_with_hints(m: &Model, hints: UiHints, window: WindowMode) -> Mode {
    if !m.enabled {
        return Mode::None;
    }
    let vis = m.effective_visibility();
    let line = window.shows_line(vis);
    let greet = window != WindowMode::Fullscreen;
    let effective_media_hover = hints.media_hover || (line && hints.line_hover);
    let mode = pick_mode_hints(
        m,
        UiHints {
            media_hover: effective_media_hover,
            ..hints
        },
        greet,
    );
    let keep_lyrics = mode.is_media() && has_visible_lyrics(m, hints);
    if hints.shelf_drag && m.shelf_enabled && window != WindowMode::Fullscreen {
        return Mode::Shelf;
    }
    if line && !hints.line_hover {
        if mode == Mode::Alarm {
            Mode::Alarm
        } else if keep_lyrics
            || (window == WindowMode::Maximized
                && matches!(
                    mode,
                    Mode::Notify
                        | Mode::UpdateCard
                        | Mode::UpdateLine
                        | Mode::HudPeek
                        | Mode::Shelf
                        | Mode::Calendar
                ))
        {
            mode
        } else if m.alarm_ringing.is_some() {
            Mode::Alarm
        } else {
            Mode::CollapsedLine
        }
    } else if vis == IslandVisibility::HideOnApp && window.has_app() {
        let keep = if window == WindowMode::Fullscreen {
            matches!(
                mode,
                Mode::Compact | Mode::Card | Mode::Alarm | Mode::Notify | Mode::UpdateCard
            )
        } else {
            matches!(
                mode,
                Mode::Compact
                    | Mode::Card
                    | Mode::Alarm
                    | Mode::Notify
                    | Mode::HudPeek
                    | Mode::UpdateCard
                    | Mode::UpdateLine
                    | Mode::Shelf
                    | Mode::Calendar
            )
        };
        if keep {
            mode
        } else {
            Mode::None
        }
    } else if window == WindowMode::Fullscreen
        && !line
        && !keep_lyrics
        && (matches!(
            mode,
            Mode::Idle
                | Mode::Hub
                | Mode::Timer
                | Mode::Stopwatch
                | Mode::Pomodoro
                | Mode::Calendar
                | Mode::Meeting
                | Mode::HudPeek
                | Mode::Shelf
                | Mode::UpdateLine
                | Mode::Greet
                | Mode::VoiceInvite
        ) || mode.is_media())
    {
        Mode::None
    } else {
        mode
    }
}

#[cfg(test)]
pub fn mode_of(m: &Model, hover: bool) -> Mode {
    pick_mode_hints(
        m,
        UiHints {
            media_hover: hover,
            ..Default::default()
        },
        true,
    )
}

fn pick_mode_hints(m: &Model, hints: UiHints, greet: bool) -> Mode {
    if m.active && m.assistant.state != AssistantState::Idle {
        let asking =
            m.assistant.state == AssistantState::Listening && !m.assistant.reply.is_empty();
        if m.assistant.state == AssistantState::Listening && !asking {
            Mode::Compact
        } else {
            Mode::Card
        }
    } else if m.alarm_ringing.is_some() {
        Mode::Alarm
    } else if hints.shelf_drag || (m.shelf_open && m.shelf_enabled) {
        Mode::Shelf
    } else if greet
        && m.greeting
            .as_ref()
            .is_some_and(|g| g.until > std::time::Instant::now())
    {
        Mode::Greet
    } else if m.notification.is_some() {
        Mode::Notify
    } else if m
        .volume_hud
        .as_ref()
        .is_some_and(|h| h.until > std::time::Instant::now())
    {
        Mode::HudPeek
    } else if m.jarvis_enabled
        && m.voice_invite
            .as_ref()
            .is_some_and(|v| v.until > std::time::Instant::now())
    {
        Mode::VoiceInvite
    } else if let Some(update) = &m.update {
        if update.is_card() {
            Mode::UpdateCard
        } else {
            Mode::UpdateLine
        }
    } else if hints.hub_pinned {
        Mode::Hub
    } else if hints.pomodoro_focus && m.pomodoro_enabled && m.pomodoro.active {
        Mode::Pomodoro
    } else if hints.timer_focus && (m.timer.is_some() || (m.timer_enabled && m.stopwatch.active)) {
        if m.timer.is_some() {
            Mode::Timer
        } else {
            Mode::Stopwatch
        }
    } else if hints.meeting_focus && m.meeting_enabled && m.meeting.is_some() {
        Mode::Meeting
    } else if m.media.is_some() && hints.media_hover {
        Mode::Player
    } else if m.meeting_enabled && m.meeting.is_some() {
        Mode::Meeting
    } else if m.media.is_some() {
        Mode::Mini
    } else if m.pomodoro_enabled && m.pomodoro.active {
        Mode::Pomodoro
    } else if m.timer.is_some() {
        Mode::Timer
    } else if m.timer_enabled && m.stopwatch.active {
        Mode::Stopwatch
    } else if m.calendar_enabled && m.calendar.is_some() {
        Mode::Calendar
    } else if hints.idle_hover {
        Mode::Hub
    } else {
        Mode::Idle
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::island::NowPlaying;

    #[test]
    fn smooth_reaches_target() {
        let mut s = Smooth::new(100.0);
        s.target = 300.0;
        let mut frames = 0;
        while s.step(1.0 / 60.0) {
            frames += 1;
            assert!(frames < 120, "animasi tidak selesai");
        }
        assert_eq!(s.value, 300.0);
    }

    #[test]
    fn player_reveal_starts_from_mode_and_follows_hover_reversal() {
        let mut hover = Smooth::new(Mode::Mini.player_target());
        assert_eq!(player_reveal(hover.value), 0.0);
        hover.target = Mode::Player.player_target();
        hover.step_to(0.048, 0.01);
        let opening = player_reveal(hover.value);
        assert!(opening > 0.0 && opening < 1.0);
        hover.target = Mode::Mini.player_target();
        assert_eq!(player_reveal(hover.value), opening);
        hover.step_to(0.016, 0.01);
        assert!(player_reveal(hover.value) < opening);
        assert_eq!(player_reveal(Mode::Player.player_target()), 1.0);
    }

    #[test]
    fn mode_follows_state() {
        let mut m = Model::default();
        assert_eq!(mode_of(&m, false), Mode::Idle);
        m.media = Some(NowPlaying::default());
        assert_eq!(mode_of(&m, false), Mode::Mini);
        assert_eq!(mode_of(&m, true), Mode::Player);
        m.notification = Some(crate::overlay::NotificationBanner {
            id: 1,
            primary_id: String::new(),
            app: "Discord".into(),
            title: "Pesan baru".into(),
            body: "Halo".into(),
            accent: 0x5865f2,
            icon: None,
        });
        assert_eq!(mode_of(&m, false), Mode::Notify);
        m.active = true;
        m.assistant.state = AssistantState::Listening;
        assert_eq!(mode_of(&m, true), Mode::Compact);
        m.assistant.reply = "Mau putar apa?".into();
        assert_eq!(mode_of(&m, false), Mode::Card);
        // Hitung mundur tampil hanya saat diam dan tanpa lagu.
        m.timer = Some(crate::overlay::IslandTimer {
            id: Some(1),
            label: "rapat".into(),
            due: std::time::Instant::now(),
            paused_left: None,
            total: std::time::Duration::from_secs(600),
        });
        assert_eq!(mode_of(&m, false), Mode::Card);
        m.active = false;
        m.notification = None;
        assert_eq!(mode_of(&m, false), Mode::Mini);
        m.media = None;
        assert_eq!(mode_of(&m, false), Mode::Timer);
    }

    #[test]
    fn update_notice_sits_between_notifications_and_music() {
        let mut m = Model {
            update: Some(UpdateNotice::Available {
                version: "0.6.31".into(),
                current: "0.6.24".into(),
            }),
            media: Some(NowPlaying::default()),
            ..Default::default()
        };
        assert_eq!(mode_of(&m, false), Mode::UpdateCard);
        m.update = Some(UpdateNotice::Downloading {
            version: "0.6.31".into(),
            percent: Some(40),
        });
        assert_eq!(mode_of(&m, false), Mode::UpdateLine);
        // Asisten yang aktif selalu menang.
        m.active = true;
        m.assistant.state = AssistantState::Thinking;
        assert_eq!(mode_of(&m, false), Mode::Card);
        // Baris kabar disembunyikan saat layar penuh tanpa garis, seperti mode diam.
        m.active = false;
        assert_eq!(
            mode_with_display(&m, false, WindowMode::Fullscreen, false),
            Mode::None
        );
    }

    #[test]
    fn clock_interval_waits_for_next_minute() {
        assert_eq!(ms_until_next_minute(0, 0), 60_000);
        assert_eq!(ms_until_next_minute(30, 500), 29_500);
        assert_eq!(ms_until_next_minute(59, 980), 50);
    }

    #[test]
    fn idle_and_mini_sizes_adapt_to_clock_and_battery() {
        assert_eq!(idle_dimensions(false, false), (62.0, 28.0, 14.0));
        assert_eq!(idle_dimensions(true, false), (142.0, 28.0, 14.0));
        assert_eq!(idle_dimensions(false, true), (122.0, 28.0, 14.0));
        assert_eq!(idle_dimensions(true, true), (178.0, 28.0, 14.0));

        // Memutar lagu dengan jam aktif tanpa baterai: jam mepet kanan (offset 16), tanpa celah paused_dots.
        let play_clock = mini_right_layout(Some(32.0), false, false);
        assert_eq!(play_clock.clock_right_offset, Some(16.0));
        assert_eq!(play_clock.battery_center_offset, None);
        assert_eq!(play_clock.paused_center_offset, None);
        assert_eq!(play_clock.right_reserve, 62.0);
        // Judul pendek (120 px) menyusut dinamis agar kiri jam tidak kosong.
        assert_eq!(mini_width(120.0, play_clock), 222.0);
        // Judul sangat pendek dijaga minimal MINI_MIN_WIDTH.
        assert_eq!(mini_width(20.0, play_clock), MINI_MIN_WIDTH);
        // Judul sangat panjang dibatasi MINI_MAX_WIDTH (lebih ramping daripada kartu Player penuh).
        assert_eq!(mini_width(500.0, play_clock), MINI_MAX_WIDTH);
        assert_eq!(MINI_MAX_WIDTH, 316.0);
        assert_eq!(mini_max_text_width(play_clock), 214.0);

        // Saat dijeda + jam + baterai, ruang sisi kanan bertambah secara berurutan tanpa bertumpuk.
        let paused_all = mini_right_layout(Some(32.0), true, true);
        assert_eq!(paused_all.paused_center_offset, Some(22.0));
        assert_eq!(paused_all.battery_center_offset, Some(55.5));
        assert_eq!(paused_all.clock_right_offset, Some(81.5));
        assert_eq!(paused_all.right_reserve, 127.5);
    }

    #[test]
    fn greeting_never_shows_over_fullscreen() {
        let mut m = Model {
            fullscreen_line: true,
            greeting: Some(crate::overlay::Greeting {
                text: "Pagi!".into(),
                until: std::time::Instant::now() + std::time::Duration::from_secs(5),
            }),
            ..Model::default()
        };
        use WindowMode::{Fullscreen, Normal};
        assert_eq!(mode_with_display(&m, false, Normal, false), Mode::Greet);
        assert_eq!(mode_with_display(&m, false, Fullscreen, true), Mode::Idle);
        m.notification = Some(crate::overlay::NotificationBanner {
            id: 1,
            primary_id: String::new(),
            app: "Discord".into(),
            title: "Pesan baru".into(),
            body: "Halo".into(),
            accent: 0x5865f2,
            icon: None,
        });
        assert_eq!(mode_with_display(&m, false, Fullscreen, true), Mode::Notify);
        m.fullscreen_line = false;
        m.notification = None;
        assert_eq!(mode_with_display(&m, false, Fullscreen, false), Mode::None);
    }

    #[test]
    fn fullscreen_line_reveals_current_activity_only_while_hovered() {
        let mut m = Model {
            fullscreen_line: true,
            ..Model::default()
        };
        use WindowMode::{Fullscreen, Maximized, Normal};
        let select = |m: &Model, window, hovered| mode_with_display(m, false, window, hovered);
        assert_eq!(select(&m, Fullscreen, false), Mode::CollapsedLine);
        assert_eq!(select(&m, Fullscreen, true), Mode::Idle);
        assert_eq!(select(&m, Maximized, false), Mode::CollapsedLine);
        assert_eq!(select(&m, Maximized, true), Mode::Idle);
        m.media = Some(NowPlaying::default());
        assert_eq!(select(&m, Fullscreen, false), Mode::CollapsedLine);
        assert_eq!(select(&m, Fullscreen, true), Mode::Player);
        assert_eq!(select(&m, Maximized, true), Mode::Player);
        assert_eq!(select(&m, Normal, false), Mode::Mini);
        m.active = true;
        m.assistant.state = AssistantState::Listening;
        assert_eq!(select(&m, Fullscreen, false), Mode::CollapsedLine);
        assert_eq!(select(&m, Fullscreen, true), Mode::Compact);

        m.fullscreen_line = false;
        assert_eq!(select(&m, Fullscreen, false), Mode::Compact);
        m.active = false;
        assert_eq!(select(&m, Fullscreen, true), Mode::None);
        assert_eq!(select(&m, Maximized, false), Mode::Mini);
        assert_eq!(select(&m, Normal, false), Mode::Mini);

        // Hitung mundur ikut disembunyikan di layar penuh, atau jadi garis kalau diaktifkan.
        m.media = None;
        m.timer = Some(crate::overlay::IslandTimer {
            id: Some(2),
            label: "teh".into(),
            due: std::time::Instant::now(),
            paused_left: None,
            total: std::time::Duration::from_secs(60),
        });
        assert_eq!(select(&m, Fullscreen, false), Mode::None);
        assert_eq!(select(&m, Maximized, false), Mode::Timer);
        assert_eq!(select(&m, Normal, false), Mode::Timer);
        m.fullscreen_line = true;
        assert_eq!(select(&m, Fullscreen, false), Mode::CollapsedLine);
        assert_eq!(select(&m, Maximized, false), Mode::CollapsedLine);
        assert_eq!(select(&m, Fullscreen, true), Mode::Timer);
        assert_eq!(select(&m, Maximized, true), Mode::Timer);

        // Kabar pembaruan dan notifikasi tetap muncul saat jendela hanya Maximized,
        // lalu kembali menjadi garis bila hilang (tetap terlipat di Fullscreen).
        m.timer = None;
        m.update = Some(UpdateNotice::Available {
            version: "0.9.0".into(),
            current: "0.8.0".into(),
        });
        assert_eq!(select(&m, Maximized, false), Mode::UpdateCard);
        assert_eq!(select(&m, Fullscreen, false), Mode::CollapsedLine);
        m.update = Some(UpdateNotice::Done {
            version: "0.9.0".into(),
        });
        assert_eq!(select(&m, Maximized, false), Mode::UpdateLine);
        assert_eq!(select(&m, Fullscreen, false), Mode::CollapsedLine);
        m.update = None;
        assert_eq!(select(&m, Maximized, false), Mode::CollapsedLine);
        m.notification = Some(crate::overlay::NotificationBanner {
            id: 1,
            primary_id: String::new(),
            app: "Jarvis".into(),
            title: "Hai".into(),
            body: String::new(),
            accent: 0,
            icon: None,
        });
        assert_eq!(select(&m, Maximized, false), Mode::Notify);
        assert_eq!(select(&m, Fullscreen, false), Mode::CollapsedLine);
    }

    #[test]
    fn capsule_and_notch_vertical_offsets_and_radii() {
        assert_eq!(target_y(IslandStyle::Notch, Mode::Idle, 28.0), 0.0);
        assert_eq!(
            target_y(IslandStyle::Capsule, Mode::Idle, 28.0),
            CAPSULE_TOP_GAP
        );
        assert_eq!(
            target_y(IslandStyle::Capsule, Mode::CollapsedLine, 4.0),
            CAPSULE_LINE_GAP
        );
        assert_eq!(target_y(IslandStyle::Capsule, Mode::None, 36.0), -66.0);
        assert_eq!(shape_corner_radius(IslandStyle::Notch, 100.0, 28.0), 28.0);
        assert_eq!(shape_corner_radius(IslandStyle::Capsule, 100.0, 28.0), 22.0);
        assert_eq!(shape_corner_radius(IslandStyle::Capsule, 36.0, 18.0), 18.0);
    }

    #[test]
    fn hide_on_app_shows_only_on_desktop_or_active_events() {
        let mut m = Model {
            visibility: IslandVisibility::HideOnApp,
            ..Model::default()
        };
        use WindowMode::{Desktop, Fullscreen, Maximized, Normal};
        let pick = |m: &Model, w| mode_with_display(m, false, w, false);
        assert_eq!(pick(&m, Desktop), Mode::Idle);
        assert_eq!(pick(&m, Normal), Mode::None);
        assert_eq!(pick(&m, Maximized), Mode::None);
        assert_eq!(pick(&m, Fullscreen), Mode::None);

        m.media = Some(NowPlaying::default());
        assert_eq!(pick(&m, Desktop), Mode::Mini);
        assert_eq!(pick(&m, Normal), Mode::None);

        m.notification = Some(crate::overlay::NotificationBanner {
            id: 2,
            primary_id: String::new(),
            app: "WhatsApp".into(),
            title: "Pesan".into(),
            body: "Halo".into(),
            accent: 0x25d366,
            icon: None,
        });
        assert_eq!(pick(&m, Normal), Mode::Notify);
        assert_eq!(pick(&m, Maximized), Mode::Notify);

        m.notification = None;
        m.active = true;
        m.assistant.state = AssistantState::Listening;
        assert_eq!(pick(&m, Normal), Mode::Compact);
        assert_eq!(pick(&m, Fullscreen), Mode::Compact);
    }

    #[test]
    fn collapsed_line_watch_is_always_inside_window_region() {
        let win_left = 420;
        let win_top = 0;
        for style in [IslandStyle::Notch, IslandStyle::Capsule] {
            let line_y = target_y(style, Mode::CollapsedLine, COLLAPSED_LINE_HEIGHT);
            let idle_y = target_y(style, Mode::Idle, 28.0);
            for scale in [1.0f32, 1.25, 1.5, 1.75, 2.0, 2.5] {
                let watch = collapsed_line_watch_px(style, win_left, win_top, scale);
                for (mode, line_hover, w, h, y) in [
                    (
                        Mode::CollapsedLine,
                        false,
                        COLLAPSED_LINE_WIDTH,
                        COLLAPSED_LINE_HEIGHT,
                        line_y,
                    ),
                    (
                        Mode::CollapsedLine,
                        false,
                        COLLAPSED_LINE_WIDTH,
                        COLLAPSED_LINE_HEIGHT,
                        -66.0,
                    ),
                    (
                        Mode::Idle,
                        true,
                        COLLAPSED_LINE_WIDTH,
                        COLLAPSED_LINE_HEIGHT,
                        line_y,
                    ),
                    (Mode::Idle, true, 52.0, 28.0, idle_y),
                    (Mode::Player, true, PLAYER_WIDTH, 104.0, idle_y),
                ] {
                    let (rl, rt, rr, rb) =
                        window_region_bounds_px(style, mode, line_hover, w, h, y, scale);
                    assert!(
                        watch.left >= win_left + rl,
                        "style={style:?} scale={scale} mode={mode:?}: watch.left {} < region {}",
                        watch.left,
                        win_left + rl
                    );
                    assert!(
                        watch.right < win_left + rr,
                        "style={style:?} scale={scale} mode={mode:?}: watch.right {} >= region {}",
                        watch.right,
                        win_left + rr
                    );
                    assert!(
                        watch.top >= win_top + rt,
                        "style={style:?} scale={scale} mode={mode:?}: watch.top {} < region {}",
                        watch.top,
                        win_top + rt
                    );
                    assert!(
                        watch.bottom < win_top + rb,
                        "style={style:?} scale={scale} mode={mode:?}: watch.bottom {} >= region {}",
                        watch.bottom,
                        win_top + rb
                    );
                }
            }
        }
    }

    #[test]
    fn non_hover_capsule_keeps_tight_padding_and_top_gap() {
        let (l, t, r, b) = window_region_bounds_px(
            IslandStyle::Capsule,
            Mode::Idle,
            false,
            PLAYER_WIDTH,
            104.0,
            CAPSULE_TOP_GAP,
            1.0,
        );
        let cx = ISLAND_WIN_WIDTH / 2.0;
        let expected_l = (cx - PLAYER_WIDTH / 2.0 - 4.0) as i32;
        let expected_r = (cx + PLAYER_WIDTH / 2.0 + 4.0).ceil() as i32;
        assert_eq!((l, t, r, b), (expected_l, 4, expected_r, 122));
    }

    #[test]
    fn line_hover_watch_px_unions_strip_and_open_island_region() {
        let win_left = 100;
        let win_top = 0;
        let cx = (ISLAND_WIN_WIDTH / 2.0) as i32;
        let half_edge = (PLAYER_WIDTH / 2.0 + 4.0) as i32;
        let region = window_region_bounds_px(
            IslandStyle::Capsule,
            Mode::Player,
            true,
            PLAYER_WIDTH,
            104.0,
            CAPSULE_TOP_GAP,
            1.0,
        );
        let box_px = line_hover_watch_px(IslandStyle::Capsule, win_left, win_top, region, 1.0);
        assert!(box_px.contains(win_left + cx, 0));
        assert!(box_px.contains(win_left + cx - half_edge + 2, 100));
        assert!(!box_px.contains(win_left + cx - half_edge - 3, 100));
        assert!(!box_px.contains(win_left + cx, 122));
    }

    #[test]
    fn mini_lyric_layout_fits_inside_window_even_with_split_bubble() {
        let lyric_right = mini_right_layout(None, false, false);
        assert_eq!(lyric_right.paused_center_offset, None);
        assert_eq!(lyric_right.right_reserve, MINI_RIGHT_PAD);
        assert_eq!(
            mini_max_text_width_for(lyric_right, MINI_LYRIC_MAX_WIDTH),
            504.0
        );
        let (rl, _, rr, _) = window_region_bounds_px(
            IslandStyle::Notch,
            Mode::Mini,
            false,
            MINI_LYRIC_MAX_WIDTH,
            36.0,
            0.0,
            1.0,
        );
        assert!(rl >= 0);
        assert!(rr <= ISLAND_WIN_WIDTH as i32);
        let (_, _, split_r, _) = split_bubble_bounds_px(
            SplitSide::Right,
            IslandStyle::Notch,
            MINI_LYRIC_MAX_WIDTH,
            0.0,
            true,
            1.0,
        );
        assert!(split_r <= ISLAND_WIN_WIDTH as i32);
        let (dl_l, _, dl_r, _) = split_bubble_bounds_px(
            SplitSide::Left,
            IslandStyle::Notch,
            MINI_LYRIC_MAX_WIDTH,
            0.0,
            false,
            1.0,
        );
        assert!(dl_l >= 0 && dl_r < (ISLAND_WIN_WIDTH / 2.0) as i32);
    }

    #[test]
    fn smart_stack_pages_filter_disabled_features() {
        let mut m = Model::default();
        assert_eq!(
            stack_pages(&m),
            vec![
                StackPage::Hub,
                StackPage::Pomodoro,
                StackPage::Timer,
                StackPage::Shelf,
                StackPage::HwMonitor
            ]
        );
        m.pomodoro_enabled = false;
        m.shelf_enabled = false;
        assert_eq!(
            stack_pages(&m),
            vec![StackPage::Hub, StackPage::Timer, StackPage::HwMonitor]
        );
        m.timer_enabled = false;
        m.hw_monitor_enabled = false;
        assert_eq!(stack_pages(&m), vec![StackPage::Hub]);
    }

    #[test]
    fn smooth_snaps_immediately_when_reduce_motion_enabled() {
        let mut s = Smooth {
            value: 100.0,
            target: 376.0,
            vel: 42.0,
        };
        assert!(!s.step_with_motion(0.016, IslandPhysics::Spring, true));
        assert_eq!(s.value, 376.0);
        assert_eq!(s.vel, 0.0);
    }

    #[test]
    fn spring_settles_the_same_at_30_and_60_fps() {
        let run = |dt: f32| {
            let mut s = Smooth::new(316.0);
            s.target = 396.0;
            let mut peak: f32 = s.value;
            let mut ms = 0.0;
            let mut frames = 0;
            while s.step_with(dt, IslandPhysics::Spring) {
                frames += 1;
                peak = peak.max(s.value);
                ms += dt * 1000.0;
                assert!(frames < 200, "pegas tidak selesai");
            }
            (ms, peak - 396.0, s.value)
        };
        let (ms60, over60, end60) = run(1.0 / 60.0);
        let (ms30, over30, end30) = run(1.0 / 30.0);
        assert_eq!(end60, 396.0);
        assert_eq!(end30, 396.0);
        assert!(
            (ms60 - ms30).abs() < 40.0,
            "durasi beda antar FPS: {ms60:.0} vs {ms30:.0} ms"
        );
        // Pegas tetap memberi sedikit pantulan alami, bukan henti mendadak.
        assert!((1.0..8.0).contains(&over60), "overshoot {over60}");
        assert!((1.0..8.0).contains(&over30), "overshoot {over30}");
        assert!(
            (ms60 - 400.0).abs() < 120.0,
            "durasi {ms60:.0} ms kurang pas"
        );
    }

    #[test]
    fn spring_retarget_mid_flight_stays_continuous() {
        let mut s = Smooth::new(316.0);
        s.target = 396.0;
        for _ in 0..5 {
            assert!(s.step_with(1.0 / 60.0, IslandPhysics::Spring));
        }
        let before = s.value;
        assert!(before > 316.0 && before < 396.0);
        s.target = 240.0;
        assert!(s.step_with(1.0 / 60.0, IslandPhysics::Spring));
        // Kecepatan dibawa, bukan di-reset: frame berikutnya belum langsung membalik.
        assert!(s.value > 240.0);
        let mut frames = 0;
        while s.step_with(1.0 / 60.0, IslandPhysics::Spring) {
            frames += 1;
            assert!(frames < 200);
        }
        assert_eq!(s.value, 240.0);
    }

    #[test]
    fn scene_crossfade_clears_old_layout_before_new_one_settles() {
        let mut incoming = Smooth::new(0.0);
        incoming.target = 1.0;
        let mut outgoing = Smooth::new(1.0);
        outgoing.target = 0.0;
        // 120 ms pada 60 fps: tata letak lama hampir hilang, yang baru sudah dominan.
        for _ in 0..7 {
            incoming.step_to_tau(1.0 / 60.0, SCENE_FADE_IN_SECS, 0.01);
            outgoing.step_to_tau(1.0 / 60.0, SCENE_FADE_OUT_SECS, 0.01);
        }
        assert!(
            outgoing.value < 0.1,
            "scene lama masih terlihat: {}",
            outgoing.value
        );
        assert!(
            incoming.value > 0.8,
            "scene baru terlalu pudar: {}",
            incoming.value
        );
        assert!(SCENE_FADE_OUT_SECS < SCENE_FADE_IN_SECS);
    }

    #[test]
    fn smart_call_mode_priority_and_split_bubble() {
        let mut m = Model {
            meeting_enabled: true,
            meeting: Some(crate::overlay::MeetingState {
                app: "Google Meet".into(),
            }),
            media: Some(NowPlaying {
                title: "Song".into(),
                artist: "Artist".into(),
                source: "Spotify".into(),
                playing: true,
                ..NowPlaying::default()
            }),
            ..Model::default()
        };
        assert_eq!(
            mode_with_hints(&m, UiHints::default(), WindowMode::Normal),
            Mode::Meeting
        );
        assert_eq!(
            mode_with_hints(
                &m,
                UiHints {
                    media_hover: true,
                    ..Default::default()
                },
                WindowMode::Normal
            ),
            Mode::Player
        );
        assert_eq!(
            split_secondary(&m, Mode::Player, WindowMode::Normal),
            Some(SplitSecondary::Meeting)
        );
        m.meeting_enabled = false;
        assert_eq!(
            mode_with_hints(&m, UiHints::default(), WindowMode::Normal),
            Mode::Mini
        );
    }

    #[test]
    fn backdrop_fades_out_into_collapsed_line() {
        assert_eq!(backdrop_alpha(COLLAPSED_LINE_HEIGHT), 0.0);
        assert_eq!(backdrop_alpha(10.0), 0.5);
        assert_eq!(backdrop_alpha(16.0), 1.0);
        assert_eq!(backdrop_alpha(28.0), 1.0);
    }

    #[test]
    fn island_fps_helpers_normalize_and_pace_cleanly() {
        assert_eq!(effective_island_fps(0), 60);
        assert_eq!(effective_island_fps(15), 30);
        assert_eq!(effective_island_fps(30), 30);
        assert_eq!(effective_island_fps(60), 60);
        assert_eq!(effective_island_fps(99), 60);

        assert_eq!(frame_interval_us(60), 16_666);
        assert_eq!(frame_interval_us(30), 33_333);

        assert_eq!(frame_interval_ms(60), 16);
        assert_eq!(frame_interval_ms(30), 33);
    }

    #[test]
    fn spring_physics_settles_and_split_hub_shelf_modes_work() {
        use WindowMode::Normal;

        let mut spring = Smooth::new(100.0);
        spring.target = 340.0;
        let mut frames = 0;
        while spring.step_with(1.0 / 60.0, IslandPhysics::Spring) {
            frames += 1;
            assert!(frames < 120, "spring tidak kunjung stabil");
        }
        assert_eq!(spring.value, 340.0);

        let mut m = Model::default();
        let hub_hints = UiHints {
            idle_hover: true,
            ..Default::default()
        };
        assert_eq!(
            mode_with_hints(&m, hub_hints, WindowMode::Normal),
            Mode::Hub
        );

        m.media = Some(NowPlaying::default());
        m.privacy.mic_apps = vec!["Discord".into()];
        assert_eq!(
            split_secondary(&m, Mode::Mini, Normal),
            Some(SplitSecondary::Privacy)
        );
        m.timer = Some(crate::overlay::IslandTimer {
            id: Some(7),
            label: "Fokus".into(),
            due: std::time::Instant::now(),
            paused_left: None,
            total: std::time::Duration::from_secs(300),
        });
        assert_eq!(
            split_secondary(&m, Mode::Mini, Normal),
            Some(SplitSecondary::Timer)
        );

        m.pomodoro.active = true;
        assert_eq!(
            split_secondary(&m, Mode::Mini, Normal),
            Some(SplitSecondary::Pomodoro)
        );
        m.media = None;
        assert_eq!(
            mode_with_hints(&m, UiHints::default(), WindowMode::Normal),
            Mode::Pomodoro
        );
        // Dual-slot ala Apple: Pomodoro utama + Timer/Stopwatch aktif muncul sebagai Split Bubble.
        assert_eq!(
            split_secondary(&m, Mode::Pomodoro, Normal),
            Some(SplitSecondary::Timer)
        );
        assert_eq!(
            split_secondary(&m, Mode::Stopwatch, Normal),
            Some(SplitSecondary::Pomodoro)
        );
        m.pomodoro.active = false;

        m.shelf_open = true;
        assert_eq!(
            mode_with_hints(&m, UiHints::default(), WindowMode::Normal),
            Mode::Shelf
        );

        m.enabled = false;
        assert_eq!(
            mode_with_hints(&m, UiHints::default(), WindowMode::Normal),
            Mode::None
        );
    }

    #[test]
    fn alarm_mode_and_smooth_lyric_shrink_without_overshoot() {
        let mut m = Model {
            media: Some(NowPlaying::default()),
            alarm_ringing: Some(crate::overlay::AlarmRinging {
                id: crate::alarm::RingSessionId(1),
                title: "Alarm 07.00".into(),
                body: "Alarm jam 07.00 berbunyi!".into(),
                en: false,
                attempt: 1,
                total: 5,
            }),
            ..Model::default()
        };
        assert_eq!(
            mode_with_hints(&m, UiHints::default(), WindowMode::Fullscreen),
            Mode::Alarm
        );
        m.fullscreen_line = true;
        assert_eq!(
            mode_with_hints(&m, UiHints::default(), WindowMode::Fullscreen),
            Mode::Alarm
        );
        m.active = true;
        m.assistant.state = AssistantState::Thinking;
        assert_eq!(
            mode_with_hints(&m, UiHints::default(), WindowMode::Fullscreen),
            Mode::Alarm
        );
        m.active = false;
        m.assistant.state = AssistantState::Idle;
        m.visibility = IslandVisibility::HideOnApp;
        assert_eq!(
            mode_with_hints(&m, UiHints::default(), WindowMode::Fullscreen),
            Mode::Alarm
        );

        // Lebar dari lirik panjang ke pendek mengecil mulus tanpa overshoot (< target).
        let mut w = Smooth::new(540.0);
        w.target = 200.0;
        let mut frames = 0;
        while w.step_critically_damped(1.0 / 60.0, MINI_LYRIC_WIDTH_OMEGA, 0.25, 0.6) {
            frames += 1;
            assert!(w.value >= 200.0, "overshoot ke {}", w.value);
            assert!(frames < 120, "animasi lebar lirik tidak selesai");
        }
        assert_eq!(w.value, 200.0);

        // Saat target berubah di tengah penyusutan (mis. seek ke baris sedang), tetap tidak overshoot.
        let mut retarget = Smooth::new(540.0);
        retarget.target = 200.0;
        for _ in 0..6 {
            assert!(retarget.step_critically_damped(1.0 / 60.0, MINI_LYRIC_WIDTH_OMEGA, 0.25, 0.6));
        }
        retarget.target = 420.0;
        let mut r_frames = 0;
        while retarget.step_critically_damped(1.0 / 60.0, MINI_LYRIC_WIDTH_OMEGA, 0.25, 0.6) {
            r_frames += 1;
            assert!(
                retarget.value >= 420.0,
                "overshoot retarget ke {}",
                retarget.value
            );
            assert!(r_frames < 120, "animasi retarget tidak selesai");
        }
        assert_eq!(retarget.value, 420.0);

        assert_eq!(lyric_curve(0.0), 0.0);
        assert_eq!(lyric_curve(1.0), 1.0);
        assert!(lyric_curve(0.5) > 0.5 && lyric_curve(0.5) < 0.8);
    }

    #[test]
    fn active_lyrics_stay_visible_over_collapse_on_maximize_and_fullscreen() {
        let lyrics = Some(crate::lyrics::SyncedLyrics {
            key: "artist|song|180".into(),
            lines: std::sync::Arc::new(vec![crate::lyrics::LyricLine {
                time_ms: 0,
                text: "Baris lirik pertama".into(),
            }]),
        });
        let mut m = Model {
            visibility: IslandVisibility::CollapseOnMaximize,
            media: Some(NowPlaying {
                source: "Spotify".into(),
                ..NowPlaying::default()
            }),
            lyrics: lyrics.clone(),
            ..Model::default()
        };
        m.pomodoro.active = true;
        use WindowMode::{Fullscreen, Maximized};
        for window in [Maximized, Fullscreen] {
            let mode = mode_with_hints(&m, UiHints::default(), window);
            assert_eq!(mode, Mode::Mini);
            assert_eq!(split_secondary(&m, mode, window), None);
        }
        // Lirik aktif tetap tampil di Mini/Player meski CollapseOnMaximize atau Fullscreen.
        assert_eq!(
            mode_with_hints(
                &m,
                UiHints {
                    media_hover: true,
                    ..UiHints::default()
                },
                Fullscreen
            ),
            Mode::Player
        );

        // Sama halnya pada mode Always di Fullscreen.
        m.visibility = IslandVisibility::Always;
        let mode = mode_with_hints(&m, UiHints::default(), Fullscreen);
        assert_eq!(mode, Mode::Mini);
        assert_eq!(split_secondary(&m, mode, Fullscreen), None);
        let mode = mode_with_hints(&m, UiHints::default(), Maximized);
        assert_eq!(
            split_secondary(&m, mode, Maximized),
            Some(SplitSecondary::Pomodoro)
        );

        // Bila lirik disembunyikan dari player, kembali mengecil jadi garis / tersembunyi.
        m.visibility = IslandVisibility::CollapseOnMaximize;
        assert_eq!(
            mode_with_hints(
                &m,
                UiHints {
                    lyrics_hidden: true,
                    ..UiHints::default()
                },
                Fullscreen
            ),
            Mode::CollapsedLine
        );

        // Sumber YouTube tidak menampilkan lirik di pulau -> tetap ringkas jadi garis.
        m.media = Some(NowPlaying {
            source: "YouTube".into(),
            ..NowPlaying::default()
        });
        assert_eq!(
            mode_with_hints(&m, UiHints::default(), Fullscreen),
            Mode::CollapsedLine
        );

        // HideOnApp tetap menghormati setelan sembunyi saat buka app.
        m.media = Some(NowPlaying {
            source: "Spotify".into(),
            ..NowPlaying::default()
        });
        m.lyrics = lyrics;
        m.visibility = IslandVisibility::HideOnApp;
        assert_eq!(
            mode_with_hints(&m, UiHints::default(), Fullscreen),
            Mode::None
        );
    }
}
