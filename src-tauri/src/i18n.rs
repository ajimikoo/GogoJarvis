use std::collections::HashMap;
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
}
