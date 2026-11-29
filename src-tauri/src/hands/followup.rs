//! Konteks lanjutan: perintah terakhir diingat 5 menit, supaya "lagi dong" atau
//! "yang berikutnya" langsung jalan tanpa menyebut ulang perintahnya dan tanpa AI.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::intent::{self, Intent};

pub const WINDOW: Duration = Duration::from_secs(5 * 60);

static LAST: Mutex<Option<(Intent, Instant)>> = Mutex::new(None);

/// Perintah yang masuk akal diulang atau dilanjutkan.
pub(super) fn followable(i: &Intent) -> bool {
    matches!(
        i,
        Intent::VolumeUp(_)
            | Intent::VolumeDown(_)
            | Intent::BrightnessUp(_)
            | Intent::BrightnessDown(_)
            | Intent::NextTrack
            | Intent::PrevTrack
            | Intent::PlayPause
            | Intent::PlaySpotify(_)
            | Intent::PlayYouTube(_)
            | Intent::PlayLocal(_)
    )
}

/// Ingat perintah yang baru saja dijalankan (yang tidak relevan diabaikan).
pub fn remember(i: &Intent) {
    if followable(i) {
        *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some((i.clone(), Instant::now()));
    }
}

fn last() -> Option<Intent> {
    LAST.lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .filter(|(_, at)| at.elapsed() < WINDOW)
        .map(|(i, _)| i.clone())
}

/// Lanjutan dari perintah terakhir yang masih diingat.
pub fn continue_last(text: &str) -> Option<Intent> {
    resolve(text, &last()?)
}

const REPEAT: &[&str] = &["lagi", "again", "more", "terus"];
const REPEAT_EXTRA: &[&str] = &[
    "sekali", "once", "satu", "one", "kali", "dikit", "sedikit", "bit", "little", "a", "yang",
    "tambah", "lebih",
];
const NEXT: &[&str] = &["berikutnya", "selanjutnya", "next"];
const PREV: &[&str] = &["sebelumnya", "previous", "tadi"];
const STEP_EXTRA: &[&str] = &[
    "yang", "one", "lagu", "song", "lanjut", "ke", "balik", "go", "to",
];

fn only(words: &[&str], key: &[&str], extra: &[&str]) -> bool {
    words.iter().any(|w| key.contains(w))
        && words.iter().all(|w| key.contains(w) || extra.contains(w))
}

/// Murni (tanpa status), supaya mudah dites.
pub fn resolve(text: &str, last: &Intent) -> Option<Intent> {
    let norm = intent::normalize(text);
    let words: Vec<&str> = norm.split_whitespace().collect();
    if words.is_empty() || words.len() > 4 {
        return None;
    }
    let media = !matches!(
        last,
        Intent::VolumeUp(_)
            | Intent::VolumeDown(_)
            | Intent::BrightnessUp(_)
            | Intent::BrightnessDown(_)
    );
    // "lagi dong", "sekali lagi", "again": ulangi volume, kecerahan, atau pindah lagu.
    if only(&words, REPEAT, REPEAT_EXTRA) {
        return match last {
            Intent::VolumeUp(_)
            | Intent::VolumeDown(_)
            | Intent::BrightnessUp(_)
            | Intent::BrightnessDown(_)
            | Intent::NextTrack
            | Intent::PrevTrack => Some(last.clone()),
            _ => None,
        };
    }
    if media && only(&words, NEXT, STEP_EXTRA) {
        return Some(Intent::NextTrack);
    }
    if media && only(&words, PREV, STEP_EXTRA) {
        return Some(Intent::PrevTrack);
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeats_last_command() {
        let up = Intent::VolumeUp(20);
        assert_eq!(resolve("lagi dong", &up), Some(up.clone()));
        assert_eq!(resolve("sekali lagi", &up), Some(up.clone()));
        assert_eq!(
            resolve("again", &Intent::NextTrack),
            Some(Intent::NextTrack)
        );
        assert_eq!(resolve("lagi", &Intent::PlayPause), None);
    }

    #[test]
    fn steps_through_media() {
        let spotify = Intent::PlaySpotify(Some("hindia".into()));
        assert_eq!(
            resolve("yang berikutnya", &spotify),
            Some(Intent::NextTrack)
        );
        assert_eq!(
            resolve("berikutnya dong", &Intent::NextTrack),
            Some(Intent::NextTrack)
        );
        assert_eq!(
            resolve("yang sebelumnya", &Intent::PlayPause),
            Some(Intent::PrevTrack)
        );
        assert_eq!(
            resolve("next one", &Intent::PlayLocal(None)),
            Some(Intent::NextTrack)
        );
        // Tanpa musik, "berikutnya" bukan pindah lagu.
        assert_eq!(resolve("yang berikutnya", &Intent::VolumeUp(10)), None);
    }

    #[test]
    fn longer_sentences_are_not_followups() {
        assert_eq!(
            resolve("ceritakan lagi soal sejarah majapahit", &Intent::NextTrack),
            None
        );
        assert_eq!(
            resolve("apa yang terjadi berikutnya", &Intent::NextTrack),
            None
        );
    }

    #[test]
    fn remembers_only_relevant_commands() {
        assert!(followable(&Intent::VolumeDown(5)));
        assert!(!followable(&Intent::Shutdown));
        assert!(!followable(&Intent::Open("chrome".into())));
    }
}
