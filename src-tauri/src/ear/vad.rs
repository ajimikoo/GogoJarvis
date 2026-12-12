//! Deteksi suara (VAD): Silero VAD kalau modelnya ada, kalau belum ada pakai energi
//! dengan lantai derau adaptif.
//!
//! Silero hanya dijalankan kalau frame sedikit lebih keras dari derau ruangan, jadi saat
//! ruangan sepi biayanya nol. Satu frame Silero kira-kira 0,1 ms di CPU.

use std::collections::VecDeque;

use super::silero::{self, Silero};

/// 32 ms pada 16 kHz (ukuran potongan Silero).
pub const FRAME: usize = silero::CHUNK;
const FRAME_MS: usize = 32;
const PRE_ROLL_FRAMES: usize = 10; // 320 ms sebelum suara mulai ikut disimpan
/// Frame suara berturut-turut untuk mulai: energi 3 (96 ms), Silero 2 (64 ms).
const START_FRAMES: usize = 3;
const START_FRAMES_SILERO: usize = 2;
const MAX_SEGMENT_SECS: usize = 15;
/// 480 ms pertama hanya dipakai mengukur derau ruangan.
const WARMUP_FRAMES: usize = 15;
/// Frame di bawah lantai derau + ini (dan cukup pelan) tidak perlu dinilai Silero.
const GATE_DB: f32 = 3.0;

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
    /// Sampel pre-roll disimpan rata supaya tidak ada alokasi per frame.
    pre_roll: VecDeque<f32>,
    in_speech: bool,
    loud_run: usize,
    quiet_run: usize,
    segment: Vec<f32>,
    level: f32,
    frames_seen: usize,
    silero: Option<Silero>,
    /// Ambang peluang ucapan Silero.
    threshold: f32,
    /// Frame berturut-turut yang dilewati gerbang energi (state Silero di-reset kalau lama).
    gated: usize,
}

fn push_pre_roll(queue: &mut VecDeque<f32>, frame: &[f32]) {
    queue.extend(frame.iter().copied());
    let max = PRE_ROLL_FRAMES * FRAME;
    while queue.len() > max {
        queue.pop_front();
    }
}

impl Vad {
    /// `sensitivity` 1..=10: makin tinggi, makin mudah terpicu.
    /// `end_silence_ms`: diam selama ini mengakhiri ucapan.
    /// `silero`: model Silero VAD; `None` = VAD energi.
    pub fn new(sensitivity: u8, end_silence_ms: u32, silero: Option<Silero>) -> Self {
        let s = sensitivity.clamp(1, 10) as f32;
        Self {
            margin_db: 20.0 - s * 1.4, // 18.6 dB (1) .. 6 dB (10)
            end_frames: (end_silence_ms as usize / FRAME_MS).max(5),
            noise_db: -60.0,
            pending: Vec::new(),
            pre_roll: VecDeque::new(),
            in_speech: false,
            loud_run: 0,
            quiet_run: 0,
            segment: Vec::new(),
            level: 0.0,
            frames_seen: 0,
            silero,
            threshold: silero::threshold_for(sensitivity),
            gated: 0,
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
        if let Some(s) = self.silero.as_mut() {
            s.reset();
        }
    }

    /// Apakah frame ini berisi ucapan.
    fn is_speech(&mut self, frame: &[f32], db: f32) -> bool {
        let energy = db > self.noise_db + self.margin_db && db > -55.0;
        let Some(model) = self.silero.as_mut() else {
            return energy;
        };
        // Ruangan sepi: tidak perlu menjalankan model sama sekali.
        if !self.in_speech && db < self.noise_db + GATE_DB && db < -52.0 {
            self.gated += 1;
            if self.gated == 16 {
                model.reset();
            }
            return false;
        }
        self.gated = 0;
        match model.prob(frame) {
            // Histeresis: setelah ucapan mulai, ambang sedikit diturunkan agar jeda
            // napas di tengah kalimat tidak langsung memotong ucapan.
            Ok(p) if self.in_speech => p >= self.threshold - 0.15,
            Ok(p) => p >= self.threshold,
            Err(e) => {
                log::warn!("Silero VAD gagal, kembali ke VAD energi: {e}");
                self.silero = None;
                energy
            }
        }
    }

    #[cfg(test)]
    pub fn push(&mut self, samples: &[f32]) -> Vec<VadEvent> {
        self.push_mode(samples, true)
    }

    /// Proses potongan audio dengan opsi `detect`: jika `false` (wake word aktif dan belum
    /// dipanggil), hanya perbarui level meter dan lantai derau tanpa menjalankan Silero ONNX
    /// maupun menumpuk buffer segmen.
    pub fn push_mode(&mut self, samples: &[f32], detect: bool) -> Vec<VadEvent> {
        let mut events = Vec::new();
        self.push_mode_into(samples, detect, &mut events);
        events
    }

    /// Versi tanpa alokasi untuk loop audio: buffer event dipakai ulang oleh pemanggil.
    pub fn push_mode_into(&mut self, samples: &[f32], detect: bool, events: &mut Vec<VadEvent>) {
        self.pending.extend_from_slice(samples);
        let mut frame = [0.0f32; FRAME];
        while self.pending.len() >= FRAME {
            frame.copy_from_slice(&self.pending[..FRAME]);
            self.pending.drain(..FRAME);
            if let Some(e) = self.frame(&frame, detect) {
                events.push(e);
            }
        }
    }

    fn frame(&mut self, frame: &[f32], detect: bool) -> Option<VadEvent> {
        let rms = (frame.iter().map(|s| s * s).sum::<f32>() / FRAME as f32).sqrt();
        let db = 20.0 * rms.max(1e-6).log10();
        self.level = ((db + 60.0) / 60.0).clamp(0.0, 1.0);
        self.frames_seen += 1;
        if self.frames_seen <= WARMUP_FRAMES {
            self.noise_db = if self.frames_seen == 1 {
                db
            } else {
                self.noise_db + (db - self.noise_db) * 0.3
            };
            return None;
        }
        if !detect && !self.in_speech {
            let rate = if db < self.noise_db { 0.2 } else { 0.02 };
            self.noise_db += (db - self.noise_db) * rate;
            push_pre_roll(&mut self.pre_roll, frame);
            self.loud_run = 0;
            return None;
        }
        let loud = self.is_speech(frame, db);

        if !self.in_speech {
            // Lantai derau mengikuti suasana ruangan saat tidak ada ucapan.
            let rate = if db < self.noise_db { 0.2 } else { 0.02 };
            self.noise_db += (db - self.noise_db) * rate;

            push_pre_roll(&mut self.pre_roll, frame);
            self.loud_run = if loud { self.loud_run + 1 } else { 0 };
            let start = if self.silero.is_some() {
                START_FRAMES_SILERO
            } else {
                START_FRAMES
            };
            if self.loud_run >= start {
                self.in_speech = true;
                self.quiet_run = 0;
                self.segment = self.pre_roll.drain(..).collect();
                return Some(VadEvent::SpeechStart);
            }
            return None;
        }

        self.segment.extend_from_slice(frame);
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
        let mut vad = Vad::new(6, 700, None);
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
        let mut vad = Vad::new(6, 700, None);
        assert!(vad.push(&noise(5.0, 0.01)).is_empty());
    }

    #[test]
    fn caps_long_segments() {
        let mut vad = Vad::new(6, 700, None);
        vad.push(&noise(0.5, 0.002));
        let events = vad.push(&tone(16.0, 0.3));
        assert!(events.iter().any(|e| matches!(e, VadEvent::SpeechEnd(_))));
    }

    #[test]
    fn reset_clears_active_speech() {
        let mut vad = Vad::new(6, 700, None);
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

    #[test]
    fn push_mode_false_updates_level_without_speech_detection() {
        let mut vad = Vad::new(6, 700, None);
        assert!(vad.push_mode(&noise(0.6, 0.002), false).is_empty());
        assert!(vad.push_mode(&tone(0.6, 0.3), false).is_empty());
        assert!(!vad.in_speech());
        assert!(vad.current_segment().is_empty());
        assert!(vad.level() > 0.01);

        let events = vad.push_mode(&tone(0.6, 0.3), true);
        assert!(events.contains(&VadEvent::SpeechStart));
    }

    /// Uji dengan model asli: `JARVIS_SILERO` = silero_vad.onnx,
    /// `JARVIS_WAV` = rekaman WAV 16 kHz mono 16-bit berisi ucapan.
    #[test]
    #[ignore]
    fn real_silero_finds_speech_not_noise() {
        let model = Silero::load(std::path::Path::new(
            &std::env::var("JARVIS_SILERO").unwrap(),
        ))
        .unwrap();
        let mut vad = Vad::new(6, 700, Some(model.fresh()));
        assert!(
            vad.push(&noise(3.0, 0.01)).is_empty(),
            "derau dianggap suara"
        );
        let wav = std::fs::read(std::env::var("JARVIS_WAV").unwrap()).unwrap();
        let speech: Vec<f32> = wav[44..]
            .chunks_exact(2)
            .map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0)
            .collect();
        let mut vad = Vad::new(6, 700, Some(model));
        vad.push(&noise(0.6, 0.002));
        let ends = vad
            .push(&speech)
            .into_iter()
            .filter(|e| matches!(e, VadEvent::SpeechEnd(_)))
            .count();
        println!("{ends} ucapan");
        assert!(ends >= 1);
    }
}
