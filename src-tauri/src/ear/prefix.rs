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

/// Prefix pendek ("Wok") terlalu mirip kata biasa ("work", "wow") untuk pencocokan
/// kabur, jadi hanya diterima persis atau dengan vokal dobel ("Wook").
fn matches_prefix(candidate: &str, target: &str) -> bool {
    if target.chars().count() <= 3 {
        let doubled: String = target
            .chars()
            .flat_map(|c| {
                if "aiueo".contains(c) {
                    vec![c, c]
                } else {
                    vec![c]
                }
            })
            .collect();
        return candidate == target || candidate == doubled;
    }
    let close_len = (candidate.len() as i64 - target.len() as i64).abs() <= 2;
    close_len && jaro_winkler(candidate, target) >= THRESHOLD
}

/// Jika `text` diawali `prefix`, kembalikan sisa kalimat (perintahnya),
/// yang bisa kosong kalau pengguna hanya menyebut prefix.
pub fn strip(text: &str, prefix: &str) -> Option<String> {
    // "Hey Jarvis": "hey" sudah dilewati sebagai kata pengisi, jadi cocokkan kata
    // terakhirnya saja. "Jarvis, …" tanpa "hey" juga diterima.
    let target = normalize(prefix.split_whitespace().last().unwrap_or(""));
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
                "eh" | "hei" | "hey" | "hai" | "hi" | "hello" | "hallo" | "oke" | "ok" | "halo"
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
        if matches_prefix(&candidate, &target) {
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

/// Ucapan yang isinya hanya sapaan/potongan prefix ("Hai.", "Vis?", "Hey Jarvis!"):
/// biasanya sisa wake word, bukan perintah. Jarvis cukup menunggu perintahnya.
pub fn is_only_wake(text: &str, prefix: &str) -> bool {
    let target = normalize(prefix.split_whitespace().last().unwrap_or(""));
    text.split_whitespace().map(normalize).all(|w| {
        w.is_empty()
            || matches!(
                w.as_str(),
                "eh" | "hei" | "hey" | "hai" | "hi" | "hello" | "hallo" | "halo" | "oke" | "ok"
            )
            || (!target.is_empty()
                && w.len() >= 2
                && (target.ends_with(&w) || jaro_winkler(&w, &target) >= 0.75))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_wake() {
        for t in ["Hai.", "Vis?", "Hey Jarvis!", "Hi, Jervis.", "jarvis"] {
            assert!(is_only_wake(t, "Hey Jarvis"), "{t}");
        }
        for t in ["buka Chrome", "Jarvis tutup YouTube", "apa kabar"] {
            assert!(!is_only_wake(t, "Hey Jarvis"), "{t}");
        }
    }

    #[test]
    fn hey_jarvis() {
        assert_eq!(
            strip("Hey Jarvis, buka Chrome.", "Hey Jarvis").as_deref(),
            Some("buka Chrome.")
        );
        assert_eq!(strip("Hei, Jarvis.", "Hey Jarvis").as_deref(), Some(""));
        assert_eq!(
            strip("Jarvis buka Chrome", "Hey Jarvis").as_deref(),
            Some("buka Chrome")
        );
        assert_eq!(strip("hey kamu", "Hey Jarvis"), None);
    }

    #[test]
    fn hey_luna() {
        assert_eq!(
            strip("Hey Luna, buka Chrome.", "Hey Luna").as_deref(),
            Some("buka Chrome.")
        );
        assert_eq!(strip("Hei, Luna.", "Hey Luna").as_deref(), Some(""));
        assert_eq!(
            strip("Luna buka Spotify", "Hey Luna").as_deref(),
            Some("buka Spotify")
        );
        assert_eq!(strip("hey kamu", "Hey Luna"), None);
        assert!(is_only_wake("Hey Luna!", "Hey Luna"));
    }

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

    #[test]
    fn short_prefix_is_strict() {
        assert_eq!(
            strip("Wok, buka Chrome", "Wok").as_deref(),
            Some("buka Chrome")
        );
        assert_eq!(
            strip("wook matikan layar", "Wok").as_deref(),
            Some("matikan layar")
        );
        assert_eq!(strip("work from home hari ini", "Wok"), None);
        assert_eq!(strip("wow keren", "Wok"), None);
    }
}
