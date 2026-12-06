use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

type Catalog = HashMap<String, HashMap<String, String>>;

fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        serde_json::from_str(include_str!("../../ui/shared/translations.json"))
            .expect("translation catalog must be valid JSON")
    })
}

pub fn text<'a>(language: &str, key: &'a str) -> &'a str {
    let catalog = catalog();
    catalog
        .get(language)
        .or_else(|| catalog.get("en"))
        .and_then(|locale| locale.get(key))
        .or_else(|| catalog.get("en").and_then(|locale| locale.get(key)))
        .map_or(key, String::as_str)
}

pub fn fill(language: &str, key: &str, slot: &str, value: &str) -> String {
    text(language, key).replace(slot, value)
}

/// Bahasa tampilan yang sedang aktif (`Settings::ui_language`), supaya pesan dari kode tanpa
/// akses ke `AppHandle` (unduhan, mikrofon, clipboard) tidak perlu membawa bahasa ke mana-mana.
static UI_IS_ID: AtomicBool = AtomicBool::new(false);

pub fn set_ui_language(language: &str) {
    UI_IS_ID.store(language == "id", Ordering::Relaxed);
}

pub fn ui_language() -> &'static str {
    if UI_IS_ID.load(Ordering::Relaxed) {
        "id"
    } else {
        "en"
    }
}

/// Teks `key` dalam bahasa tampilan aktif.
pub fn tr(key: &str) -> String {
    text(ui_language(), key).to_string()
}

/// Seperti `tr`, lalu mengisi tiap `{slot}` dengan nilainya.
pub fn trf(key: &str, values: &[(&str, &str)]) -> String {
    trf_in(ui_language(), key, values)
}

fn trf_in(language: &str, key: &str, values: &[(&str, &str)]) -> String {
    let mut out = text(language, key).to_string();
    for (slot, value) in values {
        out = out.replace(&format!("{{{slot}}}"), value);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translation_keys_and_placeholders_match() {
        let en = &catalog()["en"];
        let id = &catalog()["id"];
        assert_eq!(en.len(), id.len());
        let slots = |s: &str| {
            let mut list: Vec<_> = s
                .split('{')
                .skip(1)
                .filter_map(|suffix| suffix.split_once('}'))
                .map(|(name, _)| name.to_string())
                .collect();
            list.sort();
            list
        };
        for (key, value) in en {
            assert!(
                !value.trim().is_empty() && !id[key].trim().is_empty(),
                "{key}"
            );
            assert_eq!(slots(value), slots(&id[key]), "{key}");
        }
        assert_eq!(text("en", "missing"), "missing");
    }

    #[test]
    fn active_language_fills_slots() {
        // Tidak menyentuh bahasa global: tes settings lain ikut mengubahnya saat berjalan paralel.
        assert_eq!(
            trf_in("id", "settings_save_failed", &[("detail", "disk penuh")]),
            "Gagal menyimpan pengaturan: disk penuh"
        );
        assert_eq!(
            trf_in("en", "settings_save_failed", &[("detail", "disk full")]),
            "Could not save settings: disk full"
        );
    }
}
