//! Deteksi wake word dengan openWakeWord, dijalankan di Rust murni lewat `tract`.
//! Ada juga model "Hey Jarvis v2 (BETA)" dari LiveKit WakeWord: satu model streaming
//! yang menerima audio mentah 80 ms per langkah dan menyimpan state sendiri (lihat `V2`).
//!
//! Alurnya mengikuti openWakeWord (`AudioFeatures` di utils.py):
//! setiap 80 ms audio (1280 sampel, 16 kHz) dibuat 8 frame mel-spectrogram,
//! 76 frame mel terakhir diubah jadi satu embedding 96 dimensi, lalu
//! 16 embedding terakhir (sekitar 1,3 detik) dinilai oleh model kata.
//! Biayanya kecil dan tetap, jauh di bawah Whisper, jadi aman berjalan terus.
//!
//! Dua tahap: tahap pertama adalah gerbang suara yang nyaris gratis (energi audio
//! dibanding derau latar). Mel-spectrogram (murah, ~0,05 ms) tetap dihitung setiap
//! 80 ms, tetapi model embedding (bagian termahal, ~2 ms) dan model kata baru jalan
//! saat ada bunyi yang menonjol. Begitu gerbang terbuka, embedding untuk potongan
//! yang tadi dilewati dihitung dari mel yang disimpan, jadi awal kata tidak hilang
//! dan akurasinya sama dengan menilai terus-menerus.

use std::collections::VecDeque;
use std::path::Path;
use tract_onnx::prelude::*;

type Plan = Arc<TypedRunnableModel>;

const CHUNK: usize = 1280;
const MEL_CONTEXT: usize = 160 * 3;
const MEL_WINDOW: usize = 76;
const MEL_STEP: usize = 8;
const FEATURES: usize = 16;
const EMBED_DIM: usize = 96;
/// Jangan menilai sampai buffer fitur terisi audio asli (16 × 80 ms).
const WARMUP_CHUNKS: usize = FEATURES;
/// Mel yang disimpan: cukup untuk menghitung ulang 16 embedding terakhir.
const MEL_KEEP: usize = MEL_WINDOW + MEL_STEP * (FEATURES - 1);

/// Tahap pertama: buka hanya saat ada bunyi yang jelas di atas derau latar.
#[derive(Debug, Clone)]
pub struct VoiceGate {
    floor: f32,
    hold: usize,
}

impl Default for VoiceGate {
    fn default() -> Self {
        Self {
            floor: f32::MAX,
            hold: 0,
        }
    }
}

impl VoiceGate {
    /// Bunyi minimal 6 dB di atas derau latar.
    const RATIO: f32 = 2.0;
    /// Di bawah ini (≈ -56 dBFS) dianggap hening.
    const ABS_MIN: f32 = 0.0015;
    /// Tetap terbuka 1,6 detik setelah bunyi terakhir (jeda antar kata).
    const HOLD: usize = 20;

    /// RMS satu potongan 80 ms (-1..1). True = jalankan tahap kedua.
    pub fn update(&mut self, rms: f32) -> bool {
        if rms < self.floor {
            self.floor = rms.max(1e-5);
        } else {
            // Naik pelan (~1 dB/detik), supaya derau yang menetap (kipas) ikut jadi latar.
            self.floor *= 1.01;
        }
        if rms > Self::ABS_MIN && rms > self.floor * Self::RATIO {
            self.hold = Self::HOLD;
        } else if self.hold > 0 {
            self.hold -= 1;
        }
        self.hold > 0
    }

    /// Paksa terbuka sebentar.
    pub fn open(&mut self) {
        self.hold = Self::HOLD;
    }
}

/// Model streaming LiveKit WakeWord v2: satu file ONNX, masukan `chunk` (1, 1280) audio
/// 16 kHz (-1..1) ditambah tensor state yang disuapkan balik tiap langkah. Urutan
/// keluaran: `score` lalu state baru, searah dengan urutan masukan state.
struct V2 {
    plan: Plan,
    /// State saat ini, urutan sama dengan masukan model setelah `chunk`.
    state: Vec<Tensor>,
    /// State setelah pemanasan pada keheningan (awal tiap aliran, seperti saat pelatihan).
    warm: Vec<Tensor>,
    /// Potongan terakhir yang dilewati saat gerbang tertutup, diputar ulang saat terbuka.
    recent: VecDeque<Vec<f32>>,
    /// True kalau state sudah berisi audio terkini (gerbang terbuka tanpa jeda).
    live: bool,
}

/// Pemanasan 25 langkah keheningan (2 detik), sama dengan klien resmi LiveKit.
const V2_WARMUP: usize = 25;

impl V2 {
    fn load(path: &Path) -> Result<Self, String> {
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let err = |e: &dyn std::fmt::Display| {
            crate::i18n::trf(
                "model_load_failed",
                &[("name", &name), ("detail", &e.to_string())],
            )
        };
        let plan = tract_onnx::onnx()
            .model_for_path(path)
            .and_then(|m| m.into_optimized())
            .and_then(|m| m.into_runnable())
            .map_err(|e| err(&e))?;
        let model = plan.model();
        let inputs = model.input_outlets().map_err(|e| err(&e))?.len();
        if inputs < 2 {
            return Err(err(&"bukan model streaming LiveKit v2"));
        }
        let mut state = Vec::with_capacity(inputs - 1);
        for i in 1..inputs {
            let fact = model.input_fact(i).map_err(|e| err(&e))?;
            let shape = fact
                .shape
                .as_concrete()
                .ok_or_else(|| err(&"state tanpa bentuk tetap"))?;
            state.push(Tensor::zero_dt(fact.datum_type, shape).map_err(|e| err(&e))?);
        }
        let mut v2 = Self {
            plan,
            state,
            warm: Vec::new(),
            recent: VecDeque::new(),
            live: true,
        };
        let silence = vec![0.0f32; CHUNK];
        for _ in 0..V2_WARMUP {
            v2.step(&silence)?;
        }
        v2.warm = v2.state.clone();
        Ok(v2)
    }

    /// Satu langkah 80 ms; mengembalikan skor 0..1.
    fn step(&mut self, chunk: &[f32]) -> Result<f32, String> {
        let audio = tract_ndarray::Array2::from_shape_vec((1, chunk.len()), chunk.to_vec())
            .map_err(|e| e.to_string())?;
        let mut inputs: TVec<TValue> = tvec!(Tensor::from(audio).into());
        inputs.extend(self.state.iter().map(|t| t.clone().into()));
        let out = self.plan.run(inputs).map_err(|e| e.to_string())?;
        if out.len() != self.state.len() + 1 {
            return Err("keluaran model v2 tidak sesuai".into());
        }
        let score = out[0]
            .to_plain_array_view::<f32>()
            .ok()
            .and_then(|a| a.iter().next().copied())
            .unwrap_or(0.0);
        for (dst, src) in self.state.iter_mut().zip(out.iter().skip(1)) {
            *dst = src.clone().into_tensor();
        }
        Ok(score)
    }

    /// Kembali ke state hangat (lupakan audio yang sudah didengar).
    fn reset(&mut self) {
        self.state = self.warm.clone();
    }
}

pub struct WakeWord {
    mel: Option<Plan>,
    embed: Option<Plan>,
    word: Option<Plan>,
    /// Model LiveKit v2; kalau ada, jalur openWakeWord di atas tidak dipakai.
    v2: Option<V2>,
    threshold: f32,
    /// Ambang dinaikkan sedikit (saat mendengar barge-in selagi Jarvis bicara).
    strict: bool,
    raw: VecDeque<f32>,
    pending: Vec<f32>,
    mels: VecDeque<[f32; 32]>,
    feats: VecDeque<[f32; EMBED_DIM]>,
    chunks_seen: usize,
    gate: VoiceGate,
    /// False = tahap kedua selalu jalan (untuk membandingkan di tes).
    gated: bool,
    /// Potongan yang embedding-nya dilewati selama gerbang tertutup.
    stale: usize,
    /// Jumlah embedding yang benar-benar dihitung (untuk mengukur penghematan).
    embeds: u64,
    /// Setelah terdeteksi, abaikan beberapa penilaian agar satu ucapan = satu deteksi.
    cooldown: usize,
    last_score: f32,
}

fn load(path: &Path, shape: &[usize]) -> Result<Plan, String> {
    let name = path
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .to_string();
    tract_onnx::onnx()
        .model_for_path(path)
        .and_then(|m| m.with_input_fact(0, f32::fact(shape).into()))
        .and_then(|m| m.into_optimized())
        .and_then(|m| m.into_runnable())
        .map_err(|e| {
            crate::i18n::trf(
                "model_load_failed",
                &[("name", &name), ("detail", &e.to_string())],
            )
        })
}

impl WakeWord {
    /// `threshold` 0..1; openWakeWord menyarankan 0,5.
    pub fn load(mel: &Path, embed: &Path, word: &Path, threshold: f32) -> Result<Self, String> {
        Ok(Self::new(
            Some(load(mel, &[1, CHUNK + MEL_CONTEXT])?),
            Some(load(embed, &[1, MEL_WINDOW, 32, 1])?),
            Some(load(word, &[1, FEATURES, EMBED_DIM])?),
            None,
            threshold,
        ))
    }

    /// Model streaming LiveKit WakeWord v2 (satu file ONNX). Ambang 0,5 setara sekitar
    /// 0,5 alarm palsu per jam menurut LiveKit.
    pub fn load_v2(word: &Path, threshold: f32) -> Result<Self, String> {
        Ok(Self::new(
            None,
            None,
            None,
            Some(V2::load(word)?),
            threshold,
        ))
    }

    fn new(
        mel: Option<Plan>,
        embed: Option<Plan>,
        word: Option<Plan>,
        v2: Option<V2>,
        threshold: f32,
    ) -> Self {
        Self {
            mel,
            embed,
            word,
            v2,
            threshold,
            strict: false,
            raw: VecDeque::from(vec![0.0; CHUNK + MEL_CONTEXT]),
            pending: Vec::new(),
            // openWakeWord mengisi awal buffer mel dengan 1.
            mels: VecDeque::from(vec![[1.0; 32]; MEL_WINDOW]),
            feats: VecDeque::from(vec![[0.0; EMBED_DIM]; FEATURES]),
            chunks_seen: 0,
            gate: VoiceGate::default(),
            gated: true,
            stale: 0,
            embeds: 0,
            cooldown: 0,
            last_score: 0.0,
        }
    }

    pub fn last_score(&self) -> f32 {
        self.last_score
    }

    /// (potongan 80 ms yang masuk, embedding yang dihitung): penghematan tahap pertama.
    pub fn stats(&self) -> (u64, u64) {
        (self.chunks_seen as u64, self.embeds)
    }

    /// Ambang lebih tinggi selama Jarvis bicara: sisa gema yang lolos peredam
    /// tidak boleh memicu barge-in palsu.
    pub fn set_strict(&mut self, strict: bool) {
        self.strict = strict;
    }

    fn effective_threshold(&self) -> f32 {
        if self.strict {
            (self.threshold + 0.1).min(0.95)
        } else {
            self.threshold
        }
    }

    /// Paksa tahap kedua aktif sebentar (mis. mendengar barge-in selagi Jarvis bicara,
    /// saat suara Jarvis sendiri sudah diredam dan derau latarnya berubah).
    pub fn force_open(&mut self) {
        self.gate.open();
    }

    /// Masukkan audio 16 kHz mono (-1..1). True jika wake word baru saja terdengar.
    pub fn push(&mut self, audio: &[f32]) -> Result<bool, String> {
        self.pending.extend_from_slice(audio);
        let mut detected = false;
        while self.pending.len() >= CHUNK {
            let chunk: Vec<f32> = self.pending.drain(..CHUNK).collect();
            if self.process(&chunk)? {
                detected = true;
            }
        }
        Ok(detected)
    }

    /// Jalur model v2: gerbang suara yang sama, tetapi karena modelnya punya state,
    /// potongan yang dilewati disimpan dan diputar ulang dari state hangat saat gerbang
    /// terbuka, jadi awal kata tidak hilang.
    fn process_v2(&mut self, chunk: &[f32]) -> Result<bool, String> {
        let rms = (chunk.iter().map(|x| x * x).sum::<f32>() / chunk.len() as f32).sqrt();
        let open = self.gate.update(rms) || !self.gated;
        self.chunks_seen += 1;
        if self.cooldown > 0 {
            self.cooldown -= 1;
        }
        let Some(v2) = self.v2.as_mut() else {
            return Ok(false);
        };
        if !open {
            v2.recent.push_back(chunk.to_vec());
            while v2.recent.len() > FEATURES {
                v2.recent.pop_front();
            }
            v2.live = false;
            self.last_score = 0.0;
            return Ok(false);
        }
        let mut best = 0.0f32;
        if !v2.live {
            v2.reset();
            while let Some(old) = v2.recent.pop_front() {
                best = best.max(v2.step(&old)?);
            }
            v2.live = true;
        }
        best = best.max(v2.step(chunk)?);
        self.last_score = best;
        // V2::load sudah menjalankan 25 langkah hening, jadi tidak ada jeda pemanasan lagi
        // di sini: frasa yang diucapkan tepat setelah stream mulai tetap bisa terdeteksi.
        if self.cooldown > 0 {
            return Ok(false);
        }
        if best >= self.effective_threshold() {
            self.cooldown = 12; // ~1 detik
            if let Some(v2) = self.v2.as_mut() {
                v2.reset(); // seperti klien resmi: mulai bersih setelah deteksi
            }
            return Ok(true);
        }
        Ok(false)
    }

    fn process(&mut self, chunk: &[f32]) -> Result<bool, String> {
        if self.v2.is_some() {
            return self.process_v2(chunk);
        }
        // Model dilatih dengan sampel int16, jadi skalakan ke rentang itu.
        for &s in chunk {
            self.raw.push_back(s.clamp(-1.0, 1.0) * 32767.0);
            self.raw.pop_front();
        }

        // 1. Mel-spectrogram dari 1280 + 480 sampel terakhir → 8 frame.
        let input: Vec<f32> = self.raw.iter().copied().collect();
        let mel_in = tract_ndarray::Array2::from_shape_vec((1, input.len()), input)
            .map_err(|e| e.to_string())?;
        let out = self
            .mel
            .as_ref()
            .ok_or("model mel tidak ada")?
            .run(tvec!(Tensor::from(mel_in).into()))
            .map_err(|e| e.to_string())?;
        let mel = out[0]
            .to_plain_array_view::<f32>()
            .map_err(|e| e.to_string())?;
        for frame in mel.as_slice().unwrap_or(&[]).chunks_exact(32) {
            let mut row = [0.0f32; 32];
            for (dst, src) in row.iter_mut().zip(frame) {
                *dst = src / 10.0 + 2.0;
            }
            self.mels.push_back(row);
        }
        while self.mels.len() > MEL_KEEP {
            self.mels.pop_front();
        }

        // Tahap 1: gerbang suara. Saat tertutup, embedding dan model kata dilewati.
        let rms = (chunk.iter().map(|x| x * x).sum::<f32>() / chunk.len() as f32).sqrt();
        let open = self.gate.update(rms) || !self.gated;
        self.chunks_seen += 1;
        if self.cooldown > 0 {
            self.cooldown -= 1;
        }
        if !open {
            self.stale = (self.stale + 1).min(FEATURES);
            self.last_score = 0.0;
            return Ok(false);
        }

        // 2. Embedding dari 76 frame mel terakhir. Potongan yang tadi dilewati dihitung
        //    dulu dari mel yang disimpan, urut dari yang paling lama.
        let stale = std::mem::take(&mut self.stale);
        for back in (0..=stale).rev() {
            let end = match self.mels.len().checked_sub(back * MEL_STEP) {
                Some(e) if e >= MEL_WINDOW => e,
                _ => continue,
            };
            let feat = self.embed(end)?;
            self.feats.push_back(feat);
            self.feats.pop_front();
        }

        // 3. Nilai kata dari 16 embedding terakhir.
        if self.chunks_seen < WARMUP_CHUNKS {
            return Ok(false);
        }
        let flat: Vec<f32> = self.feats.iter().flatten().copied().collect();
        let word_in = tract_ndarray::Array3::from_shape_vec((1, FEATURES, EMBED_DIM), flat)
            .map_err(|e| e.to_string())?;
        let out = self
            .word
            .as_ref()
            .ok_or("model kata tidak ada")?
            .run(tvec!(Tensor::from(word_in).into()))
            .map_err(|e| e.to_string())?;
        let score = out[0]
            .to_plain_array_view::<f32>()
            .ok()
            .and_then(|a| a.iter().next().copied())
            .unwrap_or(0.0);
        self.last_score = score;

        if self.cooldown > 0 {
            return Ok(false);
        }
        if score >= self.effective_threshold() {
            self.cooldown = 12; // ~1 detik
            return Ok(true);
        }
        Ok(false)
    }

    /// Embedding 96 dimensi dari 76 frame mel yang berakhir di indeks `end`.
    fn embed(&mut self, end: usize) -> Result<[f32; EMBED_DIM], String> {
        self.embeds += 1;
        let flat: Vec<f32> = self
            .mels
            .range(end - MEL_WINDOW..end)
            .flatten()
            .copied()
            .collect();
        let emb_in = tract_ndarray::Array4::from_shape_vec((1, MEL_WINDOW, 32, 1), flat)
            .map_err(|e| e.to_string())?;
        let out = self
            .embed
            .as_ref()
            .ok_or("model embedding tidak ada")?
            .run(tvec!(Tensor::from(emb_in).into()))
            .map_err(|e| e.to_string())?;
        let emb = out[0]
            .to_plain_array_view::<f32>()
            .map_err(|e| e.to_string())?;
        let mut feat = [0.0f32; EMBED_DIM];
        for (dst, src) in feat.iter_mut().zip(emb.iter()) {
            *dst = *src;
        }
        Ok(feat)
    }
}

/// Sensitivitas 1..=10 dari pengaturan → ambang skor (tinggi = lebih mudah terpicu).
pub fn threshold_for(sensitivity: u8) -> f32 {
    0.75 - (sensitivity.clamp(1, 10) as f32 - 1.0) * 0.055
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn gate_ignores_steady_noise_and_opens_on_speech() {
        let mut g = VoiceGate::default();
        // Kipas yang stabil: setelah beberapa saat gerbang tertutup.
        for _ in 0..40 {
            g.update(0.01);
        }
        assert!(!g.update(0.01));
        // Ucapan 4× lebih keras dari derau: terbuka, lalu bertahan sebentar.
        assert!(g.update(0.04));
        for _ in 0..VoiceGate::HOLD - 1 {
            assert!(g.update(0.01));
        }
        assert!(!g.update(0.01));
        // Hening total tidak pernah membuka gerbang.
        let mut g = VoiceGate::default();
        assert!((0..50).all(|_| !g.update(0.0005)));
    }

    #[test]
    fn threshold_range() {
        assert!((threshold_for(1) - 0.75).abs() < 1e-6);
        assert!((threshold_for(6) - 0.475).abs() < 1e-6);
        assert!(threshold_for(10) > 0.2);
    }

    /// Uji dengan model asli: `JARVIS_OWW_DIR` berisi melspectrogram.onnx,
    /// embedding_model.onnx, dan model kata; `JARVIS_OWW_WORD` nama file model kata;
    /// `JARVIS_OWW_WAV` rekaman 16 kHz mono (f32 mentah, little endian).
    #[test]
    #[ignore]
    fn real_models() {
        let dir = PathBuf::from(std::env::var("JARVIS_OWW_DIR").unwrap());
        let word = std::env::var("JARVIS_OWW_WORD").unwrap();
        let raw = std::fs::read(std::env::var("JARVIS_OWW_WAV").unwrap()).unwrap();
        let audio: Vec<f32> = raw
            .chunks_exact(4)
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        for gated in [false, true] {
            let mut ww = WakeWord::load(
                &dir.join("melspectrogram.onnx"),
                &dir.join("embedding_model.onnx"),
                &dir.join(&word),
                0.5,
            )
            .unwrap();
            ww.gated = gated;
            let mut max = 0.0f32;
            let mut hits = Vec::new();
            let started = std::time::Instant::now();
            for (i, c) in audio.chunks(CHUNK).enumerate() {
                if ww.push(c).unwrap() {
                    hits.push(i as f32 * 0.08);
                }
                max = max.max(ww.last_score());
            }
            let (chunks, embeds) = ww.stats();
            println!(
                "gerbang {gated}: skor maks {max:.4}, deteksi di {hits:?} dtk, embedding {embeds}/{chunks}, {:?}",
                started.elapsed()
            );
        }
    }

    /// Model v2 asli (`JARVIS_V2_MODEL` = path hey_jarvis.onnx): harus termuat, hening dan
    /// derau tidak memicu, dan jalur gerbang tidak mengubah hasil pada audio yang sama.
    #[test]
    #[ignore]
    fn real_v2_model() {
        let path = PathBuf::from(std::env::var("JARVIS_V2_MODEL").unwrap());
        let mut audio = vec![0.0f32; CHUNK * 20];
        audio.extend((0..CHUNK * 40).map(|i| ((i * 7919 % 2003) as f32 / 2003.0 - 0.5) * 0.05));
        for gated in [false, true] {
            let mut ww = WakeWord::load_v2(&path, 0.5).unwrap();
            ww.gated = gated;
            let mut max = 0.0f32;
            let started = std::time::Instant::now();
            for c in audio.chunks(CHUNK) {
                assert!(!ww.push(c).unwrap(), "derau tidak boleh memicu");
                max = max.max(ww.last_score());
            }
            println!(
                "v2 gerbang {gated}: skor maks {max:.4}, {:?}",
                started.elapsed()
            );
            assert!(max < 0.5);
        }
    }
}
