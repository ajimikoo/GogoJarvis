//! Parsing perintah alarm & timer ("pasang alarm jam 7 pagi", "atur alarm 10 menit lagi").
//! Diekstrak dari `intent.rs` agar parser waktu & durasi terisolasi.

use super::intent::{has_any, SEARCH_VERBS};
use super::intent_levels::unit_word;
use super::intent_type::Intent;

fn parse_number_token(w: &str) -> Option<u32> {
    if let Ok(n) = w.parse::<u32>() {
        return Some(n);
    }
    match w {
        "nol" | "zero" => Some(0),
        "sepuluh" | "ten" => Some(10),
        "sebelas" | "eleven" => Some(11),
        "twelve" => Some(12),
        "fifteen" => Some(15),
        "twenty" => Some(20),
        "thirty" => Some(30),
        "forty" => Some(40),
        "fifty" => Some(50),
        _ => unit_word(w).map(u32::from),
    }
}

fn english_tens(w: &str) -> Option<u32> {
    match w {
        "twenty" => Some(20),
        "thirty" => Some(30),
        "forty" => Some(40),
        "fifty" => Some(50),
        "sixty" => Some(60),
        "seventy" => Some(70),
        "eighty" => Some(80),
        "ninety" => Some(90),
        _ => None,
    }
}

fn looks_like_time_start(w: &str) -> bool {
    parse_number_token(w).is_some()
        || english_tens(w).is_some()
        || matches!(w, "jam" | "pukul" | "setengah" | "half" | "in")
        || w.split_once('.')
            .is_some_and(|(h, m)| h.parse::<u32>().is_ok() && m.parse::<u32>().is_ok())
}

fn split_alarm_label<'a>(raw: &'a [&'a str]) -> (&'a [&'a str], String) {
    for (pos, &w) in raw.iter().enumerate() {
        if pos == 0 || !matches!(w, "untuk" | "buat" | "for" | "tentang" | "label") {
            continue;
        }
        // Jangan potong "buat alarm jam 7" atau "set alarm for 7 am" / "for 10 minutes".
        let next = raw.get(pos + 1).copied().unwrap_or("");
        if w == "buat" && matches!(next, "alarm" | "timer" | "weker") {
            continue;
        }
        if matches!(w, "for" | "untuk" | "buat")
            && looks_like_time_start(next)
            && !raw[..pos].iter().any(|&t| looks_like_time_start(t))
        {
            continue;
        }
        return (&raw[..pos], raw[pos + 1..].join(" ").trim().to_string());
    }
    (raw, String::new())
}

fn apply_period(hour: u32, raw: &[&str]) -> u32 {
    if has_any(raw, &["malam"]) {
        if hour == 12 {
            0
        } else if (1..=11).contains(&hour) {
            hour + 12
        } else {
            hour
        }
    } else if has_any(raw, &["sore"]) {
        if (1..=7).contains(&hour) {
            hour + 12
        } else {
            hour
        }
    } else if has_any(raw, &["siang"]) {
        if (1..=5).contains(&hour) {
            hour + 12
        } else {
            hour
        }
    } else if has_any(raw, &["pm"]) {
        if (1..=11).contains(&hour) {
            hour + 12
        } else {
            hour
        }
    } else if has_any(raw, &["pagi", "am"]) {
        if hour == 12 {
            0
        } else {
            hour
        }
    } else {
        hour
    }
}

fn duration_qty(words: &[&str], idx: usize) -> Option<u32> {
    let prev = *words.get(idx.checked_sub(1)?)?;
    if prev == "puluh" {
        let tens = idx.checked_sub(2).and_then(|k| unit_word(words[k]))?;
        return Some(u32::from(tens) * 10);
    }
    if prev == "belas" {
        let ones = idx.checked_sub(2).and_then(|k| unit_word(words[k]))?;
        return Some(10 + u32::from(ones));
    }
    let n = parse_number_token(prev)?;
    if n < 10 {
        if let Some(tens) = (idx >= 3 && words[idx - 2] == "puluh")
            .then(|| unit_word(words[idx - 3]))
            .flatten()
        {
            return Some(u32::from(tens) * 10 + n);
        }
        if let Some(tens) = (idx >= 2).then(|| english_tens(words[idx - 2])).flatten() {
            return Some(tens + n);
        }
    }
    Some(n)
}

/// Parse perintah alarm & timer ("pasang alarm jam 7 pagi", "atur alarm 10 menit lagi",
/// "cek alarm", "batalkan semua alarm").
pub(crate) fn parse_alarm(raw: &[&str]) -> Option<Intent> {
    let (time_words, label) = split_alarm_label(raw);

    // Jangan mengambil alih perintah putar media, pencarian, atau buka aplikasi eksplisit.
    // Dicek pada bagian perintah (sebelum label) agar kata di label seperti "putar musik"
    // dan kata "setel" pada "setel timer" tetap diproses sebagai alarm.
    let explicit_media_verb = time_words.iter().any(|w| {
        matches!(
            *w,
            "putar" | "putarkan" | "putarin" | "puter" | "puterin" | "muter" | "mainkan" | "play"
        )
    });
    if explicit_media_verb
        || has_any(time_words, SEARCH_VERBS)
        || has_any(
            time_words,
            &[
                "buka", "bukakan", "bukain", "open", "youtube", "yutub", "spotify", "spotifai",
                "google", "video", "lagu", "musik", "music", "song",
            ],
        )
    {
        return None;
    }

    let mentions_alarm = has_any(
        time_words,
        &[
            "alarm", "alarmnya", "timer", "timernya", "weker", "wekernya",
        ],
    );
    let wake_verb = has_any(
        time_words,
        &["bangunkan", "bangunin", "ingatkan", "ingetin"],
    );
    if !mentions_alarm && !wake_verb {
        return None;
    }

    let has_set_verb = has_any(
        time_words,
        &[
            "pasang",
            "pasangkan",
            "pasangin",
            "atur",
            "aturkan",
            "set",
            "setel",
            "buat",
            "buatkan",
            "bikin",
            "tambah",
            "nyalakan",
        ],
    );

    let cancel_verbs = [
        "batalkan", "batal", "hapus", "cancel", "delete", "clear", "remove",
    ];
    let stop_ring_verbs = [
        "matikan",
        "matiin",
        "hentikan",
        "hentiin",
        "berhenti",
        "berhentikan",
        "diam",
        "stop",
        "dismiss",
        "silence",
    ];
    let has_cancel = has_any(time_words, &cancel_verbs);
    let has_stop_ring = has_any(time_words, &stop_ring_verbs);

    if mentions_alarm && !has_set_verb && (has_cancel || has_stop_ring) {
        let alarm_nouns = [
            "alarm", "alarmnya", "timer", "timernya", "weker", "wekernya",
        ];
        let prefix_fillers = [
            "tolong", "coba", "please", "oke", "ok", "untuk", "buat", "for",
        ];
        let common_fillers = ["semua", "all", "yang", "jam", "pukul"];
        let ring_modifiers = [
            "sekarang", "now", "cepat", "cepet", "langsung", "please", "dong", "deh", "ya", "aja",
            "saja",
        ];
        let mentions_all = has_any(time_words, &["semua", "all"]);
        let first_noun = time_words.iter().position(|w| alarm_nouns.contains(w));
        let has_leading_verb = first_noun.is_some_and(|n| {
            time_words[..n]
                .iter()
                .any(|w| cancel_verbs.contains(w) || stop_ring_verbs.contains(w))
        });
        let mut rest: Vec<&str> = Vec::new();
        for (i, &w) in time_words.iter().enumerate() {
            let before_or_at_noun = first_noun.map_or(true, |n| i <= n);
            let next_is_alarm = time_words
                .get(i + 1)
                .is_some_and(|n| alarm_nouns.contains(n));
            let skip_ring_tail = !before_or_at_noun
                && (!has_cancel || mentions_all)
                && (ring_modifiers.contains(&w)
                    || (!has_cancel && !has_leading_verb && stop_ring_verbs.contains(&w)));
            if alarm_nouns.contains(&w)
                || common_fillers.contains(&w)
                || (w == "the" && next_is_alarm)
                || (before_or_at_noun
                    && (prefix_fillers.contains(&w)
                        || cancel_verbs.contains(&w)
                        || stop_ring_verbs.contains(&w)))
                || skip_ring_tail
            {
                continue;
            }
            rest.push(w);
        }
        let filter = if !label.is_empty() {
            let trimmed = label.trim();
            if rest.is_empty() {
                (!trimmed.is_empty()).then(|| trimmed.to_string())
            } else {
                Some(format!("{} {trimmed}", rest.join(" ")))
            }
        } else {
            match rest.as_slice() {
                [] => None,
                [h, m]
                    if h.parse::<u32>().is_ok_and(|x| x < 24)
                        && m.parse::<u32>().is_ok_and(|x| x < 60) =>
                {
                    let h = h.parse::<u32>().unwrap();
                    let m = m.parse::<u32>().unwrap();
                    Some(format!("{h:02}.{m:02}"))
                }
                [h] if h.parse::<u32>().is_ok_and(|x| x < 24) => {
                    let h = h.parse::<u32>().unwrap();
                    Some(format!("{h:02}."))
                }
                _ => Some(rest.join(" ")),
            }
        };
        let mentions_all = has_any(time_words, &["semua", "all"]);
        if filter.is_none() && !mentions_all && !has_cancel && has_stop_ring {
            return Some(Intent::StopAlarmRing);
        }
        return Some(Intent::CancelAlarm(filter));
    }

    if mentions_alarm
        && !has_set_verb
        && has_any(
            time_words,
            &[
                "cek", "lihat", "daftar", "list", "show", "ada", "apa", "berapa",
            ],
        )
    {
        return Some(Intent::ListAlarms);
    }

    // 1. Durasi relatif: "10 menit lagi", "1 jam 30 menit", "setengah jam", "30 detik".
    let mut seconds: u64 = 0;
    let mut saw_duration = false;
    for (i, &w) in time_words.iter().enumerate() {
        let mult: u64 = match w {
            "detik" | "second" | "seconds" | "sec" => 1,
            "menit" | "minute" | "minutes" | "min" => 60,
            "jam" | "hour" | "hours" => 3600,
            _ => continue,
        };
        if i == 0 {
            continue;
        }
        if matches!(time_words[i - 1], "setengah" | "half") && mult == 3600 {
            saw_duration = true;
            seconds = seconds.saturating_add(1800);
            continue;
        }
        if let Some(q) = duration_qty(time_words, i) {
            saw_duration = true;
            seconds = seconds.saturating_add(u64::from(q) * mult);
        }
    }
    if saw_duration {
        return (seconds > 0).then_some(Intent::SetAlarmIn { seconds, label });
    }

    // 2. Jam tertentu: "setengah 7 pagi", "jam 06.30", "jam 7 malam", "7:30 pm".
    for (i, &w) in time_words.iter().enumerate() {
        if let Some(n) = (w == "setengah")
            .then(|| time_words.get(i + 1).copied())
            .flatten()
            .and_then(parse_number_token)
            .filter(|n| (1..=12).contains(n))
        {
            let base = if n == 1 { 12 } else { n - 1 };
            let hour = apply_period(base, time_words);
            if hour < 24 {
                return Some(Intent::SetAlarmAt {
                    hour,
                    minute: 30,
                    label,
                });
            }
        }
        if let Some((h, m)) = w
            .split_once('.')
            .and_then(|(h, m)| Some((h.parse::<u32>().ok()?, m.parse::<u32>().ok()?)))
        {
            let hour = apply_period(h, time_words);
            return (hour < 24 && m < 60).then_some(Intent::SetAlarmAt {
                hour,
                minute: m,
                label,
            });
        }
    }
    for (i, &w) in time_words.iter().enumerate() {
        let Some(h) = parse_number_token(w) else {
            continue;
        };
        if h >= 24 {
            continue;
        }
        let minute = match time_words.get(i + 1).copied().and_then(parse_number_token) {
            Some(m) if m < 60 => m,
            Some(_) => return None,
            None => 0,
        };
        let hour = apply_period(h, time_words);
        if hour < 24 {
            return Some(Intent::SetAlarmAt {
                hour,
                minute,
                label,
            });
        }
    }
    None
}
