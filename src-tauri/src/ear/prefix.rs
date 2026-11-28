//! Mencocokkan prefix suara di awal transkrip, toleran terhadap salah eja
//! Whisper (mis. "Jervis", "Jar vis", "jarvis,").

use strsim::jaro_winkler;

const THRESHOLD: f64 = 0.86;

fn normalize(word: &str) -> String {
    word.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

/// Jika `text` diawali `prefix`, kembalikan sisa kalimat (perintahnya),
/// yang bisa kosong kalau pengguna hanya menyebut prefix.
pub fn strip(text: &str, prefix: &str) -> Option<String> {
    let target = normalize(prefix);
    if target.is_empty() {
        return None;
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    // Lewati kata pengisi di depan ("eh", "hei", "oke").
    let skip = words
        .iter()
        .take(2)
        .take_while(|w| {
            matches!(
                normalize(w).as_str(),
                "eh" | "hei" | "hey" | "hai" | "oke" | "ok" | "halo"
            )
        })
        .count();

    // Coba satu kata, lalu dua kata yang digabung ("Jar vis").
    for take in 1..=2 {
        if words.len() < skip + take {
            break;
        }
        let candidate: String = words[skip..skip + take]
            .iter()
            .map(|w| normalize(w))
            .collect();
        if candidate.is_empty() {
            continue;
        }
        let score = jaro_winkler(&candidate, &target);
        let close_len = (candidate.len() as i64 - target.len() as i64).abs() <= 2;
        if score >= THRESHOLD && close_len {
            let rest = words[skip + take..].join(" ");
            let rest = rest
                .trim_start_matches([',', '.', '!', '?', ' '])
                .trim()
                .to_string();
            return Some(rest);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_with_comma() {
        assert_eq!(
            strip("Jarvis, buka Chrome.", "Jarvis").as_deref(),
            Some("buka Chrome.")
        );
    }

    #[test]
    fn whisper_misspellings() {
        assert_eq!(
            strip("Jervis buka Spotify", "Jarvis").as_deref(),
            Some("buka Spotify")
        );
        assert_eq!(
            strip("Jar vis, kunci komputer", "Jarvis").as_deref(),
            Some("kunci komputer")
        );
        assert_eq!(strip("jarvis!", "Jarvis").as_deref(), Some(""));
    }

    #[test]
    fn filler_word_before_prefix() {
        assert_eq!(
            strip("Hei Nova, matikan layar", "Nova").as_deref(),
            Some("matikan layar")
        );
    }

    #[test]
    fn rejects_other_speech() {
        assert_eq!(strip("Jadi besok kita rapat", "Jarvis"), None);
        assert_eq!(strip("Buka Chrome", "Jarvis"), None);
        assert_eq!(strip("Friday ini libur", "Atlas"), None);
        assert_eq!(strip("", "Jarvis"), None);
    }
}
