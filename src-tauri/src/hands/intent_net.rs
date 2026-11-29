//! Jaringan saraf mini untuk menebak jenis perintah, terinspirasi pendekatan Olivia
//! (kantong kata → satu lapisan tersembunyi → softmax), ditulis sendiri tanpa library.
//!
//! File ini juga dipakai `build.rs` (lewat `#[path]`), jadi hanya boleh memakai `std`.
//! Model dilatih saat build dari `data/skills/*.txt` dan ikut tertanam di aplikasi:
//! tidak ada file yang diunduh, dan menebak satu kalimat butuh jauh di bawah 1 ms.

/// Partikel dan akhiran yang dilepas (urutan penting: partikel dulu).
const PARTICLES: &[&str] = &["nya", "lah", "kah", "pun"];
const SUFFIXES: &[&str] = &["kan", "in"];

/// Pemotong imbuhan bahasa Indonesia yang sederhana: "naikkan", "naikin", "dinaikin" →
/// "naik"; "suaranya" → "suara". Sengaja tidak menyentuh "ke-…-an" ("kegedean" = terlalu
/// besar, artinya berlawanan dengan "gedein") dan "me-" (perubahan bunyinya rumit).
pub fn stem(word: &str) -> String {
    let mut w = word;
    let len = |s: &str| s.chars().count();
    for p in PARTICLES {
        if let Some(rest) = w.strip_suffix(p) {
            if len(rest) >= 4 {
                w = rest;
                break;
            }
        }
    }
    for s in SUFFIXES {
        if let Some(rest) = w.strip_suffix(s) {
            if len(rest) >= 4 {
                w = rest;
                break;
            }
        }
    }
    if let Some(rest) = w.strip_prefix("di") {
        if len(rest) >= 4 {
            w = rest;
        }
    }
    w.to_string()
}

/// Huruf kecil, pecah per kata (huruf/angka; tanda kutip tunggal ikut kata), lalu stem.
pub fn tokens(text: &str) -> Vec<String> {
    text.to_lowercase()
        .split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .map(|w| w.trim_matches('\''))
        .filter(|w| !w.is_empty())
        .map(stem)
        .collect()
}

/// Baca format data: baris `[label]` lalu satu contoh per baris, `#` = komentar.
/// `label` default dipakai untuk file per perintah (nama file = label).
pub fn parse_examples(text: &str, label: &str) -> Vec<(String, String)> {
    let mut current = label.to_string();
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(l) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            current = l.trim().to_string();
            continue;
        }
        out.push((current.clone(), line.to_string()));
    }
    out
}

pub struct Config {
    pub hidden: usize,
    pub epochs: usize,
    pub rate: f32,
    /// Peluang tiap kata dibuang saat latihan, supaya model tahan kata tambahan/hilang.
    pub dropout: f32,
    pub seed: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            hidden: 32,
            epochs: 160,
            rate: 0.08,
            dropout: 0.2,
            seed: 0x6a61_7276_6973,
        }
    }
}

/// Acak deterministik (xorshift64*): hasil latihan selalu sama di semua mesin.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }
    fn unit(&mut self) -> f32 {
        (self.next() >> 40) as f32 / (1u64 << 24) as f32
    }
}

/// Hasil tebakan untuk satu kalimat.
#[derive(Debug, Clone, PartialEq)]
pub struct Guess {
    pub label: String,
    /// Peluang softmax label teratas (0..1).
    pub confidence: f32,
    /// Porsi kata kalimat yang dikenal model (0..1). Kalimat dengan banyak kata asing
    /// kemungkinan bukan perintah (judul lagu, pertanyaan bebas).
    pub known: f32,
}

/// Bobot disimpan 8-bit (skala per matriks) supaya model cuma puluhan KB.
pub struct Model {
    pub labels: Vec<String>,
    /// Kata dasar terurut, untuk pencarian biner.
    pub vocab: Vec<String>,
    hidden: usize,
    w1: Vec<f32>,
    b1: Vec<f32>,
    w2: Vec<f32>,
    b2: Vec<f32>,
}

impl Model {
    fn features(&self, text: &str) -> (Vec<usize>, usize) {
        let toks = tokens(text);
        let total = toks.len();
        let mut idx: Vec<usize> = toks
            .iter()
            .filter_map(|t| self.vocab.binary_search(t).ok())
            .collect();
        idx.sort_unstable();
        idx.dedup();
        (idx, total)
    }

    fn forward(&self, idx: &[usize]) -> (Vec<f32>, Vec<f32>) {
        let scale = if idx.is_empty() {
            0.0
        } else {
            1.0 / (idx.len() as f32).sqrt()
        };
        let mut h = self.b1.clone();
        for &i in idx {
            let row = &self.w1[i * self.hidden..(i + 1) * self.hidden];
            for (hj, w) in h.iter_mut().zip(row) {
                *hj += w * scale;
            }
        }
        for hj in h.iter_mut() {
            *hj = hj.tanh();
        }
        let c = self.labels.len();
        let mut out = self.b2.clone();
        for (j, hj) in h.iter().enumerate() {
            let row = &self.w2[j * c..(j + 1) * c];
            for (o, w) in out.iter_mut().zip(row) {
                *o += w * hj;
            }
        }
        softmax(&mut out);
        (h, out)
    }

    /// Tebak label kalimat. `None` kalau tidak ada satu kata pun yang dikenal.
    pub fn predict(&self, text: &str) -> Option<Guess> {
        let (idx, total) = self.features(text);
        if idx.is_empty() {
            return None;
        }
        let known = self.known_ratio(text, total);
        let (_, p) = self.forward(&idx);
        let (best, conf) =
            p.iter().enumerate().fold(
                (0, f32::MIN),
                |acc, (i, &v)| if v > acc.1 { (i, v) } else { acc },
            );
        Some(Guess {
            label: self.labels[best].clone(),
            confidence: conf,
            known,
        })
    }

    fn known_ratio(&self, text: &str, total: usize) -> f32 {
        if total == 0 {
            return 0.0;
        }
        let hits = tokens(text)
            .iter()
            .filter(|t| self.vocab.binary_search(t).is_ok())
            .count();
        hits as f32 / total as f32
    }

    /// Latih dari pasangan (label, kalimat). Label diurutkan supaya hasil stabil.
    pub fn train(samples: &[(String, String)], cfg: &Config) -> Model {
        let mut labels: Vec<String> = samples.iter().map(|(l, _)| l.clone()).collect();
        labels.sort();
        labels.dedup();
        let mut vocab: Vec<String> = samples.iter().flat_map(|(_, t)| tokens(t)).collect();
        vocab.sort();
        vocab.dedup();
        let (v, h, c) = (vocab.len(), cfg.hidden, labels.len());
        let mut rng = Rng(cfg.seed | 1);
        let mut init = |n: usize, fan_in: usize| -> Vec<f32> {
            let s = (1.0 / fan_in as f32).sqrt();
            (0..n).map(|_| (rng.unit() * 2.0 - 1.0) * s).collect()
        };
        let mut m = Model {
            w1: init(v * h, 4),
            b1: vec![0.0; h],
            w2: init(h * c, h),
            b2: vec![0.0; c],
            labels,
            vocab,
            hidden: h,
        };
        let data: Vec<(Vec<usize>, usize)> = samples
            .iter()
            .map(|(l, t)| {
                let (idx, _) = m.features(t);
                (idx, m.labels.binary_search(l).unwrap())
            })
            .collect();
        let mut order: Vec<usize> = (0..data.len()).collect();
        let mut rng = Rng(cfg.seed.rotate_left(17) | 1);
        for epoch in 0..cfg.epochs {
            for i in (1..order.len()).rev() {
                order.swap(i, (rng.next() % (i as u64 + 1)) as usize);
            }
            let rate = cfg.rate * (1.0 - epoch as f32 / cfg.epochs as f32 * 0.8);
            for &n in &order {
                let (full, y) = &data[n];
                let mut idx: Vec<usize> = full
                    .iter()
                    .copied()
                    .filter(|_| rng.unit() >= cfg.dropout)
                    .collect();
                if idx.is_empty() {
                    idx = full.clone();
                }
                m.step(&idx, *y, rate);
            }
        }
        m.quantize();
        m
    }

    /// Satu langkah SGD (entropi silang).
    fn step(&mut self, idx: &[usize], y: usize, rate: f32) {
        if idx.is_empty() {
            return;
        }
        let (h, p) = self.forward(idx);
        let c = self.labels.len();
        let mut d_out = p;
        d_out[y] -= 1.0;
        let mut d_h = vec![0.0f32; self.hidden];
        for (j, hj) in h.iter().enumerate() {
            let row = &mut self.w2[j * c..(j + 1) * c];
            let mut acc = 0.0;
            for (w, d) in row.iter_mut().zip(&d_out) {
                acc += *w * d;
                *w -= rate * d * hj;
            }
            d_h[j] = acc * (1.0 - hj * hj);
        }
        for (b, d) in self.b2.iter_mut().zip(&d_out) {
            *b -= rate * d;
        }
        let scale = 1.0 / (idx.len() as f32).sqrt();
        for &i in idx {
            let row = &mut self.w1[i * self.hidden..(i + 1) * self.hidden];
            for (w, d) in row.iter_mut().zip(&d_h) {
                *w -= rate * d * scale;
            }
        }
        for (b, d) in self.b1.iter_mut().zip(&d_h) {
            *b -= rate * d;
        }
    }

    /// Bulatkan bobot ke 8 bit sekarang juga, supaya model yang dites = yang dikirim.
    fn quantize(&mut self) {
        for w in [&mut self.w1, &mut self.w2] {
            let s = scale_of(w);
            for x in w.iter_mut() {
                *x = (*x / s).round().clamp(-127.0, 127.0) * s;
            }
        }
    }

    /// Format biner kecil: label & kosakata sebagai teks, bobot besar 8-bit.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut out = b"GJIN1".to_vec();
        let put_u32 = |o: &mut Vec<u8>, n: usize| o.extend_from_slice(&(n as u32).to_le_bytes());
        let put_strs = |o: &mut Vec<u8>, list: &[String]| {
            let joined = list.join("\n");
            put_u32(o, joined.len());
            o.extend_from_slice(joined.as_bytes());
        };
        put_strs(&mut out, &self.labels);
        put_strs(&mut out, &self.vocab);
        put_u32(&mut out, self.hidden);
        for w in [&self.w1, &self.w2] {
            let s = scale_of(w);
            out.extend_from_slice(&s.to_le_bytes());
            out.extend(
                w.iter()
                    .map(|x| (*x / s).round().clamp(-127.0, 127.0) as i8 as u8),
            );
        }
        for b in [&self.b1, &self.b2] {
            for x in b.iter() {
                out.extend_from_slice(&x.to_le_bytes());
            }
        }
        out
    }

    pub fn from_bytes(bytes: &[u8]) -> Option<Model> {
        let mut r = Reader(bytes.strip_prefix(b"GJIN1")?);
        let labels = r.strs()?;
        let vocab = r.strs()?;
        let hidden = r.u32()? as usize;
        let (v, c) = (vocab.len(), labels.len());
        let w1 = r.i8s(v * hidden)?;
        let w2 = r.i8s(hidden * c)?;
        let b1 = r.f32s(hidden)?;
        let b2 = r.f32s(c)?;
        Some(Model {
            labels,
            vocab,
            hidden,
            w1,
            b1,
            w2,
            b2,
        })
    }
}

fn scale_of(w: &[f32]) -> f32 {
    let max = w.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    if max == 0.0 {
        1.0
    } else {
        max / 127.0
    }
}

fn softmax(v: &mut [f32]) {
    let max = v.iter().fold(f32::MIN, |m, &x| m.max(x));
    let mut sum = 0.0;
    for x in v.iter_mut() {
        *x = (*x - max).exp();
        sum += *x;
    }
    for x in v.iter_mut() {
        *x /= sum;
    }
}

struct Reader<'a>(&'a [u8]);

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        if self.0.len() < n {
            return None;
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Some(a)
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn f32(&mut self) -> Option<f32> {
        Some(f32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn strs(&mut self) -> Option<Vec<String>> {
        let n = self.u32()? as usize;
        let s = std::str::from_utf8(self.take(n)?).ok()?;
        Some(s.split('\n').map(str::to_string).collect())
    }
    fn i8s(&mut self, n: usize) -> Option<Vec<f32>> {
        let s = self.f32()?;
        Some(self.take(n)?.iter().map(|&b| b as i8 as f32 * s).collect())
    }
    fn f32s(&mut self, n: usize) -> Option<Vec<f32>> {
        (0..n).map(|_| self.f32()).collect()
    }
}
