//! Logika animasi & tata letak overlay Jarvis yang tidak bergantung Windows.
#![cfg_attr(not(windows), allow(dead_code))]

use crate::assistant::AssistantState;
use crate::overlay::Model;

/// Lebar kanvas jendela overlay (DIP).
pub const WIN_W: f32 = 520.0;
/// Tinggi kanvas jendela overlay (DIP).
pub const WIN_H: f32 = 240.0;
/// Lebar kartu Jarvis saat menampilkan balasan / status.
pub const CARD_WIDTH: f32 = 440.0;
/// Lebar pil timer ringkas.
pub const TIMER_WIDTH: f32 = 176.0;
/// Lebar pil progres unduhan.
pub const DOWNLOAD_WIDTH: f32 = 260.0;
/// Lebar kartu alarm berbunyi.
pub const ALARM_WIDTH: f32 = 340.0;
/// Lebar pil sapaan / ajakan suara.
pub const BUBBLE_WIDTH: f32 = 300.0;
/// Jarak kapsul dari tepi atas layar (DIP).
pub const TOP_MARGIN: f32 = 8.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Hidden,
    Alarm,
    Compact,
    Card,
    VoiceInvite,
    Greeting,
    Download,
    Timer,
}

pub fn pick_mode(m: &Model) -> Mode {
    if m.alarm_ringing.is_some() {
        return Mode::Alarm;
    }
    if m.active {
        let a = &m.assistant;
        let show_card = matches!(a.state, AssistantState::Thinking | AssistantState::Speaking)
            || !a.reply.trim().is_empty()
            || a.action.is_some();
        return if show_card {
            Mode::Card
        } else {
            Mode::Compact
        };
    }
    if m.voice_invite.is_some() {
        return Mode::VoiceInvite;
    }
    if m.greeting.is_some() {
        return Mode::Greeting;
    }
    if m.download.is_some() {
        return Mode::Download;
    }
    if m.timer.is_some() {
        return Mode::Timer;
    }
    Mode::Hidden
}

/// Pegas teredam kritis (smooth damping) untuk lebar, tinggi, dan opasitas overlay.
#[derive(Debug, Clone, Copy)]
pub struct Smooth {
    pub value: f32,
    pub vel: f32,
    pub target: f32,
}

impl Smooth {
    pub const fn new(value: f32) -> Self {
        Self {
            value,
            vel: 0.0,
            target: value,
        }
    }

    pub fn set(&mut self, value: f32) {
        self.value = value;
        self.vel = 0.0;
        self.target = value;
    }

    pub fn step(&mut self, dt: f32, omega: f32, reduce_motion: bool) -> bool {
        if reduce_motion {
            let changed = (self.value - self.target).abs() > 0.05;
            self.value = self.target;
            self.vel = 0.0;
            return changed;
        }
        let dt = dt.clamp(0.001, 0.05);
        let x = self.value - self.target;
        let exp = (-omega * dt).exp();
        let temp = (self.vel + omega * x) * dt;
        self.vel = (self.vel - omega * temp) * exp;
        self.value = self.target + (x + temp) * exp;
        if (self.value - self.target).abs() < 0.08 && self.vel.abs() < 0.5 {
            self.value = self.target;
            self.vel = 0.0;
            false
        } else {
            true
        }
    }
}

pub fn effective_fps(fps: u8) -> u8 {
    if fps == 30 {
        30
    } else {
        60
    }
}

pub fn frame_interval_ms(fps: u8) -> u32 {
    if effective_fps(fps) == 30 {
        33
    } else {
        16
    }
}

/// Tinggi gelombang bar audio saat Jarvis mendengar atau bicara.
pub fn wave(t: f32, level: f32, i: usize) -> f32 {
    let phase = t * 7.5 + i as f32 * 0.9;
    let base = (phase.sin() * 0.5 + 0.5) * 0.6 + 0.25;
    let amp = level.clamp(0.0, 1.0).max(0.2);
    (base * amp * 16.0).clamp(3.0, 16.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_when_jarvis_idle() {
        let m = Model::default();
        assert_eq!(pick_mode(&m), Mode::Hidden);
    }

    #[test]
    fn compact_when_listening_without_reply() {
        let mut m = Model::default();
        m.active = true;
        m.assistant.state = AssistantState::Listening;
        assert_eq!(pick_mode(&m), Mode::Compact);
    }

    #[test]
    fn card_when_speaking_or_thinking() {
        let mut m = Model::default();
        m.active = true;
        m.assistant.state = AssistantState::Thinking;
        assert_eq!(pick_mode(&m), Mode::Card);
    }
}
