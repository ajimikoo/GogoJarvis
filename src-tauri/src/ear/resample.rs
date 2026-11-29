//! Ubah audio mikrofon (berapa pun sample rate dan jumlah kanalnya) menjadi
//! mono 16 kHz, format yang dibutuhkan Whisper.

pub const TARGET_RATE: u32 = 16_000;

/// Penyesuai sample rate bertahap: menyimpan posisi pecahan antar potongan,
/// jadi potongan audio dari callback bisa diproses satu per satu.
pub struct Resampler {
    step: f64,
    pos: f64,
    prev: f32,
    /// Panjang rata-rata bergerak sebagai filter low-pass sederhana sebelum menurunkan rate.
    smooth: usize,
    history: Vec<f32>,
}

impl Resampler {
    pub fn new(source_rate: u32) -> Self {
        let step = source_rate as f64 / TARGET_RATE as f64;
        Self {
            step,
            pos: 0.0,
            prev: 0.0,
            smooth: step.floor().max(1.0) as usize,
            history: Vec::new(),
        }
    }

    /// `input` sudah mono. Mengembalikan sampel 16 kHz.
    pub fn process(&mut self, input: &[f32]) -> Vec<f32> {
        // Low-pass: rata-rata `smooth` sampel terakhir.
        let filtered: Vec<f32> = if self.smooth > 1 {
            let mut out = Vec::with_capacity(input.len());
            for &s in input {
                self.history.push(s);
                if self.history.len() > self.smooth {
                    self.history.remove(0);
                }
                out.push(self.history.iter().sum::<f32>() / self.history.len() as f32);
            }
            out
        } else {
            input.to_vec()
        };

        let n = filtered.len() as f64;
        let mut out = Vec::with_capacity((n / self.step) as usize + 1);
        // `pos` relatif terhadap awal potongan ini; indeks -1 = sampel terakhir
        // potongan sebelumnya (`prev`).
        while self.pos < n - 1.0 {
            let i = self.pos.floor() as isize;
            let frac = (self.pos - i as f64) as f32;
            let a = if i < 0 {
                self.prev
            } else {
                filtered[i as usize]
            };
            let b = filtered[(i + 1) as usize];
            out.push(a + (b - a) * frac);
            self.pos += self.step;
        }
        if let Some(&last) = filtered.last() {
            self.prev = last;
        }
        self.pos -= filtered.len() as f64;
        out
    }
}

/// Gabungkan beberapa kanal menjadi mono.
pub fn to_mono(data: &[f32], channels: usize) -> Vec<f32> {
    if channels <= 1 {
        return data.to_vec();
    }
    data.chunks(channels)
        .map(|frame| frame.iter().sum::<f32>() / frame.len() as f32)
        .collect()
}

/// Naikkan volume segmen ucapan yang pelan sebelum dikirim ke STT agar suara yang agak
/// jauh/pelan tetap terbaca jelas, dengan batas penguatan supaya derau diam tidak meledak.
pub fn normalize_speech(audio: &[f32]) -> Vec<f32> {
    const TARGET_PEAK: f32 = 0.7;
    const MAX_GAIN: f32 = 12.0;
    const MIN_PEAK: f32 = 0.005;
    let peak = audio.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    if !(MIN_PEAK..TARGET_PEAK).contains(&peak) {
        return audio.to_vec();
    }
    let gain = (TARGET_PEAK / peak).min(MAX_GAIN);
    audio.iter().map(|&s| (s * gain).clamp(-1.0, 1.0)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn length_matches_ratio() {
        for rate in [16_000u32, 44_100, 48_000] {
            let mut r = Resampler::new(rate);
            let mut total = 0;
            // 1 detik dalam potongan 10 ms
            for _ in 0..100 {
                total += r.process(&vec![0.1; (rate / 100) as usize]).len();
            }
            assert!((total as i64 - 16_000).abs() <= 2, "rate {rate}: {total}");
        }
    }

    #[test]
    fn keeps_low_frequency_sine() {
        let rate = 48_000;
        let input: Vec<f32> = (0..rate)
            .map(|i| (i as f32 / rate as f32 * 2.0 * std::f32::consts::PI * 200.0).sin())
            .collect();
        let out = Resampler::new(rate).process(&input);
        let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(peak > 0.9, "peak {peak}");
    }

    #[test]
    fn mono_mix() {
        assert_eq!(to_mono(&[1.0, 0.0, 0.5, 0.5], 2), vec![0.5, 0.5]);
    }

    #[test]
    fn normalizes_quiet_speech_without_boosting_silence() {
        let quiet = vec![0.05, -0.05, 0.02];
        let boosted = normalize_speech(&quiet);
        let peak = boosted.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!((peak - 0.6).abs() < 1e-5, "peak {peak}");

        let silence = vec![0.001, -0.001];
        assert_eq!(normalize_speech(&silence), silence);

        let loud = vec![0.8, -0.4];
        assert_eq!(normalize_speech(&loud), loud);
    }
}
