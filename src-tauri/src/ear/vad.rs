//! Deteksi suara (VAD) berbasis energi dengan lantai derau adaptif.
//! Ringan dan tanpa model; Whisper menyaring sisanya.

use std::collections::VecDeque;

/// 30 ms pada 16 kHz.
pub const FRAME: usize = 480;
const PRE_ROLL_FRAMES: usize = 10; // 300 ms sebelum suara mulai ikut disimpan
const START_FRAMES: usize = 3; // 90 ms suara berturut-turut untuk mulai
const MAX_SEGMENT_SECS: usize = 15;
/// 450 ms pertama hanya dipakai mengukur derau ruangan.
const WARMUP_FRAMES: usize = 15;

#[derive(Debug, PartialEq)]
pub enum VadEvent {
    SpeechStart,
    /// Seluruh audio ucapan (16 kHz mono), termasuk pre-roll.
    SpeechEnd(Vec<f32>),
}

pub struct Vad {
    /// Selisih dB di atas lantai derau yang dianggap suara.
    margin_db: f32,
    /// Jumlah frame diam sebelum ucapan dianggap selesai.
    end_frames: usize,
    noise_db: f32,
    pending: Vec<f32>,
    pre_roll: VecDeque<Vec<f32>>,
    in_speech: bool,
    loud_run: usize,
    quiet_run: usize,
    segment: Vec<f32>,
    level: f32,
    frames_seen: usize,
}

impl Vad {
    /// `sensitivity` 1..=10: makin tinggi, makin mudah terpicu.
    /// `end_silence_ms`: diam selama ini mengakhiri ucapan.
    pub fn new(sensitivity: u8, end_silence_ms: u32) -> Self {
        let s = sensitivity.clamp(1, 10) as f32;
        Self {
            margin_db: 20.0 - s * 1.4, // 18.6 dB (1) .. 6 dB (10)
            end_frames: (end_silence_ms as usize / 30).max(5),
            noise_db: -60.0,
            pending: Vec::new(),
            pre_roll: VecDeque::new(),
            in_speech: false,
            loud_run: 0,
            quiet_run: 0,
            segment: Vec::new(),
            level: 0.0,
            frames_seen: 0,
        }
    }

    pub fn in_speech(&self) -> bool {
        self.in_speech
    }

    /// Audio ucapan yang sedang berlangsung (untuk transkrip parsial).
    pub fn current_segment(&self) -> &[f32] {
        &self.segment
    }

    /// Level mikrofon terakhir, 0..1, untuk meter di pengaturan.
    pub fn level(&self) -> f32 {
        self.level
    }

    /// Kosongkan buffer ucapan aktif (mis. saat mikrofon dibisukan atau Jarvis mulai bicara)
    /// tanpa membuang estimasi lantai derau ruangan.
    pub fn reset(&mut self) {
        self.pending.clear();
        self.pre_roll.clear();
        self.in_speech = false;
        self.loud_run = 0;
        self.quiet_run = 0;
        self.segment.clear();
        self.level = 0.0;
    }

    pub fn push(&mut self, samples: &[f32]) -> Vec<VadEvent> {
        let mut events = Vec::new();
        self.pending.extend_from_slice(samples);
        while self.pending.len() >= FRAME {
            let frame: Vec<f32> = self.pending.drain(..FRAME).collect();
            if let Some(e) = self.frame(frame) {
                events.push(e);
            }
        }
        events
    }

    fn frame(&mut self, frame: Vec<f32>) -> Option<VadEvent> {
        let rms = (frame.iter().map(|s| s * s).sum::<f32>() / FRAME as f32).sqrt();
        let db = 20.0 * rms.max(1e-6).log10();
        self.level = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
        let loud = db > self.noise_db + self.margin_db && db > -50.0;
        self.frames_seen += 1;
        if self.frames_seen <= WARMUP_FRAMES {
            self.noise_db = if self.frames_seen == 1 {
                db
            } else {
                self.noise_db + (db - self.noise_db) * 0.3
            };
            return None;
        }

        if !self.in_speech {
            // Lantai derau mengikuti suasana ruangan saat tidak ada ucapan.
            let rate = if db < self.noise_db { 0.2 } else { 0.02 };
            self.noise_db += (db - self.noise_db) * rate;

            self.pre_roll.push_back(frame);
            if self.pre_roll.len() > PRE_ROLL_FRAMES {
                self.pre_roll.pop_front();
            }
            self.loud_run = if loud { self.loud_run + 1 } else { 0 };
            if self.loud_run >= START_FRAMES {
                self.in_speech = true;
                self.quiet_run = 0;
                self.segment = self.pre_roll.drain(..).flatten().collect();
                return Some(VadEvent::SpeechStart);
            }
            return None;
        }

        self.segment.extend_from_slice(&frame);
        self.quiet_run = if loud { 0 } else { self.quiet_run + 1 };
        let too_long = self.segment.len() >= MAX_SEGMENT_SECS * 16_000;
        if self.quiet_run >= self.end_frames || too_long {
            self.in_speech = false;
            self.loud_run = 0;
            // Buang sebagian besar ekor hening.
            let tail = self.quiet_run.saturating_sub(3) * FRAME;
            let keep = self.segment.len().saturating_sub(tail);
            self.segment.truncate(keep);
            return Some(VadEvent::SpeechEnd(std::mem::take(&mut self.segment)));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(secs: f32, amp: f32) -> Vec<f32> {
        (0..(secs * 16_000.0) as usize)
            .map(|i| amp * (i as f32 * 0.07).sin())
            .collect()
    }

    fn noise(secs: f32, amp: f32) -> Vec<f32> {
        // Derau deterministik sederhana.
        let mut x: u32 = 12345;
        (0..(secs * 16_000.0) as usize)
            .map(|_| {
                x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
                amp * ((x >> 16) as f32 / 32768.0 - 1.0)
            })
            .collect()
    }

    #[test]
    fn detects_one_utterance() {
        let mut vad = Vad::new(6, 700);
        let mut events = vad.push(&noise(1.0, 0.002));
        assert!(events.is_empty());
        events.extend(vad.push(&tone(1.2, 0.3)));
        events.extend(vad.push(&noise(1.0, 0.002)));
        assert_eq!(events.len(), 2);
        assert_eq!(events[0], VadEvent::SpeechStart);
        match &events[1] {
            VadEvent::SpeechEnd(seg) => {
                let secs = seg.len() as f32 / 16_000.0;
                assert!((1.2..2.0).contains(&secs), "segmen {secs} dtk");
            }
            e => panic!("{e:?}"),
        }
    }

    #[test]
    fn ignores_steady_noise() {
        let mut vad = Vad::new(6, 700);
        assert!(vad.push(&noise(5.0, 0.01)).is_empty());
    }

    #[test]
    fn caps_long_segments() {
        let mut vad = Vad::new(6, 700);
        vad.push(&noise(0.5, 0.002));
        let events = vad.push(&tone(16.0, 0.3));
        assert!(events.iter().any(|e| matches!(e, VadEvent::SpeechEnd(_))));
    }

    #[test]
    fn reset_clears_active_speech() {
        let mut vad = Vad::new(6, 700);
        vad.push(&noise(0.6, 0.002));
        let events = vad.push(&tone(0.5, 0.3));
        assert!(events.contains(&VadEvent::SpeechStart));
        assert!(vad.in_speech());
        assert!(!vad.current_segment().is_empty());

        vad.reset();
        assert!(!vad.in_speech());
        assert!(vad.current_segment().is_empty());
        assert_eq!(vad.level(), 0.0);
    }
}
