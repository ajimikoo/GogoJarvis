//! Pengenal perintah lokal: kalau aturan di `intent.rs` tidak cocok, model kecil
//! (`intent_net.rs`, dilatih dari `data/skills/`) menebak jenis perintahnya.
//! Tebakan yang yakin langsung dijalankan tanpa AI; sisanya tetap ke Groq/Gemini.
//!
//! Model tertanam di aplikasi (~20 KB) dan menebak dalam hitungan mikrodetik.
//! Hasil tebakan disimpan di cache per kalimat (setelah dinormalkan), karena
//! perintah yang sama sering diulang.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use serde::Serialize;

use super::intent::{self, Intent};
use super::intent_net::{self, Guess, Model};
use super::skills;

/// Porsi minimum kata yang dikenal model. Kalimat yang kebanyakan kata asing
/// (judul lagu, nama tempat, pertanyaan bebas) tidak ditebak.
pub const MIN_KNOWN: f32 = 0.5;
const CACHE_MAX: usize = 256;

static BYTES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/intent_model.bin"));

fn model() -> Option<&'static Model> {
    static MODEL: OnceLock<Option<Model>> = OnceLock::new();
    MODEL
        .get_or_init(|| {
            let m = Model::from_bytes(BYTES);
            if m.is_none() {
                log::warn!("model perintah lokal rusak, tebakan dimatikan");
            }
            m
        })
        .as_ref()
}

/// Satu tebakan, untuk dicatat ke `guesses.jsonl` dan untuk menyetel ambang.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Prediction {
    pub label: String,
    pub confidence: f32,
    pub known: f32,
    /// Lolos ambang dan dijalankan.
    pub accepted: bool,
    /// Diambil dari cache, bukan dihitung ulang.
    pub cached: bool,
}

fn cache_key(text: &str) -> String {
    intent_net::tokens(text).join(" ")
}

/// Tebak label dengan cache. `None` kalau tidak ada kata yang dikenal sama sekali.
fn predict(text: &str) -> Option<(Guess, bool)> {
    static CACHE: Mutex<Option<HashMap<String, Option<Guess>>>> = Mutex::new(None);
    let key = cache_key(text);
    if key.is_empty() {
        return None;
    }
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let map = cache.get_or_insert_with(HashMap::new);
    if let Some(hit) = map.get(&key) {
        return hit.clone().map(|g| (g, true));
    }
    let guess = model()?.predict(text);
    if map.len() >= CACHE_MAX {
        map.clear();
    }
    map.insert(key, guess.clone());
    guess.map(|g| (g, false))
}

/// Apakah tebakan ini cukup yakin untuk dijalankan, dan niat apa hasilnya.
fn accept(text: &str, g: &Guess) -> Option<Intent> {
    let skill = skills::find(&g.label)?;
    if g.known < MIN_KNOWN || g.confidence < skill.min_confidence {
        return None;
    }
    let norm = intent::normalize(text);
    let words: Vec<&str> = norm.split_whitespace().collect();
    Some((skill.build)(&words))
}

/// Tebak perintah dari kalimat yang tidak cocok dengan aturan. Hasil kedua selalu
/// diisi kalau model sempat menebak (juga saat ditolak), untuk dicatat.
pub fn guess(text: &str) -> (Option<Intent>, Option<Prediction>) {
    let Some((g, cached)) = predict(text) else {
        return (None, None);
    };
    let intent = accept(text, &g);
    let prediction = Prediction {
        label: g.label,
        confidence: g.confidence,
        known: g.known,
        accepted: intent.is_some(),
        cached,
    };
    (intent, Some(prediction))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn g(text: &str) -> Option<Intent> {
        guess(text).0
    }

    #[test]
    fn model_is_tiny() {
        assert!(BYTES.len() < 64 * 1024, "{} byte", BYTES.len());
        let m = model().expect("model");
        assert!(m.labels.iter().any(|l| l == skills::NONE));
    }

    #[test]
    fn learns_its_own_examples() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("data/skills");
        let (mut total, mut right) = (0, 0);
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.extension().map_or(true, |x| x != "txt") {
                continue;
            }
            let label = p.file_stem().unwrap().to_string_lossy().into_owned();
            for (l, t) in intent_net::parse_examples(&std::fs::read_to_string(&p).unwrap(), &label)
            {
                total += 1;
                if model().unwrap().predict(&t).map(|g| g.label) == Some(l) {
                    right += 1;
                }
            }
        }
        assert!(right * 100 >= total * 97, "{right}/{total}");
    }

    #[test]
    fn guesses_new_phrasings() {
        // Kalimat-kalimat ini tidak ada di data latih dan tidak dikenali aturan.
        assert_eq!(g("aduh berisik amat"), Some(Intent::VolumeDown(10)));
        assert_eq!(g("bisa dikerasin gak"), Some(Intent::VolumeUp(10)));
        assert_eq!(g("that's way too loud"), Some(Intent::VolumeDown(10)));
        assert_eq!(g("can you turn it up a bit"), Some(Intent::VolumeUp(4)));
        assert_eq!(g("lagu ini nggak enak skip aja"), Some(Intent::NextTrack));
        assert_eq!(g("balikin ke lagu tadi"), Some(Intent::PrevTrack));
        assert_eq!(g("stop lagunya dulu"), Some(Intent::PlayPause));
        assert_eq!(g("sekarang udah jam berapa sih"), Some(Intent::Time));
        assert_eq!(g("ss layarnya dong"), Some(Intent::Screenshot));
        assert_eq!(g("what's today's date"), Some(Intent::Date));
    }

    #[test]
    fn leaves_questions_to_ai() {
        for text in [
            "apa ibukota mesir",
            "kenapa langit biru",
            "buka discord",
            "lagu yang enak buat tidur apa",
            "jam tangan casio bagus nggak",
            "matikan lampu dapur",
            "how far is the moon",
            "siapa penemu telepon",
            "putar lagu tulus",
        ] {
            assert_eq!(g(text), None, "{text}");
        }
        assert_eq!(guess("").1, None);
        assert_eq!(guess("xyzzy plugh").1, None);
    }

    #[test]
    fn risky_guesses_still_need_yes() {
        // Tebakan daya yang yakin tetap jadi niat berisiko: `act` akan bertanya "yakin?".
        if let Some(i) = g("matiin pc nya") {
            assert!(i.is_risky());
        }
    }

    #[test]
    fn caches_by_normalized_text() {
        let (_, a) = guess("Kencengin dong!");
        let (_, b) = guess("kencengin dong");
        assert!(b.unwrap().cached || a.unwrap().cached);
    }
}
