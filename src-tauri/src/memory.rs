//! Memori kecil jangka panjang: fakta tentang pengguna (nama, lagu favorit, kota)
//! di `%LOCALAPPDATA%\id.gogojarvis.app\facts.json`, paling banyak `MAX` fakta.
//!
//! Fakta masuk lewat dua jalan: "ingat bahwa …" (tanpa AI), atau diambil diam-diam di
//! latar belakang dari ucapan pengguna setelah AI menjawab. Semua kegagalan hanya dicatat
//! di log; memori tidak boleh membuat Jarvis berhenti.

use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use strsim::normalized_levenshtein;

use crate::settings::Settings;

pub const MAX: usize = 50;
/// Fakta yang terlalu mirip dianggap sama (yang baru menggantikan yang lama).
const SIMILAR: f64 = 0.9;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Fact {
    pub text: String,
    /// Waktu lokal RFC 3339.
    pub at: String,
}

struct Store {
    path: Option<PathBuf>,
    facts: Vec<Fact>,
    generation: u64,
    enabled: bool,
}

fn store() -> &'static Mutex<Store> {
    static S: OnceLock<Mutex<Store>> = OnceLock::new();
    S.get_or_init(|| {
        Mutex::new(Store {
            path: None,
            facts: Vec::new(),
            generation: 0,
            enabled: true,
        })
    })
}

/// Muat facts.json dari folder data Jarvis. Dipanggil sekali saat mulai.
pub fn init(dir: PathBuf) {
    let path = dir.join("facts.json");
    let facts = fs::read_to_string(&path)
        .ok()
        .and_then(|t| serde_json::from_str::<Vec<Fact>>(&t).ok())
        .unwrap_or_default();
    let mut s = store().lock().unwrap_or_else(|e| e.into_inner());
    s.path = Some(path);
    s.facts = facts;
    s.facts.truncate(MAX);
}

fn save(s: &Store) {
    let Some(path) = &s.path else { return };
    let result = (|| -> std::io::Result<()> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = path.with_extension("json.tmp");
        fs::write(
            &tmp,
            serde_json::to_string_pretty(&s.facts).unwrap_or_default(),
        )?;
        fs::rename(&tmp, path)
    })();
    if let Err(e) = result {
        log::warn!("memori: gagal menyimpan facts.json: {e}");
    }
}

fn key(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Rapikan satu fakta: satu baris, tanpa titik di akhir, tidak terlalu panjang.
fn clean(text: &str) -> Option<String> {
    let t: String = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_matches(['.', ',', ';', '-', '"', '\'', ' '])
        .chars()
        .take(160)
        .collect();
    (key(&t).split(' ').count() >= 2).then_some(t)
}

/// Tambah fakta ke daftar (murni, tanpa file). Mengembalikan `true` kalau berubah.
fn add_to(facts: &mut Vec<Fact>, text: &str) -> bool {
    let Some(text) = clean(text) else {
        return false;
    };
    let k = key(&text);
    if let Some(i) = facts
        .iter()
        .position(|f| key(&f.text) == k || normalized_levenshtein(&key(&f.text), &k) >= SIMILAR)
    {
        if facts[i].text == text {
            return false;
        }
        facts.remove(i);
    }
    // Terbaru di depan; yang paling lama dibuang kalau penuh.
    facts.insert(
        0,
        Fact {
            text,
            at: chrono::Local::now().to_rfc3339(),
        },
    );
    facts.truncate(MAX);
    true
}

/// Simpan satu fakta. Mengembalikan teks yang tersimpan.
pub fn remember(text: &str) -> Option<String> {
    let mut s = store().lock().unwrap_or_else(|e| e.into_inner());
    if add_to(&mut s.facts, text) {
        save(&s);
    }
    clean(text)
}

pub fn list() -> Vec<Fact> {
    store().lock().map(|s| s.facts.clone()).unwrap_or_default()
}

pub fn clear() {
    let mut s = store().lock().unwrap_or_else(|e| e.into_inner());
    s.generation = s.generation.wrapping_add(1);
    s.facts.clear();
    save(&s);
}

pub fn delete(index: usize) {
    let mut s = store().lock().unwrap_or_else(|e| e.into_inner());
    s.generation = s.generation.wrapping_add(1);
    if index < s.facts.len() {
        s.facts.remove(index);
        save(&s);
    }
}

/// Potongan system prompt berisi fakta yang diingat (kosong kalau tidak ada).
pub fn prompt_block(settings: &Settings) -> String {
    if !settings.memory_enabled {
        return String::new();
    }
    let facts = list();
    if facts.is_empty() {
        return String::new();
    }
    let lines: Vec<String> = facts.iter().map(|f| format!("- {}", f.text)).collect();
    format!(
        " Fakta yang kamu ingat tentang pengguna (pakai kalau relevan, jangan diulang-ulang):\n{}\n",
        lines.join("\n")
    )
}

/// Ucapan yang mungkin berisi fakta pribadi. Menyaring supaya tidak ada panggilan AI
/// tambahan untuk tiap pertanyaan biasa.
pub fn worth_extracting(text: &str) -> bool {
    let t = format!(" {} ", key(text));
    const CUES: &[&str] = &[
        " nama saya ",
        " namaku ",
        " nama aku ",
        " panggil aku ",
        " panggil saya ",
        " saya suka ",
        " aku suka ",
        " gue suka ",
        " favorit ",
        " favoritku ",
        " kesukaan ",
        " kesukaanku ",
        " saya tinggal ",
        " aku tinggal ",
        " rumahku ",
        " saya kerja ",
        " aku kerja ",
        " pekerjaanku ",
        " saya kuliah ",
        " aku kuliah ",
        " sekolah di ",
        " ulang tahun ",
        " ultah ",
        " saya alergi ",
        " aku alergi ",
        " saya tidak suka ",
        " aku nggak suka ",
        " aku gak suka ",
        " istriku ",
        " suamiku ",
        " pacarku ",
        " anakku ",
        " my name ",
        " call me ",
        " i like ",
        " i love ",
        " favorite ",
        " i live ",
        " i work ",
        " my birthday ",
        " i'm allergic ",
    ];
    CUES.iter().any(|c| t.contains(c))
}

/// Invalidasi pekerjaan ekstraksi lama ketika fitur memori diubah.
pub fn configure(enabled: bool) {
    let mut s = store().lock().unwrap_or_else(|e| e.into_inner());
    if s.enabled != enabled {
        s.enabled = enabled;
        s.generation = s.generation.wrapping_add(1);
    }
}

pub fn extraction_generation() -> u64 {
    store().lock().unwrap_or_else(|e| e.into_inner()).generation
}

/// Ambil fakta dari ucapan pengguna lewat AI, di latar belakang (tidak menahan jawaban).
pub fn extract_in_background(text: &str, settings: &Settings, generation: u64) {
    if !settings.memory_enabled || !worth_extracting(text) {
        return;
    }
    let text = text.to_string();
    let settings = settings.clone();
    std::thread::spawn(move || {
        let known: Vec<String> = {
            let s = store().lock().unwrap_or_else(|e| e.into_inner());
            if !s.enabled || s.generation != generation {
                return;
            }
            s.facts.iter().map(|f| f.text.clone()).collect()
        };
        let messages = vec![
            json!({"role": "system", "content":
                "Tugasmu mengambil fakta pribadi yang layak diingat jangka panjang dari ucapan \
                 pengguna: nama, panggilan, kota, pekerjaan, hobi, lagu/artis/makanan favorit, \
                 ulang tahun, alergi, nama keluarga/hewan. Abaikan permintaan sesaat dan pertanyaan. \
                 Tulis tiap fakta sebagai kalimat pendek orang ketiga, mis. 'Nama pengguna Andi'. \
                 Jawab HANYA JSON array string, atau [] kalau tidak ada fakta baru."}),
            json!({"role": "user", "content": format!(
                "Fakta yang sudah diketahui: {}\nUcapan pengguna: {text}",
                serde_json::to_string(&known).unwrap_or_default()
            )}),
        ];
        match tauri::async_runtime::block_on(crate::brain::chat(&settings, messages, false)) {
            Ok(reply) => {
                let mut s = store().lock().unwrap_or_else(|e| e.into_inner());
                if !s.enabled || s.generation != generation {
                    return;
                }
                let mut changed = false;
                for fact in parse_facts(&reply.text) {
                    changed |= add_to(&mut s.facts, &fact);
                }
                if changed {
                    save(&s);
                }
            }
            Err(e) => log::warn!("memori: ekstraksi gagal: {e}"),
        }
    });
}

/// Ambil array string dari jawaban model (boleh dibungkus ```json atau teks lain).
pub fn parse_facts(reply: &str) -> Vec<String> {
    let (Some(start), Some(end)) = (reply.find('['), reply.rfind(']')) else {
        return Vec::new();
    };
    if end <= start {
        return Vec::new();
    }
    serde_json::from_str::<Value>(&reply[start..=end])
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(Value::as_str)
        .filter_map(clean)
        .take(5)
        .collect()
}

/// Kalimat untuk "apa yang kamu ingat tentang aku".
pub fn recall_text(en: bool) -> String {
    let facts = list();
    if facts.is_empty() {
        return if en {
            "I don't remember anything about you yet. Say, for example, remember that my favorite band is Hindia.".into()
        } else {
            "Saya belum ingat apa pun tentangmu. Bilang misalnya, ingat bahwa band favoritku Hindia.".into()
        };
    }
    let shown: Vec<&str> = facts.iter().take(5).map(|f| f.text.as_str()).collect();
    let more = facts.len().saturating_sub(shown.len());
    let mut text = if en {
        format!("I remember: {}.", shown.join("; "))
    } else {
        format!("Yang saya ingat: {}.", shown.join("; "))
    };
    if more > 0 {
        text.push_str(&if en {
            format!(" And {more} more, see Settings.")
        } else {
            format!(" Dan {more} lainnya, lihat di Pengaturan.")
        });
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dedupes_and_caps() {
        let mut f = Vec::new();
        assert!(add_to(&mut f, "Nama pengguna Andi."));
        assert!(!add_to(&mut f, "Nama pengguna Andi"));
        assert!(add_to(&mut f, "nama pengguna andi!"));
        assert_eq!(f.len(), 1);
        assert!(!add_to(&mut f, "ok"));
        for i in 0..60 {
            add_to(
                &mut f,
                &format!("kode rahasia {:x}", (i as u64 + 1) * 2_654_435_761),
            );
        }
        assert_eq!(f.len(), MAX);
    }

    #[test]
    fn parses_model_reply() {
        assert_eq!(
            parse_facts("```json\n[\"Nama pengguna Andi\", \"Suka Hindia\"]\n```"),
            vec!["Nama pengguna Andi", "Suka Hindia"]
        );
        assert!(parse_facts("[]").is_empty());
        assert!(parse_facts("tidak ada").is_empty());
    }

    #[test]
    fn cues() {
        assert!(worth_extracting("Nama saya Andi, ingat ya"));
        assert!(worth_extracting("lagu favoritku Evaluasi"));
        assert!(!worth_extracting("berapa jarak bumi ke bulan"));
    }
}
