//! Perhitungan tata letak, kurva pembesaran, dan fisika pegas Mac Dock (lintas platform).

#![cfg_attr(not(windows), allow(dead_code))]

use std::f32::consts::PI;

use crate::settings::DockSize;

/// Tinggi area kanvas jendela ikon dalam DIP (cukup untuk ukuran Extra + pantulan + tooltip).
pub const ICONS_CANVAS_H_DIP: f32 = 220.0;
/// Tinggi area kanvas jendela blur latar dalam DIP (tetap, dipotong per-frame lewat HRGN).
pub const BACKDROP_CANVAS_H_DIP: f32 = 128.0;
/// Jarak kapsul Dock dari tepi bawah layar saat tampil penuh.
pub const DOCK_BOTTOM_MARGIN_DIP: f32 = 10.0;
/// Tinggi zona deteksi kursor di tepi bawah layar untuk memunculkan Dock auto-hide.
pub const AUTO_HIDE_TRIGGER_DIP: f32 = 4.0;
/// Durasi animasi pantulan ikon saat membuka aplikasi (detik).
pub const BOUNCE_DURATION_SECS: f32 = 1.45;

/// Transisi pegas teredam kritis (*critically damped spring*) agar gerak pembesaran & slide
/// terasa mulus tanpa osilasi berlebihan.
#[derive(Debug, Clone, Copy, Default)]
pub struct DockSmooth {
    pub value: f32,
    pub vel: f32,
}

impl DockSmooth {
    pub fn new(value: f32) -> Self {
        Self { value, vel: 0.0 }
    }

    pub fn step(&mut self, target: f32, omega: f32, dt: f32) {
        let dt = dt.clamp(0.0, 0.05);
        if dt <= 0.0 || omega <= 0.0 {
            return;
        }
        let f = 1.0 + omega * dt;
        let d = self.value - target;
        let nv = (self.vel - omega * omega * dt * d) / (f * f);
        self.vel = nv;
        self.value = target + (d + dt * nv) / (1.0 + omega * dt);
        if self.is_settled(target, 0.001) {
            self.value = target;
            self.vel = 0.0;
        }
    }

    pub fn is_settled(&self, target: f32, eps: f32) -> bool {
        (self.value - target).abs() <= eps && self.vel.abs() <= eps * 10.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DockMetrics {
    pub base_icon: f32,
    pub pad_x: f32,
    pub pad_top: f32,
    pub pad_bottom: f32,
    pub icon_gap: f32,
    pub divider_gap: f32,
}

impl DockMetrics {
    pub fn for_base(base_icon: f32) -> Self {
        let b = base_icon.max(24.0);
        Self {
            base_icon: b,
            pad_x: (b * 0.26).clamp(10.0, 16.0),
            pad_top: (b * 0.14).clamp(6.0, 10.0),
            pad_bottom: (b * 0.21).clamp(9.0, 13.0),
            icon_gap: (b * 0.16).clamp(6.0, 11.0),
            divider_gap: (b * 0.30).clamp(12.0, 20.0),
        }
    }
}

/// Ukuran dasar ikon Dock dalam DIP berdasarkan preset (`auto`, `small`, `large`, `extra`)
/// serta lebar monitor agar semua ikon tetap muat rapi di layar.
pub fn base_icon_dip(
    size: DockSize,
    screen_w: f32,
    _screen_h: f32,
    item_count: usize,
    divider_count: usize,
) -> f32 {
    let preferred = match size {
        DockSize::Auto => 48.0,
        DockSize::Small => 40.0,
        DockSize::Large => 56.0,
        DockSize::Extra => 66.0,
    };
    if item_count == 0 || screen_w <= 0.0 {
        return preferred;
    }
    let max_bar_w = (screen_w * 0.88).max(200.0);
    let n = item_count as f32;
    let d = divider_count as f32;
    let factor = 0.52 + n * 1.16 - 0.16 + d * 0.30;
    let max_fit = (max_bar_w / factor.max(1.0)).clamp(24.0, 72.0);
    preferred.min(max_fit)
}

/// Skala pembesaran maksimum saat kursor tepat di atas ikon.
pub fn max_magnification_scale(size: DockSize, enabled: bool) -> f32 {
    if !enabled {
        return 1.0;
    }
    match size {
        DockSize::Auto | DockSize::Small => 1.42,
        DockSize::Large => 1.34,
        DockSize::Extra => 1.24,
    }
}

/// Kurva bel kosinus halus ala macOS untuk pembesaran ikon berdasarkan jarak horizontal kursor.
pub fn magnification_curve(dist_x: f32, base_icon: f32, max_scale: f32) -> f32 {
    if max_scale <= 1.01 || base_icon <= 0.0 {
        return 1.0;
    }
    let radius = base_icon * 2.5;
    let d = dist_x.abs();
    if d >= radius {
        return 1.0;
    }
    let bell = 0.5 * (1.0 + (PI * (d / radius)).cos());
    1.0 + (max_scale - 1.0) * bell
}

/// Posisi dan dimensi satu slot ikon dalam koordinat kanvas ikon (`0..canvas_w`, `0..canvas_h`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DockSlotLayout {
    /// Pusat horizontal ikon (DIP).
    pub cx: f32,
    /// Ukuran sisi ikon hasil pembesaran (`base_icon * scale`, DIP).
    pub size: f32,
    /// Koordinat Y sisi bawah ikon (tumbuh ke atas saat membesar).
    pub bottom_y: f32,
    pub scale: f32,
}

/// Kotak kapsul kaca Dock dalam koordinat kanvas ikon (DIP).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DockCapsuleRect {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub radius: f32,
}

impl DockCapsuleRect {
    pub fn height(self) -> f32 {
        (self.bottom - self.top).max(0.0)
    }
}

/// Tata letak lengkap satu frame Dock (slot ikon, garis pemisah vertikal, dan kapsul latar).
#[derive(Debug, Clone, PartialEq)]
pub struct DockLayout {
    pub slots: Vec<DockSlotLayout>,
    pub dividers_x: Vec<f32>,
    pub capsule: DockCapsuleRect,
}

/// Menghitung tata letak terpusat Dock pada kanvas dengan skala per-ikon, garis pemisah, dan
/// progres slide auto-hide (`0.0` tersembunyi di bawah layar .. `1.0` tampil penuh).
pub fn compute_dock_layout(
    canvas_w: f32,
    canvas_h: f32,
    base_icon: f32,
    scales: &[f32],
    divider_before_indices: &[usize],
    slide_progress: f32,
) -> DockLayout {
    let m = DockMetrics::for_base(base_icon);
    let slide = slide_progress.clamp(0.0, 1.0);
    let capsule_h = m.pad_top + m.base_icon + m.pad_bottom;
    let hidden_offset = (capsule_h + DOCK_BOTTOM_MARGIN_DIP + 16.0) * (1.0 - slide);
    let capsule_bottom = canvas_h - DOCK_BOTTOM_MARGIN_DIP + hidden_offset;
    let capsule_top = capsule_bottom - capsule_h;
    let icon_bottom_y = capsule_bottom - m.pad_bottom;

    if scales.is_empty() {
        let w = m.pad_x * 2.0 + m.base_icon;
        let left = (canvas_w - w) * 0.5;
        return DockLayout {
            slots: Vec::new(),
            dividers_x: Vec::new(),
            capsule: DockCapsuleRect {
                left,
                top: capsule_top,
                right: left + w,
                bottom: capsule_bottom,
                radius: (capsule_h * 0.38).clamp(16.0, 26.0),
            },
        };
    }

    let mut content_w = 0.0_f32;
    let mut div_count = 0usize;
    for (i, &s) in scales.iter().enumerate() {
        let scale = s.clamp(1.0, 2.0);
        if i > 0 {
            content_w += m.icon_gap;
            if divider_before_indices.contains(&i) {
                content_w += m.divider_gap;
                div_count += 1;
            }
        }
        content_w += m.base_icon * scale;
    }

    let total_w = m.pad_x * 2.0 + content_w;
    // Fit even the enlarged frame within the monitor, including all gaps.
    let fit = (canvas_w.max(1.0) / total_w).min(1.0);
    let total_w = total_w * fit;
    let left = (canvas_w - total_w) * 0.5;
    let right = left + total_w;
    let mut x = left + m.pad_x * fit;

    let mut slots = Vec::with_capacity(scales.len());
    let mut dividers_x = Vec::with_capacity(div_count);

    for (i, &s) in scales.iter().enumerate() {
        let scale = s.clamp(1.0, 2.0);
        if i > 0 {
            if divider_before_indices.contains(&i) {
                let gap = (m.icon_gap + m.divider_gap) * fit;
                dividers_x.push(x + gap * 0.5);
                x += gap;
            } else {
                x += m.icon_gap * fit;
            }
        }
        let size = m.base_icon * scale * fit;
        slots.push(DockSlotLayout {
            cx: x + size * 0.5,
            size,
            bottom_y: icon_bottom_y,
            scale,
        });
        x += size;
    }

    DockLayout {
        slots,
        dividers_x,
        capsule: DockCapsuleRect {
            left,
            top: capsule_top,
            right,
            bottom: capsule_bottom,
            radius: (capsule_h * 0.38).clamp(16.0, 26.0),
        },
    }
}

/// Menghitung posisi pusat horizontal statis (`scale = 1.0`) agar kurva pembesaran tidak
/// berosilasi mengikuti pergeseran kapsul antar-frame.
pub fn compute_rest_centers(
    canvas_w: f32,
    base_icon: f32,
    item_count: usize,
    divider_before_indices: &[usize],
) -> Vec<f32> {
    if item_count == 0 {
        return Vec::new();
    }
    let m = DockMetrics::for_base(base_icon);
    let div_count = (1..item_count)
        .filter(|i| divider_before_indices.contains(i))
        .count();
    let content_w = item_count as f32 * m.base_icon
        + item_count.saturating_sub(1) as f32 * m.icon_gap
        + div_count as f32 * m.divider_gap;
    let total_w = m.pad_x * 2.0 + content_w;
    let mut x = (canvas_w - total_w) * 0.5 + m.pad_x;
    let mut centers = Vec::with_capacity(item_count);
    for i in 0..item_count {
        if i > 0 {
            x += m.icon_gap;
            if divider_before_indices.contains(&i) {
                x += m.divider_gap;
            }
        }
        centers.push(x + m.base_icon * 0.5);
        x += m.base_icon;
    }
    centers
}

/// Offset lompatan ke atas (DIP positif) saat aplikasi diluncurkan dari Dock (3 pantulan teredam).
pub fn bounce_offset_dip(elapsed_secs: f32) -> f32 {
    if elapsed_secs <= 0.0 || elapsed_secs >= BOUNCE_DURATION_SECS {
        return 0.0;
    }
    let hops: [(f32, f32, f32); 3] = [
        (0.00, 0.58, 22.0),
        (0.58, 1.05, 12.0),
        (1.05, BOUNCE_DURATION_SECS, 5.5),
    ];
    for (start, end, amp) in hops {
        if elapsed_secs >= start && elapsed_secs < end {
            let u = (elapsed_secs - start) / (end - start);
            return amp * 4.0 * u * (1.0 - u);
        }
    }
    0.0
}

/// Menentukan indeks slot ikon yang berada di bawah koordinat kursor `(x, y)` (DIP kanvas).
pub fn hit_test_slot(layout: &DockLayout, x: f32, y: f32) -> Option<usize> {
    let mut best: Option<(usize, f32)> = None;
    for (i, slot) in layout.slots.iter().enumerate() {
        let half = slot.size * 0.5 + 3.0;
        let top = slot.bottom_y - slot.size - 4.0;
        let bottom = layout.capsule.bottom;
        if x >= slot.cx - half && x <= slot.cx + half && y >= top && y <= bottom {
            let dist = (x - slot.cx).abs();
            if best.map_or(true, |(_, bd)| dist < bd) {
                best = Some((i, dist));
            }
        }
    }
    best.map(|(i, _)| i)
}

/// Benar bila kursor berada di dalam kapsul kaca atau di atas ikon yang membesar.
pub fn point_in_dock(layout: &DockLayout, x: f32, y: f32) -> bool {
    let c = layout.capsule;
    let in_capsule =
        x >= c.left - 8.0 && x <= c.right + 8.0 && y >= c.top - 8.0 && y <= c.bottom + 8.0;
    in_capsule || hit_test_slot(layout, x, y).is_some()
}

#[cfg(test)]
mod tests {
    #[test]
    fn crowded_magnified_icons_fit_without_overlapping() {
        let layout = super::compute_dock_layout(640.0, 200.0, 48.0, &[1.38; 40], &[2, 32], 1.0);
        assert!(layout.capsule.left >= -0.001);
        assert!(layout.capsule.right <= 640.001);
        for pair in layout.slots.windows(2) {
            assert!(pair[0].cx + pair[0].size / 2.0 <= pair[1].cx - pair[1].size / 2.0);
        }
    }

    use super::*;

    #[test]
    fn size_presets_respect_ordering_and_screen_width() {
        let s = base_icon_dip(DockSize::Small, 1920.0, 1080.0, 10, 2);
        let a = base_icon_dip(DockSize::Auto, 1920.0, 1080.0, 10, 2);
        let l = base_icon_dip(DockSize::Large, 1920.0, 1080.0, 10, 2);
        let e = base_icon_dip(DockSize::Extra, 1920.0, 1080.0, 10, 2);
        assert!(s < a && a < l && l < e);

        // Banyak ikon pada layar sempit harus mengecil agar tidak keluar monitor.
        let crowded = base_icon_dip(DockSize::Extra, 1280.0, 720.0, 35, 2);
        assert!(crowded < e);
        assert!(crowded >= 24.0);
    }

    #[test]
    fn magnification_curve_is_symmetric_and_bounded() {
        let max_s = max_magnification_scale(DockSize::Auto, true);
        let peak = magnification_curve(0.0, 48.0, max_s);
        assert!((peak - max_s).abs() < 1e-4);

        let left = magnification_curve(-40.0, 48.0, max_s);
        let right = magnification_curve(40.0, 48.0, max_s);
        assert!((left - right).abs() < 1e-5);
        assert!(left > 1.0 && left < peak);

        let far = magnification_curve(200.0, 48.0, max_s);
        assert!((far - 1.0).abs() < 1e-5);

        assert_eq!(max_magnification_scale(DockSize::Large, false), 1.0);
    }

    #[test]
    fn layout_centers_without_overlap_and_places_dividers() {
        let scales = [1.0, 1.3, 1.48, 1.2, 1.0, 1.0];
        let layout = compute_dock_layout(1920.0, ICONS_CANVAS_H_DIP, 48.0, &scales, &[3, 4], 1.0);
        assert_eq!(layout.slots.len(), 6);
        assert_eq!(layout.dividers_x.len(), 2);
        let mid = (layout.capsule.left + layout.capsule.right) * 0.5;
        assert!((mid - 960.0).abs() < 1e-3);

        for w in layout.slots.windows(2) {
            let gap = (w[1].cx - w[1].size * 0.5) - (w[0].cx + w[0].size * 0.5);
            assert!(gap > 5.0);
        }
        assert!(layout.dividers_x[0] > layout.slots[2].cx);
        assert!(layout.dividers_x[0] < layout.slots[3].cx);
        assert!(layout.dividers_x[1] > layout.slots[3].cx);
        assert!(layout.dividers_x[1] < layout.slots[4].cx);
        assert!(
            hit_test_slot(&layout, layout.slots[2].cx, layout.slots[2].bottom_y - 10.0) == Some(2)
        );
    }

    #[test]
    fn bounce_peaks_and_settles_at_zero() {
        assert_eq!(bounce_offset_dip(0.0), 0.0);
        assert!(bounce_offset_dip(0.29) > 20.0);
        assert!(bounce_offset_dip(0.81) < bounce_offset_dip(0.29));
        assert_eq!(bounce_offset_dip(BOUNCE_DURATION_SECS + 0.1), 0.0);
    }

    #[test]
    fn rest_centers_match_unscaled_layout_and_pill_radius() {
        let scales = [1.0; 6];
        let dividers = [4usize];
        let layout = compute_dock_layout(1920.0, ICONS_CANVAS_H_DIP, 48.0, &scales, &dividers, 1.0);
        let rest = compute_rest_centers(1920.0, 48.0, 6, &dividers);
        assert_eq!(rest.len(), layout.slots.len());
        for (r, slot) in rest.iter().zip(layout.slots.iter()) {
            assert!((r - slot.cx).abs() < 1e-3);
        }
        assert!(layout.capsule.radius >= 18.0);
    }
}
