//! Peredam gema (AEC) untuk barge-in suara.
//!
//! Selagi Jarvis bicara, mikrofon ikut menangkap suaranya sendiri dari speaker.
//! Karena audio yang diputar sudah kita pegang (semua suara Jarvis lewat `voice::play`),
//! gema itu bisa diperkirakan lalu dikurangkan dari mikrofon, sehingga wake word
//! tetap bisa didengar saat Jarvis sedang bicara.
//!
//! Metodenya filter adaptif blok-terpartisi di domain frekuensi (PBFDAF, overlap-save):
//! blok 256 sampel (16 ms), 16 partisi = gema sampai 256 ms (jeda speaker→mikrofon dan
//! pantulan ruangan). Hanya berjalan saat Jarvis bicara; biayanya beberapa FFT 512 titik
//! per 16 ms.

use rustfft::{num_complex::Complex32, Fft, FftPlanner};
use std::collections::VecDeque;
use std::sync::Arc;

pub const BLOCK: usize = 256;
const N: usize = BLOCK * 2;
const PARTITIONS: usize = 16;
/// Langkah adaptasi (NLMS ternormalisasi per bin).
const MU: f32 = 0.7;
/// Penghalus perkiraan daya referensi per bin.
const POWER_SMOOTH: f32 = 0.9;
/// Referensi lebih dari ini (detik pada 16 kHz) di depan mikrofon dibuang.
const MAX_REF_LEAD: usize = 16_000 * 3 / 10;

pub struct Aec {
    fft: Arc<dyn Fft<f32>>,
    ifft: Arc<dyn Fft<f32>>,
    /// Spektrum referensi untuk partisi 0 (terbaru) .. P-1.
    x_hist: VecDeque<Vec<Complex32>>,
    weights: Vec<Vec<Complex32>>,
    power: Vec<f32>,
    prev_ref: Vec<f32>,
    /// Sisa audio yang belum genap satu blok.
    mic_buf: Vec<f32>,
    ref_fifo: VecDeque<f32>,
    out: Vec<f32>,
    constrain_next: usize,
    /// Perkiraan pengurangan gema jangka panjang (daya mikrofon / daya sisa).
    erle: f32,
    scratch: Vec<Complex32>,
}

impl Default for Aec {
    fn default() -> Self {
        Self::new()
    }
}

impl Aec {
    pub fn new() -> Self {
        let mut planner = FftPlanner::new();
        let zero = vec![Complex32::new(0.0, 0.0); N];
        Self {
            fft: planner.plan_fft_forward(N),
            ifft: planner.plan_fft_inverse(N),
            x_hist: (0..PARTITIONS).map(|_| zero.clone()).collect(),
            weights: vec![zero.clone(); PARTITIONS],
            power: vec![1.0; N],
            prev_ref: vec![0.0; BLOCK],
            mic_buf: Vec::new(),
            ref_fifo: VecDeque::new(),
            out: Vec::new(),
            constrain_next: 0,
            erle: 1.0,
            scratch: zero,
        }
    }

    /// Mulai dari nol (mis. di awal kalimat baru, speaker/ruangan bisa saja berubah).
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// Pengurangan gema saat ini dalam dB (untuk log).
    pub fn erle_db(&self) -> f32 {
        10.0 * self.erle.max(1e-6).log10()
    }

    /// Audio yang sedang diputar Jarvis (16 kHz), urut sesuai waktu putar.
    pub fn push_reference(&mut self, samples: &[f32]) {
        self.ref_fifo.extend(samples.iter().copied());
    }

    /// Audio mikrofon (16 kHz) → audio dengan gema suara Jarvis sudah dikurangi.
    /// Panjang keluaran bisa berbeda dari masukan (diproses per blok 16 ms).
    pub fn process(&mut self, mic: &[f32]) -> Vec<f32> {
        self.mic_buf.extend_from_slice(mic);
        let mut out = std::mem::take(&mut self.out);
        out.clear();
        while self.mic_buf.len() >= BLOCK {
            let d: Vec<f32> = self.mic_buf.drain(..BLOCK).collect();
            // Referensi dipasangkan dengan mikrofon dalam urutan waktu. Kalau tertinggal
            // jauh (stream speaker tersendat), yang terlalu lama dibuang supaya filter
            // tetap kausal; kalau kurang, berarti speaker belum/tidak memutar apa-apa.
            while self.ref_fifo.len() > BLOCK + MAX_REF_LEAD {
                self.ref_fifo.pop_front();
            }
            let x: Vec<f32> = (0..BLOCK)
                .map(|_| self.ref_fifo.pop_front().unwrap_or(0.0))
                .collect();
            let e = self.block(&x, &d);
            out.extend_from_slice(&e);
        }
        let result = out.clone();
        self.out = out;
        result
    }

    fn block(&mut self, x: &[f32], d: &[f32]) -> Vec<f32> {
        // Spektrum [blok referensi sebelumnya, blok sekarang].
        let mut xf: Vec<Complex32> = self
            .prev_ref
            .iter()
            .chain(x)
            .map(|&v| Complex32::new(v, 0.0))
            .collect();
        self.fft.process(&mut xf);
        self.prev_ref.copy_from_slice(x);
        for (p, c) in self.power.iter_mut().zip(&xf) {
            *p = POWER_SMOOTH * *p + (1.0 - POWER_SMOOTH) * c.norm_sqr();
        }
        self.x_hist.pop_back();
        self.x_hist.push_front(xf);

        // Perkiraan gema: Σ W_k · X_k, ambil separuh akhir (overlap-save).
        let y_spec = &mut self.scratch;
        y_spec.iter_mut().for_each(|c| *c = Complex32::new(0.0, 0.0));
        for (w, xk) in self.weights.iter().zip(&self.x_hist) {
            for ((acc, wv), xv) in y_spec.iter_mut().zip(w).zip(xk) {
                *acc += wv * xv;
            }
        }
        let mut y = y_spec.clone();
        self.ifft.process(&mut y);
        let scale = 1.0 / N as f32;
        let e: Vec<f32> = d
            .iter()
            .zip(&y[BLOCK..])
            .map(|(dv, yv)| dv - yv.re * scale)
            .collect();

        let pd: f32 = d.iter().map(|v| v * v).sum();
        let pe: f32 = e.iter().map(|v| v * v).sum();
        let py: f32 = y[BLOCK..].iter().map(|v| (v.re * scale).powi(2)).sum();
        let px: f32 = x.iter().map(|v| v * v).sum();
        if pd > 1e-6 && px > 1e-6 {
            self.erle = 0.98 * self.erle + 0.02 * (pd / pe.max(1e-9)).min(1e4);
        }

        // Adaptasi berhenti saat referensi hening (tidak ada yang bisa dipelajari) dan saat
        // pengguna bicara bersamaan (mikrofon jauh lebih keras dari perkiraan gema setelah
        // filter terlatih), supaya ucapan pengguna tidak "dipelajari" sebagai gema.
        let converged = self.erle > 2.0;
        let double_talk = converged && pd > 4.0 * py.max(1e-9);
        if px > 1e-7 && !double_talk {
            let mut ef: Vec<Complex32> = std::iter::repeat(0.0)
                .take(BLOCK)
                .chain(e.iter().copied())
                .map(|v| Complex32::new(v, 0.0))
                .collect();
            self.fft.process(&mut ef);
            let floor = self.power.iter().sum::<f32>() / N as f32 * 0.1 + 1e-6;
            let step: Vec<Complex32> = ef
                .iter()
                .zip(&self.power)
                .map(|(ev, p)| ev * (MU / (p * PARTITIONS as f32 + floor)))
                .collect();
            for (w, xk) in self.weights.iter_mut().zip(&self.x_hist) {
                for ((wv, xv), sv) in w.iter_mut().zip(xk).zip(&step) {
                    *wv += xv.conj() * sv;
                }
            }
            // Batasi satu partisi per blok (bergiliran) supaya konvolusinya tetap linear,
            // tanpa biaya membatasi semua partisi setiap kali.
            let c = self.constrain_next;
            self.constrain_next = (c + 1) % PARTITIONS;
            let w = &mut self.weights[c];
            let mut t = w.clone();
            self.ifft.process(&mut t);
            for v in t.iter_mut().skip(BLOCK) {
                *v = Complex32::new(0.0, 0.0);
            }
            for v in t.iter_mut() {
                *v *= scale;
            }
            self.fft.process(&mut t);
            *w = t;
        }
        // Filter yang malah memperbesar sinyal: pakai mikrofon apa adanya untuk blok ini.
        if pe > pd {
            return d.to_vec();
        }
        e
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Derau semu deterministik (tanpa crate rand).
    fn noise(n: usize, seed: u32) -> Vec<f32> {
        let mut s = seed;
        (0..n)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                (s as f32 / u32::MAX as f32) * 2.0 - 1.0
            })
            .collect()
    }

    /// Ruangan tiruan: jeda 40 ms lalu pantulan yang meluruh.
    fn room(x: &[f32]) -> Vec<f32> {
        let taps: Vec<(usize, f32)> = vec![(640, 0.5), (700, -0.25), (900, 0.15), (1500, 0.08)];
        (0..x.len())
            .map(|i| {
                taps.iter()
                    .filter(|(d, _)| i >= *d)
                    .map(|(d, g)| x[i - d] * g)
                    .sum()
            })
            .collect()
    }

    fn power(v: &[f32]) -> f32 {
        v.iter().map(|x| x * x).sum::<f32>() / v.len().max(1) as f32
    }

    #[test]
    fn cancels_echo_of_noise() {
        let x: Vec<f32> = noise(16_000 * 4, 7).iter().map(|v| v * 0.3).collect();
        let d = room(&x);
        let mut aec = Aec::new();
        let mut out = Vec::new();
        for (xc, dc) in x.chunks(160).zip(d.chunks(160)) {
            aec.push_reference(xc);
            out.extend(aec.process(dc));
        }
        // Detik terakhir: gema harus turun jauh (> 20 dB).
        let tail = 16_000;
        let erle = power(&d[d.len() - tail..]) / power(&out[out.len() - tail..]);
        assert!(10.0 * erle.log10() > 20.0, "ERLE {:.1} dB", 10.0 * erle.log10());
    }

    #[test]
    fn keeps_near_end_speech_during_double_talk() {
        let x: Vec<f32> = noise(16_000 * 4, 3).iter().map(|v| v * 0.3).collect();
        let echo = room(&x);
        // Pengguna "bicara" (nada 300 Hz) di detik ke-3.
        let talk: Vec<f32> = (0..x.len())
            .map(|i| {
                if i >= 48_000 {
                    0.3 * (2.0 * std::f32::consts::PI * 300.0 * i as f32 / 16_000.0).sin()
                } else {
                    0.0
                }
            })
            .collect();
        let d: Vec<f32> = echo.iter().zip(&talk).map(|(a, b)| a + b).collect();
        let mut aec = Aec::new();
        let mut out = Vec::new();
        for (xc, dc) in x.chunks(160).zip(d.chunks(160)) {
            aec.push_reference(xc);
            out.extend(aec.process(dc));
        }
        // Ucapan pengguna tetap utuh: daya keluaran ≈ daya nada (bukan ikut terhapus).
        let n = out.len();
        let kept = power(&out[n - 8_000..]) / power(&talk[n - 8_000..n]);
        assert!(kept > 0.7 && kept < 1.4, "rasio {kept:.2}");
    }

    #[test]
    fn passes_mic_through_without_reference() {
        let d = noise(16_000, 9);
        let mut aec = Aec::new();
        let out = aec.process(&d);
        assert_eq!(out.len(), 16_000 / BLOCK * BLOCK);
        assert!((power(&out) / power(&d[..out.len()]) - 1.0).abs() < 1e-3);
    }
}
