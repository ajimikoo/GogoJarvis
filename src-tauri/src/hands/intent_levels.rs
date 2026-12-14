//! Parsing level persentase untuk kecerahan layar dan volume suara.
//! Diekstrak dari `intent.rs` agar helper angka & persentase terpusat.

use super::intent::has_any;
use super::intent_type::Intent;

/// Perubahan kecerahan bawaan (persen) bila pengguna tidak menyebut angka.
pub const DEFAULT_BRIGHTNESS_STEP: u8 = 15;

/// Perubahan volume bawaan (persen) bila pengguna tidak menyebut angka.
pub const DEFAULT_VOLUME_STEP: u8 = 10;

pub(crate) fn unit_word(w: &str) -> Option<u8> {
    match w {
        "satu" | "se" | "one" => Some(1),
        "dua" | "two" => Some(2),
        "tiga" | "three" => Some(3),
        "empat" | "four" => Some(4),
        "lima" | "five" => Some(5),
        "enam" | "six" => Some(6),
        "tujuh" | "seven" => Some(7),
        "delapan" | "eight" => Some(8),
        "sembilan" | "nine" => Some(9),
        _ => None,
    }
}

fn parse_spoken_tens_or_units(words: &[&str], i: usize) -> Option<u8> {
    let w = *words.get(i)?;
    match w {
        "seratus" | "hundred" => Some(100),
        "sepuluh" | "ten" => Some(10),
        "sebelas" | "eleven" => Some(11),
        "twelve" => Some(12),
        "thirteen" => Some(13),
        "fourteen" => Some(14),
        "fifteen" => Some(15),
        "sixteen" => Some(16),
        "seventeen" => Some(17),
        "eighteen" => Some(18),
        "nineteen" => Some(19),
        "twenty" | "thirty" | "forty" | "fifty" | "sixty" | "seventy" | "eighty" | "ninety" => {
            let tens = match w {
                "twenty" => 20,
                "thirty" => 30,
                "forty" => 40,
                "fifty" => 50,
                "sixty" => 60,
                "seventy" => 70,
                "eighty" => 80,
                _ => 90,
            };
            let ones = words.get(i + 1).and_then(|&n| unit_word(n)).unwrap_or(0);
            Some((tens + ones).min(100))
        }
        _ => unit_word(w).map(|u| match words.get(i + 1).copied() {
            Some("belas") => 10 + u,
            Some("puluh") => {
                let ones = words.get(i + 2).and_then(|&n| unit_word(n)).unwrap_or(0);
                (u * 10 + ones).min(100)
            }
            Some("ratus" | "hundred") => 100,
            _ => u,
        }),
    }
}

pub(crate) fn parse_brightness(w: &[&str]) -> Option<Intent> {
    let mentions_brightness = has_any(
        w,
        &[
            "kecerahan",
            "brightness",
            "terangkan",
            "terangin",
            "redupkan",
            "redupin",
            "gelapkan",
            "gelapin",
        ],
    );
    let screen_word = has_any(
        w,
        &[
            "layar",
            "screen",
            "monitor",
            "display",
            "kecerahan",
            "brightness",
        ],
    );
    let light_adj = has_any(
        w,
        &[
            "terang", "redup", "gelap", "silau", "brighter", "dimmer", "dim",
        ],
    );
    if !mentions_brightness && !(screen_word && light_adj) {
        return None;
    }
    if has_any(
        w,
        &["maksimal", "maksimum", "penuh", "full", "max", "tertinggi"],
    ) {
        return Some(Intent::BrightnessSet(100));
    }
    if has_any(w, &["minimal", "minimum", "terendah", "min"]) {
        return Some(Intent::BrightnessSet(10));
    }
    let up = has_any(
        w,
        &[
            "naik",
            "naikkan",
            "naikan",
            "naikin",
            "tingkatkan",
            "besarkan",
            "tambah",
            "tambahkan",
            "terangkan",
            "terangin",
            "terang",
            "brighter",
            "up",
            "increase",
            "raise",
        ],
    );
    let down = has_any(
        w,
        &[
            "turun", "turunkan", "turunin", "kecilkan", "kurangi", "kurang", "redupkan", "redupin",
            "redup", "gelapkan", "gelapin", "gelap", "silau", "dim", "dimmer", "down", "decrease",
            "lower",
        ],
    );
    let has_set_verb = has_any(w, &["atur", "set", "ubah", "jadikan", "jadi"]);
    let target_pct = percent_after_marker(w).or_else(|| {
        (has_set_verb || (!up && !down))
            .then(|| extract_percent(w))
            .flatten()
    });
    if let Some(pct) = target_pct {
        return Some(Intent::BrightnessSet(pct.min(100)));
    }
    let amount = extract_percent(w);
    if up && !down {
        return Some(Intent::BrightnessUp(
            amount.unwrap_or(DEFAULT_BRIGHTNESS_STEP),
        ));
    }
    if down && !up {
        return Some(Intent::BrightnessDown(
            amount.unwrap_or(DEFAULT_BRIGHTNESS_STEP),
        ));
    }
    amount.map(|p| Intent::BrightnessSet(p.min(100)))
}

pub(crate) fn percent_after_marker(words: &[&str]) -> Option<u8> {
    words.iter().enumerate().rev().find_map(|(pos, &w)| {
        if !matches!(w, "ke" | "to") {
            return None;
        }
        let next = pos + 1;
        let start = if words
            .get(next)
            .is_some_and(|&t| matches!(t, "sekitar" | "about" | "level"))
        {
            next + 1
        } else {
            next
        };
        (start < words.len())
            .then(|| parse_percent_at(words, start))
            .flatten()
    })
}

pub(crate) fn extract_percent(words: &[&str]) -> Option<u8> {
    (0..words.len()).find_map(|i| parse_percent_at(words, i))
}

fn parse_percent_at(words: &[&str], i: usize) -> Option<u8> {
    let w = *words.get(i)?;
    let stripped = w.trim_end_matches('%');
    if let Ok(n) = stripped.parse::<u16>() {
        return Some(n.min(100) as u8);
    }
    let val = match w {
        "nol" | "zero" => Some(0),
        "setengah" | "half" => Some(50),
        _ => parse_spoken_tens_or_units(words, i),
    };
    val.map(|n| n.min(100))
}

pub(crate) fn parse_volume_amount(words: &[&str]) -> u8 {
    for (i, &w) in words.iter().enumerate() {
        if let Some(n) = w.parse::<u16>().ok().filter(|&n| n > 0) {
            return n.min(100) as u8;
        }
        let val = match w {
            "sedikit" | "dikit" | "little" | "bit" => Some(4),
            "setengah" | "half" => Some(50),
            "penuh" | "maksimal" | "maks" | "full" | "max" => Some(100),
            _ => parse_spoken_tens_or_units(words, i),
        };
        if let Some(n) = val {
            return n.clamp(1, 100);
        }
    }
    DEFAULT_VOLUME_STEP
}
