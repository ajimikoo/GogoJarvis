//! Balasan perintah lokal dari `data/replies.json`: dipilih acak dari beberapa kalimat,
//! dengan gaya berbeda per persona (Jarvis, Friday, …) dan dalam bahasa Indonesia/Inggris.
//! `%s` diisi berurutan dengan angka, jam, judul, dst.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;

/// Bahasa → persona → kunci → kalimat.
type Table = HashMap<String, HashMap<String, HashMap<String, Vec<String>>>>;

fn table() -> &'static Table {
    static TABLE: OnceLock<Table> = OnceLock::new();
    TABLE.get_or_init(|| {
        let raw: serde_json::Value =
            serde_json::from_str(include_str!("../../data/replies.json")).unwrap_or_default();
        ["id", "en"]
            .iter()
            .filter_map(|lang| {
                let personas = serde_json::from_value(raw.get(*lang)?.clone()).ok()?;
                Some((lang.to_string(), personas))
            })
            .collect()
    })
}

fn lang(en: bool) -> &'static str {
    if en {
        "en"
    } else {
        "id"
    }
}

fn options(en: bool, persona: Option<&str>, key: &str) -> Option<&'static [String]> {
    let personas = table().get(lang(en))?;
    let custom = persona
        .map(str::to_lowercase)
        .and_then(|p| personas.get(&p))
        .and_then(|p| p.get(key))
        .filter(|l| !l.is_empty());
    custom
        .or_else(|| personas.get("default")?.get(key))
        .filter(|l| !l.is_empty())
        .map(Vec::as_slice)
}

/// Kunci ini punya balasan bawaan.
#[cfg(test)]
pub fn has(en: bool, key: &str) -> bool {
    options(en, None, key).is_some()
}

/// Angka acak murah (xorshift, benih dari jam); tidak perlu kualitas kriptografi.
fn random(n: usize) -> usize {
    static STATE: AtomicU64 = AtomicU64::new(0);
    let mut x = STATE.load(Ordering::Relaxed);
    if x == 0 {
        x = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0x9e37_79b9, |d| d.as_nanos() as u64)
            | 1;
    }
    x ^= x << 13;
    x ^= x >> 7;
    x ^= x << 17;
    STATE.store(x, Ordering::Relaxed);
    (x % n.max(1) as u64) as usize
}

fn fill(template: &str, slots: &[&str]) -> String {
    let mut out = String::with_capacity(template.len());
    let mut parts = template.split("%s");
    out.push_str(parts.next().unwrap_or_default());
    for (i, part) in parts.enumerate() {
        out.push_str(slots.get(i).copied().unwrap_or_default());
        out.push_str(part);
    }
    out
}

/// Satu balasan acak untuk `key`. Kunci yang tidak ada → isi slot pertama (atau kosong).
pub fn pick(en: bool, persona: Option<&str>, key: &str, slots: &[&str]) -> String {
    match options(en, persona, key) {
        Some(list) => fill(&list[random(list.len())], slots),
        None => {
            log::warn!("balasan '{key}' tidak ada di replies.json");
            slots.first().copied().unwrap_or_default().to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_slots_and_falls_back_to_default() {
        assert_eq!(fill("Jam %s, Bos.", &["10.00"]), "Jam 10.00, Bos.");
        assert_eq!(fill("%s", &["halo"]), "halo");
        // Persona tanpa kunci ini memakai balasan default.
        let s = pick(false, Some("Nova"), "screenshot", &[]);
        assert_eq!(s, "Silakan pilih area layar.");
        let s = pick(true, Some("tidak-ada"), "time", &["9:00 AM"]);
        assert!(s.contains("9:00 AM"), "{s}");
        // Persona dicocokkan tanpa peduli huruf besar.
        let s = pick(false, Some("JARVIS"), "time", &["08.15"]);
        assert_eq!(s, "Sekarang jam 08.15, Bos.");
    }

    #[test]
    fn persona_templates_keep_slot_count() {
        for (lang, personas) in table() {
            let default = &personas["default"];
            for (persona, keys) in personas {
                for (key, list) in keys {
                    let base = default
                        .get(key)
                        .unwrap_or_else(|| panic!("{lang}/{persona}/{key} tidak ada di default"));
                    let want = base[0].matches("%s").count();
                    for t in list.iter().chain(base) {
                        assert_eq!(t.matches("%s").count(), want, "{lang}/{persona}/{key}: {t}");
                    }
                }
            }
        }
    }

    #[test]
    fn both_languages_have_same_keys() {
        let keys = |l: &str| {
            let mut k: Vec<_> = table()[l]["default"].keys().cloned().collect();
            k.sort();
            k
        };
        assert_eq!(keys("id"), keys("en"));
    }
}
