//! Bagian pulau yang tidak bergantung Windows: animasi dan pilihan tampilan.
//! Dipisah dari `island_view` supaya bisa dites di semua platform.
#![cfg_attr(not(windows), allow(dead_code))]

use crate::assistant::AssistantState;
use crate::overlay::Model;

/// Nilai yang bergerak halus menuju target (pegas teredam sederhana).
#[derive(Debug, Clone, Copy)]
pub struct Smooth {
    pub value: f32,
    pub target: f32,
}

impl Smooth {
    pub fn new(v: f32) -> Self {
        Self {
            value: v,
            target: v,
        }
    }

    /// Maju `dt` detik; true kalau masih bergerak.
    pub fn step(&mut self, dt: f32) -> bool {
        let k = 1.0 - (-dt / 0.075).exp();
        self.value += (self.target - self.value) * k;
        if (self.target - self.value).abs() < 0.4 {
            self.value = self.target;
            return false;
        }
        true
    }

    pub fn moving(&self) -> bool {
        self.value != self.target
    }
}

/// 0..1 naik-turun halus dengan periode `p` detik.
pub fn wave(t: f32, p: f32, delay: f32) -> f32 {
    0.5 - 0.5 * (std::f32::consts::TAU * (t / p - delay)).cos()
}

/// Skala tinggi tiap bar logo untuk status `state` pada waktu `t`.
pub fn bar_scales(state: AssistantState, t: f32) -> [f32; 3] {
    match state {
        AssistantState::Listening => [0.0, 0.15, 0.3].map(|d| 0.45 + 0.55 * wave(t, 0.9, d)),
        AssistantState::Thinking => [0.0, 0.17, 0.33].map(|d| 0.35 + 0.65 * wave(t, 1.2, d)),
        AssistantState::Speaking => [0.5, 0.38, 0.62].map(|p| 0.5 + 0.58 * wave(t, p * 2.0, 0.0)),
        AssistantState::Idle => [1.0; 3],
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    None,
    Compact,
    Card,
    Mini,
    Player,
    /// Hitung mundur timer/alarm (saat diam dan tidak ada lagu).
    Timer,
}

pub fn mode_of(m: &Model, hover: bool) -> Mode {
    if m.active && m.assistant.state != AssistantState::Idle {
        let asking =
            m.assistant.state == AssistantState::Listening && !m.assistant.reply.is_empty();
        if m.assistant.state == AssistantState::Listening && !asking {
            Mode::Compact
        } else {
            Mode::Card
        }
    } else if m.media.is_some() {
        if hover {
            Mode::Player
        } else {
            Mode::Mini
        }
    } else if m.timer.is_some() {
        Mode::Timer
    } else {
        Mode::None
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
    fn bars_stay_in_range() {
        for st in [
            AssistantState::Listening,
            AssistantState::Thinking,
            AssistantState::Speaking,
        ] {
            for i in 0..200 {
                for s in bar_scales(st, i as f32 * 0.037) {
                    assert!((0.3..=1.1).contains(&s), "{st:?} {s}");
                }
            }
        }
    }

    #[test]
    fn mode_follows_state() {
        let mut m = Model::default();
        assert_eq!(mode_of(&m, false), Mode::None);
        m.media = Some(NowPlaying::default());
        assert_eq!(mode_of(&m, false), Mode::Mini);
        assert_eq!(mode_of(&m, true), Mode::Player);
        m.active = true;
        m.assistant.state = AssistantState::Listening;
        assert_eq!(mode_of(&m, true), Mode::Compact);
        m.assistant.reply = "Mau putar apa?".into();
        assert_eq!(mode_of(&m, false), Mode::Card);
        // Timer tampil hanya saat diam dan tanpa lagu.
        m.timer = Some(crate::timers::IslandTimer {
            label: "10 menit".into(),
            alarm: false,
            due: std::time::Instant::now(),
            total: std::time::Duration::from_secs(600),
        });
        assert_eq!(mode_of(&m, false), Mode::Card);
        m.active = false;
        assert_eq!(mode_of(&m, false), Mode::Mini);
        m.media = None;
        assert_eq!(mode_of(&m, false), Mode::Timer);
    }
}
