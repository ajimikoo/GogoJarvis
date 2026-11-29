//! Cadangan tanpa AI: pertanyaan dijawab dengan ringkasan Wikipedia (tanpa API key).
//! Dipakai kalau AI belum diatur, kuota habis, atau penyedia AI sedang gagal.

use std::time::Duration;

use serde_json::Value;

/// Kata tanya dan pengisi yang dibuang untuk mendapatkan topik.
const STRIP: &[&str] = &[
    "apa",
    "apakah",
    "itu",
    "siapa",
    "siapakah",
    "kapan",
    "dimana",
    "di",
    "mana",
    "mengapa",
    "kenapa",
    "bagaimana",
    "gimana",
    "berapa",
    "jelaskan",
    "jelasin",
    "ceritakan",
    "ceritain",
    "tentang",
    "mengenai",
    "arti",
    "artinya",
    "pengertian",
    "maksud",
    "dari",
    "sih",
    "ya",
    "dong",
    "tolong",
    "coba",
    "kamu",
    "tahu",
    "tau",
    "nggak",
    "gak",
    "yang",
    "adalah",
    "kah",
    "info",
    "informasi",
    "what",
    "is",
    "are",
    "was",
    "who",
    "when",
    "where",
    "why",
    "how",
    "the",
    "a",
    "an",
    "of",
    "about",
    "tell",
    "me",
    "explain",
    "do",
    "you",
    "know",
    "meaning",
];

/// Penanda pertanyaan: hanya pertanyaan yang dijawab Wikipedia, bukan perintah aksi
/// ("nyalakan lampu" tidak dicari di Wikipedia).
const CUES: &[&str] = &[
    "apa",
    "apakah",
    "siapa",
    "siapakah",
    "kapan",
    "dimana",
    "mengapa",
    "kenapa",
    "bagaimana",
    "gimana",
    "berapa",
    "jelaskan",
    "jelasin",
    "ceritakan",
    "ceritain",
    "arti",
    "pengertian",
    "what",
    "who",
    "when",
    "where",
    "why",
    "how",
    "explain",
    "tell",
];

fn words(text: &str) -> Vec<String> {
    text.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .map(str::to_string)
        .collect()
}

/// Topik pencarian dari pertanyaan, atau `None` kalau bukan pertanyaan.
pub fn topic(text: &str) -> Option<String> {
    let w = words(text);
    let question = text.trim_end().ends_with('?') || w.iter().any(|x| CUES.contains(&x.as_str()));
    if !question {
        return None;
    }
    let t: Vec<&str> = w
        .iter()
        .map(String::as_str)
        .filter(|x| !STRIP.contains(x))
        .collect();
    (!t.is_empty()).then(|| t.join(" "))
}

/// Buang isi kurung (lafal, tahun, alias) dan rapikan agar enak dibacakan.
pub fn speakable(extract: &str) -> String {
    let mut out = String::new();
    let mut depth = 0usize;
    for c in extract.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    let text = out
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace(" ,", ",")
        .replace(" .", ".");
    // Maksimal dua kalimat, dan tidak terlalu panjang untuk dibacakan.
    let mut end = text.len();
    let mut count = 0;
    for (i, _) in text.match_indices(". ") {
        count += 1;
        if count == 2 {
            end = i + 1;
            break;
        }
    }
    let s = &text[..end];
    if s.chars().count() > 320 {
        let cut: String = s.chars().take(320).collect();
        match cut.rfind(' ') {
            Some(i) => format!("{}…", &cut[..i]),
            None => cut,
        }
    } else {
        s.to_string()
    }
}

/// Satu permintaan: cari artikel paling cocok sekaligus ambil paragraf pembukanya.
async fn search(lang: &str, q: &str) -> Option<(String, String)> {
    let url = format!(
        "https://{lang}.wikipedia.org/w/api.php?action=query&format=json&formatversion=2\
         &generator=search&gsrlimit=1&gsrsearch={}&prop=extracts&exintro=1&explaintext=1\
         &exsentences=3&redirects=1",
        crate::hands::url_encode(q)
    );
    let text = crate::net::client()
        .get(url)
        .timeout(Duration::from_secs(6))
        .header("User-Agent", "GogoJarvis/1.0 (asisten suara desktop)")
        .send()
        .await
        .ok()?
        .text()
        .await
        .ok()?;
    let v: Value = serde_json::from_str(&text).ok()?;
    let page = v.pointer("/query/pages/0")?;
    let title = page.get("title")?.as_str()?.to_string();
    let extract = page.get("extract")?.as_str()?.trim().to_string();
    (!extract.is_empty()).then_some((title, extract))
}

/// Jawab pertanyaan dari Wikipedia. `ai_failed` = AI sudah dicoba tapi gagal.
pub fn answer(text: &str, language: &str, ai_failed: bool) -> Option<String> {
    let q = topic(text)?;
    let en = language == "en";
    let (first, second) = if en { ("en", "id") } else { ("id", "en") };
    let found = tauri::async_runtime::block_on(async {
        match search(first, &q).await {
            Some(r) => Some(r),
            None => search(second, &q).await,
        }
    });
    let Some((title, extract)) = found else {
        log::info!("wikipedia: tidak ada hasil untuk “{q}”");
        return None;
    };
    log::info!("wikipedia: “{q}” → {title}");
    let body = speakable(&extract);
    Some(match (en, ai_failed) {
        (true, true) => format!("The AI is unavailable, so from Wikipedia: {body}"),
        (true, false) => format!("From Wikipedia: {body}"),
        (false, true) => format!("AI sedang tidak bisa dipakai. Menurut Wikipedia, {body}"),
        (false, false) => format!("Menurut Wikipedia, {body}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn topics() {
        assert_eq!(
            topic("apa itu lubang hitam").as_deref(),
            Some("lubang hitam")
        );
        assert_eq!(topic("Siapa Soekarno?").as_deref(), Some("soekarno"));
        assert_eq!(topic("who is Alan Turing").as_deref(), Some("alan turing"));
        assert_eq!(topic("nyalakan lampu kamar"), None);
        assert_eq!(topic("apa?"), None);
    }

    #[test]
    fn cleans_extract() {
        assert_eq!(
            speakable(
                "Jakarta (pengucapan: [dʒaˈkarta]) adalah ibu kota. Kalimat dua. Kalimat tiga."
            ),
            "Jakarta adalah ibu kota. Kalimat dua."
        );
    }
}
