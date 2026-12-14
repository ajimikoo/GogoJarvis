//! Maskot Gogo (Gogo-Sprout) di Dynamic Island: pose, transisi halus antar-mode, level suara, dan
//! kebiasaan kecil yang membuatnya terasa hidup (kedip acak, disentuh, ngantuk).
//!
//! Tidak bergantung Windows supaya bisa dites di semua platform. `island_view` hanya
//! memanggil [`Animator::update`] lalu menggambar [`Pose`] yang dikembalikan.
//!
//! Hemat CPU: saat siaga tidak ada frame sama sekali kecuali satu kedipan (~150 ms) tiap
//! beberapa detik. Frame rutin hanya selama transisi, saat disentuh, atau selama
//! mendengar/bicara (mengikuti level suara asli, dibatasi setelan fps).
#![cfg_attr(not(windows), allow(dead_code))]

use std::f32::consts::{PI, TAU};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

/// Koordinat master optik (viewBox 10 10 180 180): pusat visual bodi & tunas daun.
pub const CENTER: (f32, f32) = (100.0, 102.0);
/// Sisi efektif kanvas master agar bodi & daun mengisi proporsi pulau dengan bersih.
pub const CANVAS: f32 = 166.0;

pub const COBALT: u32 = 0x6366f1;
pub const COBALT_DEEP: u32 = 0x4f46e5;
pub const COBALT_LIGHT: u32 = 0x818cf8;
pub const EYE_TOP: u32 = 0xeef2ff;
pub const EYE_MID: u32 = 0x818cf8;
pub const EYE_BOT: u32 = 0x4f46e5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Eyes {
    Open,
    Happy,
    Wink,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mouth {
    Smile,
    Grin,
    Flat,
    /// Mulut membulat saat mendengar (tinggi mengikuti `open`).
    O,
    /// Mulut bicara (tinggi mengikuti `open`).
    Talk,
}

/// Semua yang dibutuhkan untuk menggambar satu frame maskot (satuan master optik).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pose {
    /// Amplitudo ayunan daun kembar di puncak kepala (derajat).
    pub amp: f32,
    /// Fase ayunan daun (radian).
    pub ph: f32,
    /// Geser mata/mulut (lirikan).
    pub ex: f32,
    pub ey: f32,
    /// 0..1 bukaan mulut untuk `O`/`Talk`.
    pub open: f32,
    /// Kemiringan bodi (derajat).
    pub tilt: f32,
    /// Loncatan ke atas.
    pub hop: f32,
    /// 0 = mata terbuka penuh, 1 = tertutup.
    pub blink: f32,
    pub eyes: Eyes,
    pub mouth: Mouth,
    /// Bentuk lama yang sedang memudar (crossfade), dengan `mix` 0..1 menuju bentuk baru.
    pub eyes_from: Option<Eyes>,
    pub mouth_from: Option<Mouth>,
    pub mix: f32,
    /// Pipi merona (dibilang makasih), 0..1.
    pub blush: f32,
    /// Keringat kecil (gagal), 0..1.
    pub sweat: f32,
    /// "zz" saat tidur, 0..1.
    pub zzz: f32,
}

impl Pose {
    const fn base(amp: f32, ph: f32, ex: f32, ey: f32, eyes: Eyes, mouth: Mouth) -> Self {
        Self {
            amp,
            ph,
            ex,
            ey,
            open: 0.0,
            tilt: 0.0,
            hop: 0.0,
            blink: 0.0,
            eyes,
            mouth,
            eyes_from: None,
            mouth_from: None,
            mix: 1.0,
            blush: 0.0,
            sweat: 0.0,
            zzz: 0.0,
        }
    }
}

/// Suasana maskot; tiap mode pulau memilih satu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mood {
    Idle,
    /// Siaga larut malam: mata sayu.
    Late,
    /// Lama tidak dipakai: tidur.
    Sleep,
    /// Sapa: loncat kecil + kedip sebelah, lalu lanjut ke suasana berikutnya.
    Greet,
    Listen,
    Think,
    Speak,
    /// Bicara setelah dibilang makasih: mata melengkung, pipi merona.
    Thanks,
    /// Bicara saat gagal/minta maaf: keringat kecil, mata turun.
    Oops,
}

impl Mood {
    fn live(self) -> bool {
        matches!(self, Self::Listen | Self::Speak | Self::Thanks | Self::Oops)
    }

    fn listening(self) -> bool {
        self == Self::Listen
    }
}

pub fn preset(m: Mood) -> Pose {
    let mut p = match m {
        Mood::Idle => Pose::base(1.5, 0.0, 0.0, 0.0, Eyes::Open, Mouth::Smile),
        Mood::Late => Pose {
            blink: 0.5,
            ..Pose::base(1.5, 0.0, 0.0, 2.0, Eyes::Open, Mouth::Flat)
        },
        Mood::Sleep => Pose {
            blink: 0.92,
            tilt: -5.0,
            zzz: 1.0,
            ..Pose::base(1.0, 0.0, 0.0, 4.0, Eyes::Open, Mouth::Flat)
        },
        Mood::Greet => Pose {
            tilt: 4.0,
            ..Pose::base(9.0, 1.2, 2.0, 0.0, Eyes::Wink, Mouth::Grin)
        },
        Mood::Listen => Pose {
            open: 0.4,
            ..Pose::base(11.0, 0.0, 1.0, -2.0, Eyes::Open, Mouth::O)
        },
        Mood::Think => Pose {
            tilt: -4.0,
            ..Pose::base(6.0, -PI * 0.5, 5.0, -5.0, Eyes::Open, Mouth::Flat)
        },
        Mood::Speak => Pose {
            open: 0.5,
            ..Pose::base(6.0, 0.0, 0.0, 0.0, Eyes::Happy, Mouth::Talk)
        },
        Mood::Thanks => Pose {
            open: 0.5,
            tilt: -3.0,
            blush: 1.0,
            ..Pose::base(6.0, 0.0, 0.0, 0.0, Eyes::Happy, Mouth::Talk)
        },
        Mood::Oops => Pose {
            open: 0.3,
            tilt: -2.0,
            blink: 0.15,
            sweat: 1.0,
            ..Pose::base(4.0, 0.0, -2.0, 5.0, Eyes::Open, Mouth::Talk)
        },
    };
    p.mix = 1.0;
    p
}

/// Kurva pelan di awal dan akhir (sama dengan pratinjau).
pub fn ease(k: f32) -> f32 {
    let k = k.clamp(0.0, 1.0);
    if k < 0.5 {
        4.0 * k * k * k
    } else {
        1.0 - (-2.0 * k + 2.0).powi(3) / 2.0
    }
}

/// Fase tujuan yang ditempuh lewat jalur terpendek (supaya gelombang tidak berputar).
pub fn nearest_phase(from: f32, to: f32) -> f32 {
    to + TAU * ((from - to) / TAU).round()
}

fn lerp(a: f32, b: f32, e: f32) -> f32 {
    a + (b - a) * e
}

/// Campuran pose `from` → `to` pada `e` (0..1). Bentuk mata/mulut di-crossfade.
pub fn blend(from: &Pose, to: &Pose, e: f32) -> Pose {
    let e = e.clamp(0.0, 1.0);
    let done = e >= 1.0;
    // Kalau `from` sendiri masih di tengah crossfade, pakai bentuk yang paling terlihat.
    let shown_eyes = match from.eyes_from {
        Some(old) if from.mix < 0.5 => old,
        _ => from.eyes,
    };
    let shown_mouth = match from.mouth_from {
        Some(old) if from.mix < 0.5 => old,
        _ => from.mouth,
    };
    Pose {
        amp: lerp(from.amp, to.amp, e),
        ph: lerp(from.ph, to.ph, e),
        ex: lerp(from.ex, to.ex, e),
        ey: lerp(from.ey, to.ey, e),
        open: lerp(from.open, to.open, e),
        tilt: lerp(from.tilt, to.tilt, e),
        hop: lerp(from.hop, to.hop, e),
        blink: lerp(from.blink, to.blink, e),
        eyes: to.eyes,
        mouth: to.mouth,
        eyes_from: (!done && shown_eyes != to.eyes).then_some(shown_eyes),
        mouth_from: (!done && shown_mouth != to.mouth).then_some(shown_mouth),
        mix: if done { 1.0 } else { e },
        blush: lerp(from.blush, to.blush, e),
        sweat: lerp(from.sweat, to.sweat, e),
        zzz: lerp(from.zzz, to.zzz, e),
    }
}

// ------------------------------------------------------------------ level suara

/// Level mikrofon terakhir (0..1, bit f32), diisi telinga setiap potongan audio.
static MIC_LEVEL: AtomicU32 = AtomicU32::new(0);
/// Level suara Jarvis yang sedang diputar (0..1, bit f32).
static SPEAKER_LEVEL: AtomicU32 = AtomicU32::new(0);

pub fn set_mic_level(v: f32) {
    MIC_LEVEL.store(v.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
}

pub fn set_speaker_level(v: f32) {
    SPEAKER_LEVEL.store(v.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
}

pub fn mic_level() -> f32 {
    f32::from_bits(MIC_LEVEL.load(Ordering::Relaxed))
}

pub fn speaker_level() -> f32 {
    f32::from_bits(SPEAKER_LEVEL.load(Ordering::Relaxed))
}

/// RMS potongan audio di sekitar posisi putar, diskalakan ke 0..1 untuk maskot.
pub fn rms_level(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return 0.0;
    }
    let sum: f32 = samples.iter().map(|s| s * s).sum();
    ((sum / samples.len() as f32).sqrt() * 4.0).min(1.0)
}

/// Menghaluskan level: naik cepat (~45 ms), turun pelan (~160 ms); dinormalisasi ke
/// puncak suara pengguna sendiri dan diberi noise gate supaya tidak gemetar.
#[derive(Debug, Clone, Copy)]
pub struct Follower {
    value: f32,
    peak: f32,
    last: Option<Instant>,
}

impl Default for Follower {
    fn default() -> Self {
        Self {
            value: 0.0,
            peak: 0.12,
            last: None,
        }
    }
}

impl Follower {
    pub fn step(&mut self, raw: f32, now: Instant) -> f32 {
        let dt = self
            .last
            .map_or(0.016, |t| now.duration_since(t).as_secs_f32().min(0.1));
        self.last = Some(now);
        // Puncak turun pelan (~4 dtk) supaya suara pelan tetap terlihat bergerak.
        self.peak = (self.peak * (-dt / 4.0).exp()).max(raw).max(0.05);
        let norm = (raw / self.peak).min(1.0);
        let gated = if norm < 0.08 { 0.0 } else { norm };
        let tau = if gated > self.value { 0.045 } else { 0.16 };
        self.value += (gated - self.value) * (1.0 - (-dt / tau).exp());
        self.value
    }
}

// ------------------------------------------------------------------ animator

/// Masukan per frame dari pulau.
#[derive(Debug, Clone, Copy)]
pub struct Inputs {
    /// Lirikan dari kursor (satuan master), hanya dipakai saat siaga.
    pub gaze: (f32, f32),
    /// Level mentah mikrofon/speaker sesuai suasana.
    pub level: f32,
    /// Setelan "Maskot ekspresif".
    pub expressive: bool,
    /// Setelan "Kehalusan animasi" (15/30/60).
    pub fps: u32,
}

pub struct Animator {
    pose: Pose,
    from: Pose,
    to: Pose,
    mood: Mood,
    then: Option<Mood>,
    t0: Instant,
    dur: f32,
    follower: Follower,
    live_since: Option<Instant>,
    live_ph: f32,
    blink_at: Instant,
    blink_t0: Option<Instant>,
    poke_t0: Option<Instant>,
    poke_base: Option<Pose>,
    rng: u64,
}

const GREET_SECS: f32 = 0.56;
const TWEEN_SECS: f32 = 0.42;
const BLINK_SECS: f32 = 0.15;
const POKE_SECS: f32 = 0.7;

impl Animator {
    pub fn new(now: Instant) -> Self {
        let p = preset(Mood::Idle);
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(7, |d| d.as_nanos() as u64)
            | 1;
        let mut a = Self {
            pose: p,
            from: p,
            to: p,
            mood: Mood::Idle,
            then: None,
            t0: now,
            dur: 0.0,
            follower: Follower::default(),
            live_since: None,
            live_ph: 0.0,
            blink_at: now,
            blink_t0: None,
            poke_t0: None,
            poke_base: None,
            rng: seed,
        };
        a.schedule_blink(now);
        a
    }

    pub fn mood(&self) -> Mood {
        self.mood
    }

    /// Suasana yang dituju, termasuk yang menunggu setelah Sapa.
    pub fn target_mood(&self) -> Mood {
        self.then.unwrap_or(self.mood)
    }

    fn rand(&mut self) -> f32 {
        // xorshift: cukup untuk jeda kedip yang tidak bisa ditebak.
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 40) as f32 / (1u64 << 24) as f32
    }

    fn schedule_blink(&mut self, now: Instant) {
        let secs = 2.5 + 5.0 * self.rand();
        self.blink_at = now + Duration::from_secs_f32(secs);
    }

    /// Pindah suasana dengan transisi (tidak memulai ulang suasana yang sama).
    pub fn set_mood(&mut self, mood: Mood, now: Instant) {
        if self.mood == Mood::Greet && self.tweening(now) {
            // Sapa sedang berjalan: biarkan selesai, lalu lanjut ke suasana baru.
            self.then = Some(mood);
            return;
        }
        self.then = None;
        if mood == self.mood {
            return;
        }
        self.start(mood, now);
    }

    /// Sapa lalu masuk ke `next`.
    pub fn greet_then(&mut self, next: Mood, now: Instant) {
        self.then = Some(next);
        self.start(Mood::Greet, now);
    }

    fn start(&mut self, mood: Mood, now: Instant) {
        self.mood = mood;
        self.from = self.pose;
        let mut to = preset(mood);
        to.ph = nearest_phase(self.pose.ph, to.ph);
        self.to = to;
        self.t0 = now;
        self.dur = if mood == Mood::Greet {
            GREET_SECS
        } else {
            TWEEN_SECS
        };
        self.live_since = None;
        self.poke_t0 = None;
        self.poke_base = None;
        self.blink_t0 = None;
        if !mood.live() {
            self.follower = Follower::default();
        }
    }

    fn tweening(&self, now: Instant) -> bool {
        now.duration_since(self.t0).as_secs_f32() < self.dur
    }

    /// Disentuh (klik pulau saat siaga): goyang senang sebentar.
    pub fn poke(&mut self, now: Instant) {
        if matches!(self.mood, Mood::Sleep) {
            self.set_mood(Mood::Idle, now);
            return;
        }
        if self.tweening(now) || self.poke_t0.is_some() {
            return;
        }
        self.poke_t0 = Some(now);
        self.poke_base = Some(self.pose);
    }

    /// Hitung pose frame ini dan kapan frame berikutnya dibutuhkan (ms, 0 = diam).
    pub fn update(&mut self, now: Instant, input: Inputs) -> (Pose, u32) {
        let frame_ms = 1000 / input.fps.clamp(15, 60);
        let elapsed = now.duration_since(self.t0).as_secs_f32();
        let mut busy = false;

        if elapsed < self.dur {
            let k = elapsed / self.dur;
            let mut p = blend(&self.from, &self.to, ease(k));
            if self.mood == Mood::Greet {
                p.hop = (k * PI).sin() * 10.0;
            }
            self.pose = p;
            busy = true;
        } else {
            if self.pose != self.to && self.live_since.is_none() && self.poke_t0.is_none() {
                self.pose = self.to;
                self.pose.hop = 0.0;
            }
            if let Some(next) = self.then.take().filter(|_| self.mood == Mood::Greet) {
                self.start(next, now);
                return self.update(now, input);
            }
        }

        // Mendengar/bicara: ikuti level suara asli setelah transisi selesai.
        if self.mood.live() && elapsed >= self.dur {
            let since = *self.live_since.get_or_insert_with(|| {
                self.live_ph = self.pose.ph;
                now
            });
            let lvl = self.follower.step(input.level, now);
            let t = now.duration_since(since).as_secs_f32();
            if self.mood.listening() {
                self.pose.amp = 4.0 + 14.0 * lvl;
                self.pose.ph = self.live_ph + t * 4.0;
                self.pose.open = 0.15 + 0.6 * lvl;
            } else {
                self.pose.amp = 3.0 + 8.0 * lvl;
                self.pose.ph = self.live_ph + t * 3.8;
                self.pose.open = (lvl * 1.5).min(1.0);
            }
            busy = true;
        }

        let resting = matches!(self.mood, Mood::Idle | Mood::Late);
        // Lirikan mengikuti kursor (hanya siaga & ekspresif).
        if resting && elapsed >= self.dur {
            let (gx, gy) = if input.expressive {
                input.gaze
            } else {
                (0.0, 0.0)
            };
            self.pose.ex = gx;
            self.pose.ey = self.to.ey + gy;
        }

        // Disentuh: goyang ~0,7 dtk dengan mata senang yang memudar masuk dan keluar.
        if let (Some(t0), Some(base)) = (self.poke_t0, self.poke_base) {
            let k = now.duration_since(t0).as_secs_f32() / POKE_SECS;
            if k >= 1.0 {
                self.pose.tilt = base.tilt;
                self.pose.hop = 0.0;
                self.pose.eyes = base.eyes;
                self.pose.mouth = base.mouth;
                self.pose.eyes_from = None;
                self.pose.mouth_from = None;
                self.pose.mix = 1.0;
                self.poke_t0 = None;
                self.poke_base = None;
            } else {
                self.pose.eyes_from = Some(base.eyes);
                self.pose.mouth_from = Some(base.mouth);
                self.pose.eyes = Eyes::Happy;
                self.pose.mouth = Mouth::Grin;
                self.pose.mix = (k * 5.0).min((1.0 - k) * 5.0).min(1.0);
                self.pose.tilt = base.tilt + (k * PI * 3.0).sin() * 6.0 * (1.0 - k);
                self.pose.hop = (k * PI).sin() * 6.0;
                busy = true;
            }
        }

        // Kedip acak saat siaga (ekspresif): jeda 2,5–7,5 dtk, kadang dobel.
        let mut next_blink = 0;
        if resting && input.expressive && !busy {
            if let Some(t0) = self.blink_t0 {
                let k = now.duration_since(t0).as_secs_f32() / BLINK_SECS;
                if k >= 1.0 {
                    self.blink_t0 = None;
                    self.pose.blink = self.to.blink;
                    if self.rand() < 0.2 {
                        self.blink_at = now + Duration::from_millis(120);
                    } else {
                        self.schedule_blink(now);
                    }
                } else {
                    let base = self.to.blink;
                    self.pose.blink = base + (1.0 - base) * (k * PI).sin();
                    busy = true;
                }
            } else if now >= self.blink_at {
                self.blink_t0 = Some(now);
                busy = true;
            }
            if !busy {
                next_blink = self
                    .blink_at
                    .saturating_duration_since(now)
                    .as_millis()
                    .clamp(1, 60_000) as u32;
            }
        } else if !resting {
            self.blink_t0 = None;
        }

        let next = if busy { frame_ms } else { next_blink };
        (self.pose, next)
    }
}

/// Letak maskot di pulau: jarak dari tepi kiri pulau, tengah vertikal, ukuran, opasitas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub dx: f32,
    pub cy: f32,
    pub size: f32,
    pub alpha: f32,
}

/// Maskot satu objek yang meluncur antar-letak (bukan dua salinan yang saling memudar).
#[derive(Debug, Clone, Copy)]
pub struct Glide {
    from: Place,
    to: Place,
    t0: Instant,
}

impl Glide {
    pub fn new(p: Place, now: Instant) -> Self {
        Self {
            from: p,
            to: p,
            t0: now,
        }
    }

    pub fn set(&mut self, to: Place, now: Instant) {
        if to != self.to {
            self.from = self.at(now);
            self.to = to;
            self.t0 = now;
        }
    }

    /// Lompat langsung (mis. muncul pertama kali: tidak perlu meluncur dari letak lama).
    pub fn jump(&mut self, to: Place, now: Instant) {
        self.from = to;
        self.to = to;
        self.t0 = now;
    }

    pub fn at(&self, now: Instant) -> Place {
        let e = ease(now.duration_since(self.t0).as_secs_f32() / TWEEN_SECS);
        Place {
            dx: lerp(self.from.dx, self.to.dx, e),
            cy: lerp(self.from.cy, self.to.cy, e),
            size: lerp(self.from.size, self.to.size, e),
            alpha: lerp(self.from.alpha, self.to.alpha, e),
        }
    }

    pub fn moving(&self, now: Instant) -> bool {
        self.from != self.to && now.duration_since(self.t0).as_secs_f32() < TWEEN_SECS
    }

    pub fn target(&self) -> Place {
        self.to
    }
}

// ------------------------------------------------------------------ geometri

/// Sudut ayunan daun kembar puncak kepala (derajat), berputar di sekitar pangkal daun.
/// Pulau kini hanya menggambar mata; dipertahankan untuk tes kurva pose.
#[cfg(test)]
pub fn leaf_angle(amp: f32, ph: f32) -> f32 {
    amp.max(0.0) * ph.sin()
}

/// Ucapan terima kasih dari pengguna (maskot merona saat menjawab).
pub fn is_thanks(heard: &str) -> bool {
    let h = heard.to_lowercase();
    [
        "makasih",
        "terima kasih",
        "trims",
        "thanks",
        "thank you",
        "tengkyu",
        "matur nuwun",
    ]
    .iter()
    .any(|w| h.contains(w))
}

/// Jawaban yang meminta maaf/gagal (maskot berkeringat kecil).
pub fn is_apology(reply: &str) -> bool {
    let r = reply.trim_start().to_lowercase();
    r.starts_with("maaf") || r.starts_with("sorry") || r.starts_with("aduh")
}

/// Jam larut: 23.00–04.59.
pub fn is_late(hour: u32) -> bool {
    !(5..23).contains(&hour)
}

/// Sapaan sesuai jam, dengan nama panggilan kalau ada.
pub fn greeting(hour: u32, nickname: &str) -> String {
    let part = match hour {
        5..=10 => "Pagi",
        11..=14 => "Siang",
        15..=17 => "Sore",
        _ => "Malam",
    };
    let name = nickname.trim();
    if name.is_empty() {
        format!("{part}! Siap jalan.")
    } else {
        format!("{part}, {name}!")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input(level: f32) -> Inputs {
        Inputs {
            gaze: (0.0, 0.0),
            level,
            expressive: true,
            fps: 60,
        }
    }

    #[test]
    fn idle_is_still_between_blinks() {
        let t = Instant::now();
        let mut a = Animator::new(t);
        let (_, next) = a.update(t, input(0.0));
        assert!(next >= 1, "siaga harus menunggu kedip, bukan frame terus");
        assert!(next <= 7_500);
    }

    #[test]
    fn transition_is_smooth_and_ends_on_preset() {
        let t = Instant::now();
        let mut a = Animator::new(t);
        a.set_mood(Mood::Think, t);
        let mut last = a.update(t, input(0.0)).0.tilt;
        for i in 1..=30 {
            let now = t + Duration::from_millis(i * 16);
            let (p, next) = a.update(now, input(0.0));
            assert!((p.tilt - last).abs() < 1.0, "tilt melompat");
            last = p.tilt;
            if i < 26 {
                assert_eq!(next, 16);
            }
        }
        let (p, next) = a.update(t + Duration::from_secs(1), input(0.0));
        assert_eq!(p.eyes_from, None);
        assert_eq!(p.tilt, preset(Mood::Think).tilt);
        assert_eq!(next, 0, "pikir diam setelah transisi");
    }

    #[test]
    fn eyes_crossfade_instead_of_snapping() {
        let from = preset(Mood::Idle);
        let to = preset(Mood::Speak);
        let mid = blend(&from, &to, 0.5);
        assert_eq!(mid.eyes_from, Some(Eyes::Open));
        assert_eq!(mid.eyes, Eyes::Happy);
        assert!((mid.mix - 0.5).abs() < 1e-6);
        assert_eq!(blend(&from, &to, 1.0).eyes_from, None);
    }

    #[test]
    fn phase_takes_shortest_path() {
        let p = nearest_phase(40.0, PI);
        assert!((p - 40.0).abs() <= PI + 1e-4);
    }

    #[test]
    fn greet_flows_into_listen() {
        let t = Instant::now();
        let mut a = Animator::new(t);
        a.greet_then(Mood::Listen, t);
        let (p, _) = a.update(t + Duration::from_millis(280), input(0.0));
        assert!(p.hop > 5.0);
        a.update(t + Duration::from_millis(600), input(0.0));
        assert_eq!(a.mood(), Mood::Listen);
    }

    #[test]
    fn live_level_follows_fps_setting() {
        let t = Instant::now();
        let mut a = Animator::new(t);
        a.set_mood(Mood::Listen, t);
        let mut i = Inputs {
            fps: 30,
            ..input(0.5)
        };
        let (_, next) = a.update(t + Duration::from_secs(1), i);
        assert_eq!(next, 33);
        i.fps = 15;
        assert_eq!(a.update(t + Duration::from_millis(1100), i).1, 66);
    }

    #[test]
    fn follower_is_smooth_and_gated() {
        let mut f = Follower::default();
        let t = Instant::now();
        let mut prev = 0.0;
        for i in 0..20 {
            let v = f.step(0.3, t + Duration::from_millis(i * 16));
            assert!(v >= prev && v - prev < 0.5);
            prev = v;
        }
        let mut g = Follower::default();
        assert_eq!(g.step(0.001, t), 0.0);
    }

    #[test]
    fn poke_returns_to_rest() {
        let t = Instant::now();
        let mut a = Animator::new(t);
        a.poke(t);
        let (p, next) = a.update(t + Duration::from_millis(350), input(0.0));
        assert_eq!(p.eyes, Eyes::Happy);
        assert_eq!(next, 16);
        let (p, _) = a.update(t + Duration::from_millis(800), input(0.0));
        assert_eq!(p.eyes, Eyes::Open);
        assert_eq!(p.tilt, 0.0);
    }

    #[test]
    fn words_and_times() {
        assert!(is_thanks("Makasih ya Jarvis"));
        assert!(!is_thanks("buka spotify"));
        assert!(is_apology("Maaf, aku belum bisa itu."));
        assert!(is_late(23) && is_late(2) && !is_late(12));
        assert_eq!(greeting(13, "Kak"), "Siang, Kak!");
        assert_eq!(greeting(7, ""), "Pagi! Siap jalan.");
    }

    #[test]
    fn leaf_sways_across_full_range() {
        let min = leaf_angle(9.0, -PI / 2.0);
        let max = leaf_angle(9.0, PI / 2.0);
        assert!(max - min > 16.0);
        assert_eq!(leaf_angle(9.0, 0.0), 0.0);
    }
}
