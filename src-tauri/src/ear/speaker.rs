//! Voice Match: memastikan perintah diucapkan oleh suara yang sudah didaftarkan.
//!
//! Model WeSpeaker ResNet34 (ONNX, ~26 MB) mengubah ucapan jadi "sidik suara"
//! 256 angka. Fiturnya fbank 80 mel ala Kaldi (25 ms / 10 ms, jendela Povey),
//! sama seperti saat model itu dilatih. Kemiripan kosinus dengan sidik suara
//! pendaftaran menentukan diterima atau tidak.
//!
//! Model hanya dimuat sesaat setelah wake word terdengar dan dilepas lagi setelah
//! lama tidak dipakai, jadi saat siaga tidak memakan RAM.

use rustfft::{num_complex::Complex32, FftPlanner};
use std::path::Path;
use std::sync::Arc;
use tract_onnx::prelude::*;

type Plan = Arc<TypedRunnableModel>;

const SAMPLE_RATE: f32 = 16_000.0;
const FRAME_LEN: usize = 400; // 25 ms
const FRAME_SHIFT: usize = 160; // 10 ms
const FFT_LEN: usize = 512;
pub const MEL_BINS: usize = 80;
/// Jendela tetap yang dinilai model (2 detik), supaya model cukup dioptimasi sekali.
pub const WINDOW_FRAMES: usize = 200;
/// Ucapan lebih pendek dari ini (0,5 detik) terlalu sedikit untuk dikenali.
pub const MIN_SAMPLES: usize = 8_000;

/// Fbank 80 mel dengan rumus Kaldi (yang dipakai WeSpeaker saat melatih model).
pub struct Fbank {
    window: Vec<f32>,
    /// Untuk tiap bin mel: (bin FFT pertama, bobot-bobotnya).
    banks: Vec<(usize, Vec<f32>)>,
    fft: Arc<dyn rustfft::Fft<f32>>,
}

impl Default for Fbank {
    fn default() -> Self {
        Self::new()
    }
}

impl Fbank {
    pub fn new() -> Self {
        let window = (0..FRAME_LEN)
            .map(|i| {
                let a = 2.0 * std::f32::consts::PI * i as f32 / (FRAME_LEN - 1) as f32;
                (0.5 - 0.5 * a.cos()).powf(0.85)
            })
            .collect();
        let mel = |f: f32| 1127.0 * (1.0 + f / 700.0).ln();
        let (low, high) = (mel(20.0), mel(SAMPLE_RATE / 2.0));
        let delta = (high - low) / (MEL_BINS + 1) as f32;
        let fft_bins = FFT_LEN / 2;
        let banks = (0..MEL_BINS)
            .map(|m| {
                let left = low + m as f32 * delta;
                let center = left + delta;
                let right = center + delta;
                let mut first = None;
                let mut weights = Vec::new();
                for i in 0..fft_bins {
                    let f = mel(SAMPLE_RATE * i as f32 / FFT_LEN as f32);
                    if f > left && f < right {
                        first.get_or_insert(i);
                        weights.push(if f <= center {
                            (f - left) / (center - left)
                        } else {
                            (right - f) / (right - center)
                        });
                    } else if first.is_some() {
                        break;
                    }
                }
                (first.unwrap_or(0), weights)
            })
            .collect();
        let fft = FftPlanner::new().plan_fft_forward(FFT_LEN);
        Self { window, banks, fft }
    }

    /// Audio 16 kHz (-1..1) → frame × 80 log-mel, sudah dikurangi rata-ratanya (CMN).
    pub fn compute(&self, audio: &[f32]) -> Vec<[f32; MEL_BINS]> {
        if audio.len() < FRAME_LEN {
            return Vec::new();
        }
        let frames = 1 + (audio.len() - FRAME_LEN) / FRAME_SHIFT;
        let mut out = Vec::with_capacity(frames);
        let mut buf = vec![Complex32::new(0.0, 0.0); FFT_LEN];
        let mut frame = [0f32; FRAME_LEN];
        for f in 0..frames {
            let start = f * FRAME_SHIFT;
            for (dst, src) in frame.iter_mut().zip(&audio[start..start + FRAME_LEN]) {
                *dst = src * 32768.0;
            }
            let mean = frame.iter().sum::<f32>() / FRAME_LEN as f32;
            frame.iter_mut().for_each(|x| *x -= mean);
            for i in (1..FRAME_LEN).rev() {
                frame[i] -= 0.97 * frame[i - 1];
            }
            frame[0] -= 0.97 * frame[0];
            for (i, b) in buf.iter_mut().enumerate() {
                *b = Complex32::new(
                    if i < FRAME_LEN {
                        frame[i] * self.window[i]
                    } else {
                        0.0
                    },
                    0.0,
                );
            }
            self.fft.process(&mut buf);
            let mut row = [0f32; MEL_BINS];
            for (dst, (first, weights)) in row.iter_mut().zip(&self.banks) {
                let e: f32 = weights
                    .iter()
                    .zip(&buf[*first..])
                    .map(|(w, c)| w * c.norm_sqr())
                    .sum();
                *dst = e.max(f32::EPSILON).ln();
            }
            out.push(row);
        }
        let n = out.len() as f32;
        let mut mean = [0f32; MEL_BINS];
        for row in &out {
            for (m, v) in mean.iter_mut().zip(row) {
                *m += v / n;
            }
        }
        for row in &mut out {
            for (v, m) in row.iter_mut().zip(&mean) {
                *v -= m;
            }
        }
        out
    }
}

/// Potong fitur jadi jendela 200 frame. Yang lebih pendek diulang sampai penuh.
fn windows(feats: &[[f32; MEL_BINS]]) -> Vec<Vec<f32>> {
    if feats.is_empty() {
        return Vec::new();
    }
    let take = |start: usize| -> Vec<f32> {
        (0..WINDOW_FRAMES)
            .flat_map(|i| feats[(start + i) % feats.len()])
            .collect()
    };
    if feats.len() <= WINDOW_FRAMES {
        return vec![take(0)];
    }
    // Paling banyak dua jendela (awal dan akhir ucapan) supaya penilaian tetap cepat.
    vec![take(0), take(feats.len() - WINDOW_FRAMES)]
}

pub fn normalize(v: &mut [f32]) {
    let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
    if n > 0.0 {
        v.iter_mut().for_each(|x| *x /= n);
    }
}

/// Kemiripan kosinus dua vektor yang sudah dinormalisasi.
pub fn similarity(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

pub struct Speaker {
    plan: Plan,
    fbank: Fbank,
}

impl Speaker {
    pub fn load(path: &Path) -> Result<Self, String> {
        let plan = tract_onnx::onnx()
            .model_for_path(path)
            .and_then(|m| m.with_input_fact(0, f32::fact([1, WINDOW_FRAMES, MEL_BINS]).into()))
            .and_then(|m| m.into_optimized())
            .and_then(|m| m.into_runnable())
            .map_err(|e| format!("Model Voice Match gagal dimuat: {e}"))?;
        Ok(Self {
            plan,
            fbank: Fbank::new(),
        })
    }

    /// Sidik suara (sudah dinormalisasi) dari ucapan 16 kHz.
    pub fn embed(&self, audio: &[f32]) -> Result<Vec<f32>, String> {
        if audio.len() < MIN_SAMPLES {
            return Err("Ucapan terlalu pendek untuk Voice Match".into());
        }
        let feats = self.fbank.compute(audio);
        let mut sum: Vec<f32> = Vec::new();
        for win in windows(&feats) {
            let input = tract_ndarray::Array3::from_shape_vec((1, WINDOW_FRAMES, MEL_BINS), win)
                .map_err(|e| e.to_string())?;
            let out = self
                .plan
                .run(tvec!(Tensor::from(input).into()))
                .map_err(|e| e.to_string())?;
            let mut emb: Vec<f32> = out[0]
                .to_plain_array_view::<f32>()
                .map_err(|e| e.to_string())?
                .iter()
                .copied()
                .collect();
            normalize(&mut emb);
            if sum.is_empty() {
                sum = emb;
            } else {
                sum.iter_mut().zip(&emb).for_each(|(s, e)| *s += e);
            }
        }
        normalize(&mut sum);
        Ok(sum)
    }
}

/// Ambang kemiripan dari pengaturan "ketat" 1..=10 (tinggi = lebih ketat).
pub fn threshold_for(strictness: u8) -> f32 {
    0.30 + (strictness.clamp(1, 10) as f32 - 1.0) * 0.04
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(freq: f32, secs: f32) -> Vec<f32> {
        (0..(secs * SAMPLE_RATE) as usize)
            .map(|i| 0.3 * (2.0 * std::f32::consts::PI * freq * i as f32 / SAMPLE_RATE).sin())
            .collect()
    }

    #[test]
    fn fbank_shape_and_peak() {
        let fb = Fbank::new();
        let feats = fb.compute(&tone(1000.0, 1.0));
        assert_eq!(feats.len(), 1 + (16_000 - FRAME_LEN) / FRAME_SHIFT);
        // Mean sudah dikurangi: rata-rata tiap bin ≈ 0.
        let mean0: f32 = feats.iter().map(|r| r[0]).sum::<f32>() / feats.len() as f32;
        assert!(mean0.abs() < 1e-3);
        // Semua bank mel punya bobot.
        assert!(fb.banks.iter().all(|(_, w)| !w.is_empty()));
    }

    #[test]
    fn windows_cover_and_tile() {
        let short = vec![[0f32; MEL_BINS]; 50];
        let w = windows(&short);
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].len(), WINDOW_FRAMES * MEL_BINS);
        let long = vec![[0f32; MEL_BINS]; 450];
        assert_eq!(windows(&long).len(), 2);
        assert!(windows(&[]).is_empty());
    }

    #[test]
    fn similarity_and_threshold() {
        let mut a = vec![1.0, 2.0, 2.0];
        normalize(&mut a);
        assert!((similarity(&a, &a) - 1.0).abs() < 1e-6);
        assert!(threshold_for(1) < threshold_for(10));
        assert!((threshold_for(5) - 0.46).abs() < 1e-6);
    }

    /// Uji dengan model asli: `JARVIS_SPK_MODEL` = file ONNX WeSpeaker,
    /// `JARVIS_SPK_DIR` berisi rekaman `<suara>_<n>.f32` (16 kHz mono f32 LE).
    #[test]
    #[ignore]
    fn real_model() {
        let model = Speaker::load(Path::new(&std::env::var("JARVIS_SPK_MODEL").unwrap())).unwrap();
        let dir = std::env::var("JARVIS_SPK_DIR").unwrap();
        let mut items: Vec<(String, Vec<f32>)> = Vec::new();
        let mut names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "f32"))
            .collect();
        names.sort();
        for p in names {
            let raw = std::fs::read(&p).unwrap();
            let audio: Vec<f32> = raw
                .chunks_exact(4)
                .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
                .collect();
            let who = p.file_stem().unwrap().to_string_lossy();
            let who = who.rsplit_once('_').unwrap().0.to_string();
            let t = std::time::Instant::now();
            items.push((who, model.embed(&audio).unwrap()));
            println!(
                "{} {:.1} dtk → {:?}",
                p.display(),
                audio.len() as f32 / SAMPLE_RATE,
                t.elapsed()
            );
        }
        let (mut same, mut diff) = (Vec::new(), Vec::new());
        for i in 0..items.len() {
            for j in i + 1..items.len() {
                let s = similarity(&items[i].1, &items[j].1);
                if items[i].0 == items[j].0 {
                    same.push(s)
                } else {
                    diff.push(s)
                }
            }
        }
        let avg = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
        let min = |v: &[f32]| v.iter().copied().fold(f32::MAX, f32::min);
        let max = |v: &[f32]| v.iter().copied().fold(f32::MIN, f32::max);
        println!(
            "sama: rata {:.3} min {:.3} | beda: rata {:.3} maks {:.3}",
            avg(&same),
            min(&same),
            avg(&diff),
            max(&diff)
        );
    }
}
