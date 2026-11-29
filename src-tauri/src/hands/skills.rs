//! Daftar perintah yang bisa ditebak model lokal: satu baris per perintah.
//!
//! Tiap perintah punya tiga bagian dengan label yang sama, supaya aturan, model, dan
//! balasan tidak melenceng satu sama lain:
//! - contoh kalimat: `data/skills/<label>.txt` (data latih model, lihat `build.rs`),
//! - balasan: kunci `<label>` di `data/replies.json` (acak, per persona, ID/EN),
//! - handler: `build` di bawah mengubah kalimat jadi `Intent`, yang dijalankan
//!   `hands::run` sama persis seperti hasil aturan.
//!
//! Tes di bawah memastikan ketiganya selalu lengkap.

use super::intent::{self, Intent};
use super::timeparse;

pub struct Skill {
    pub label: &'static str,
    /// Keyakinan minimum sebelum tebakan dijalankan tanpa bertanya ke AI.
    pub min_confidence: f32,
    /// Ambil isi (mis. angka volume) dari kalimat lalu buat niatnya.
    pub build: fn(&[&str]) -> Intent,
}

/// Ambang umum: tebakan di bawah ini diserahkan ke AI.
pub const NORMAL: f32 = 0.85;
/// Aksi yang mengganggu (daya, layar, kunci). Daya dan layar tetap minta "ya" juga.
pub const STRICT: f32 = 0.95;

macro_rules! skill {
    ($label:literal, $conf:expr, $intent:expr) => {
        Skill {
            label: $label,
            min_confidence: $conf,
            build: |_| $intent,
        }
    };
}

pub const SKILLS: &[Skill] = &[
    Skill {
        label: "volume_up",
        min_confidence: NORMAL,
        build: |w| Intent::VolumeUp(intent::parse_volume_amount(w)),
    },
    Skill {
        label: "volume_down",
        min_confidence: NORMAL,
        build: |w| Intent::VolumeDown(intent::parse_volume_amount(w)),
    },
    skill!("mute", NORMAL, Intent::Mute),
    skill!("play_pause", NORMAL, Intent::PlayPause),
    skill!("next_track", NORMAL, Intent::NextTrack),
    skill!("prev_track", NORMAL, Intent::PrevTrack),
    skill!("time", NORMAL, Intent::Time),
    skill!("date", NORMAL, Intent::Date),
    skill!("briefing", NORMAL, Intent::Briefing),
    skill!("read_clipboard", NORMAL, Intent::ReadClipboard),
    skill!("active_window", NORMAL, Intent::ActiveWindow),
    skill!("screenshot", NORMAL, Intent::Screenshot),
    skill!("show_desktop", NORMAL, Intent::ShowDesktop),
    skill!("recall", NORMAL, Intent::Recall),
    Skill {
        label: "timer_set",
        min_confidence: NORMAL,
        build: |w| Intent::TimerSet(timeparse::duration_secs(w)),
    },
    Skill {
        label: "alarm_set",
        min_confidence: NORMAL,
        build: |w| {
            let (h, m) = intent::now_hm();
            match timeparse::clock_time(w, h, m) {
                Some((h, m)) => Intent::AlarmSet(Some((h as u8, m as u8))),
                // "alarm 10 menit lagi": sebenarnya timer.
                None => match timeparse::duration_secs(w) {
                    Some(s) => Intent::TimerSet(Some(s)),
                    None => Intent::AlarmSet(None),
                },
            }
        },
    },
    Skill {
        label: "timer_cancel",
        min_confidence: NORMAL,
        build: |w| {
            let has = |set: &[&str]| w.iter().any(|x| set.contains(x));
            Intent::TimerCancel(
                match (has(&["alarm", "weker"]), has(&["timer", "mundur"])) {
                    (true, false) => Some(crate::timers::TimerKind::Alarm),
                    (false, true) => Some(crate::timers::TimerKind::Timer),
                    _ => None,
                },
            )
        },
    },
    skill!("timer_list", NORMAL, Intent::TimerList),
    skill!("lock", STRICT, Intent::Lock),
    skill!("screen_off", STRICT, Intent::ScreenOff),
    skill!("sleep", STRICT, Intent::Sleep),
    skill!("shutdown", STRICT, Intent::Shutdown),
    skill!("restart", STRICT, Intent::Restart),
];

/// Label kalimat yang bukan perintah lokal (data latih "bukan", tidak pernah dijalankan).
#[cfg(test)]
pub const NONE: &str = "none";

pub fn find(label: &str) -> Option<&'static Skill> {
    SKILLS.iter().find(|s| s.label == label)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::path::Path;

    fn data_labels() -> BTreeSet<String> {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("data/skills");
        std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.extension().is_some_and(|x| x == "txt"))
            .map(|p| p.file_stem().unwrap().to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn skills_match_data_files() {
        let mut registered: BTreeSet<String> = SKILLS.iter().map(|s| s.label.to_string()).collect();
        registered.insert(NONE.into());
        assert_eq!(registered, data_labels());
    }

    #[test]
    fn every_skill_has_replies() {
        for s in SKILLS {
            for en in [false, true] {
                assert!(
                    crate::hands::replies::has(en, s.label),
                    "balasan {} ({}) belum ada di data/replies.json",
                    s.label,
                    if en { "en" } else { "id" }
                );
            }
        }
    }

    #[test]
    fn risky_intents_need_strict_confidence() {
        for s in SKILLS {
            let intent = (s.build)(&[]);
            if intent.is_risky() || intent == Intent::Lock {
                assert!(s.min_confidence >= STRICT, "{}", s.label);
            }
        }
    }
}
