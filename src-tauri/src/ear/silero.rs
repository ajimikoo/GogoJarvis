//! Silero VAD v5 lewat `tract` (Rust murni, tanpa onnxruntime).
//!
//! Model kecil (~2 MB) yang menilai tiap 32 ms audio: "ini suara manusia atau bukan".
//! Jauh lebih tahan terhadap kipas, ketikan keyboard, dan musik dibanding VAD energi.
//! Seperti contoh resmi Silero, setiap potongan 512 sampel diberi 64 sampel konteks
//! dari potongan sebelumnya, dan state LSTM dibawa dari satu potongan ke berikutnya.

use std::path::Path;
use tract_onnx::prelude::*;

type Plan = Arc<TypedRunnableModel>;

/// 32 ms pada 16 kHz.
pub const CHUNK: usize = 512;
const CONTEXT: usize = 64;

pub struct Silero {
    plan: Plan,
    state: Tensor,
    context: Vec<f32>,
    sr: Tensor,
}

impl Silero {
    pub fn load(path: &Path) -> Result<Self, String> {
        let plan = tract_onnx::onnx()
            .model_for_path(path)
            .and_then(|m| m.with_input_fact(0, f32::fact([1, CHUNK + CONTEXT]).into()))
            .and_then(|m| m.with_input_fact(1, f32::fact([2, 1, 128]).into()))
            // Sample rate dibuat konstan supaya cabang 8 kHz di dalam model dibuang saat optimasi.
            .and_then(|m| m.with_input_fact(2, Tensor::from(16_000i64).into()))
            .and_then(|m| m.into_optimized())
            .and_then(|m| m.into_runnable())
            .map_err(|e| {
                crate::i18n::trf(
                    "model_load_failed",
                    &[("name", "Silero VAD"), ("detail", &e.to_string())],
                )
            })?;
        Self::with_plan(plan)
    }

    fn with_plan(plan: Plan) -> Result<Self, String> {
        Ok(Self {
            plan,
            state: Tensor::zero::<f32>(&[2, 1, 128]).map_err(|e| e.to_string())?,
            context: vec![0.0; CONTEXT],
            sr: Tensor::from(16_000i64),
        })
    }

    /// Salinan dengan state kosong; model yang sudah dioptimasi dipakai bersama.
    pub fn fresh(&self) -> Self {
        Self::with_plan(self.plan.clone()).expect("tensor nol selalu bisa dibuat")
    }

    pub fn reset(&mut self) {
        if let Ok(z) = Tensor::zero::<f32>(&[2, 1, 128]) {
            self.state = z;
        }
        self.context.iter_mut().for_each(|x| *x = 0.0);
    }

    /// Peluang ada ucapan (0..1) untuk tepat 512 sampel 16 kHz.
    pub fn prob(&mut self, chunk: &[f32]) -> Result<f32, String> {
        debug_assert_eq!(chunk.len(), CHUNK);
        let mut input = Vec::with_capacity(CHUNK + CONTEXT);
        input.extend_from_slice(&self.context);
        input.extend_from_slice(chunk);
        self.context.copy_from_slice(&chunk[CHUNK - CONTEXT..]);
        let input = tract_ndarray::Array2::from_shape_vec((1, CHUNK + CONTEXT), input)
            .map_err(|e| e.to_string())?;
        let out = self
            .plan
            .run(tvec!(
                Tensor::from(input).into(),
                self.state.clone().into(),
                self.sr.clone().into()
            ))
            .map_err(|e| e.to_string())?;
        let p = out[0]
            .to_plain_array_view::<f32>()
            .ok()
            .and_then(|a| a.iter().next().copied())
            .unwrap_or(0.0);
        if let Some(s) = out.get(1) {
            self.state = s.clone().into_tensor();
        }
        Ok(p)
    }
}

/// Sensitivitas 1..=10 → ambang peluang ucapan (tinggi = lebih mudah terpicu).
pub fn threshold_for(sensitivity: u8) -> f32 {
    0.65 - (sensitivity.clamp(1, 10) as f32 - 1.0) * 0.04
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn threshold_range() {
        assert!((threshold_for(1) - 0.65).abs() < 1e-6);
        assert!((threshold_for(6) - 0.45).abs() < 1e-6);
        assert!(threshold_for(10) > 0.25);
    }

    /// Uji dengan model asli: `JARVIS_SILERO` = path silero_vad.onnx.
    #[test]
    #[ignore]
    fn real_model_silence_is_not_speech() {
        let path = std::env::var("JARVIS_SILERO").unwrap();
        let mut s = Silero::load(Path::new(&path)).unwrap();
        let silence = vec![0.0f32; CHUNK];
        for _ in 0..20 {
            assert!(s.prob(&silence).unwrap() < 0.2);
        }
    }
}
