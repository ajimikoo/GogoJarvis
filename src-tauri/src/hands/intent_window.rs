//! Parsing perintah jendela: kecilkan, besarkan, dan susun-aturnya (minimize, maximize, arrange).
//! Diekstrak dari `intent.rs` agar bagian jendela mudah dipelihara terpisah.

use super::intent_type::{Intent, WindowSlot};

/// Kata kerja kecilkan jendela.
const MINIMIZE_VERBS: &[&str] = &[
    "minimize",
    "minimise",
    "minimalkan",
    "minimalin",
    "minimkan",
];

/// Kata kerja besarkan jendela.
const MAXIMIZE_VERBS: &[&str] = &[
    "maximize",
    "maximise",
    "maksimalkan",
    "maksimalin",
    "maksimumkan",
];

/// Kata kerja umum ("kecilkan font", "besarkan tulisan"): hanya dianggap perintah jendela
/// kalau kata "jendela"/"window" disebut.
const SHRINK_VERBS: &[&str] = &["kecilkan", "kecilin", "perkecil"];
const GROW_VERBS: &[&str] = &["besarkan", "gedein", "perbesar", "penuhkan"];

/// Kata kerja susun-atur jendela (snap / tile / dock / pindah).
const ARRANGE_VERBS: &[&str] = &[
    "snap",
    "tile",
    "dock",
    "move",
    "put",
    "place",
    "shift",
    "geser",
    "geserin",
    "pindah",
    "pindahkan",
    "pindahin",
    "taruh",
    "taro",
    "letakkan",
    "tempel",
    "tempelin",
    "posisikan",
    "jajar",
    "jajarkan",
    "ratakan",
];

/// Target "semua jendela" untuk minimize: artinya tampilkan desktop.
pub(crate) fn is_all_windows(target: &str) -> bool {
    matches!(
        target.trim(),
        "semua" | "semuanya" | "semua jendela" | "all" | "all windows" | "everything"
    )
}

/// "minimize chrome", "kecilkan jendela ini", "maximize" → Some(intent).
/// Target `None` = jendela yang sedang aktif.
pub(crate) fn parse_window(norm: &str, w: &[&str]) -> Option<Intent> {
    let first = *w.first()?;
    let window_word = super::intent::has_any(w, &["jendela", "window"]);
    let max = if MAXIMIZE_VERBS.contains(&first) || (window_word && GROW_VERBS.contains(&first)) {
        true
    } else if MINIMIZE_VERBS.contains(&first) || (window_word && SHRINK_VERBS.contains(&first)) {
        false
    } else {
        return None;
    };
    let rest = norm.split_once(' ').map_or("", |(_, r)| r);
    let target: Vec<&str> = rest
        .split(' ')
        .filter(|x| {
            !x.is_empty()
                && !matches!(
                    *x,
                    "jendela"
                        | "jendelanya"
                        | "window"
                        | "aplikasi"
                        | "app"
                        | "tab"
                        | "ini"
                        | "itu"
                        | "aktif"
                        | "active"
                        | "this"
                        | "current"
                        | "yang"
                        | "lagi"
                        | "layar"
                        | "penuh"
                )
        })
        .collect();
    let target = (!target.is_empty()).then(|| target.join(" "));
    // "minimize aplikasi Everything" tetap nama aplikasi, bukan semua jendela.
    let named_app = super::intent::has_any(w, &["aplikasi", "app"]);
    if !max && !named_app && target.as_deref().is_some_and(is_all_windows) {
        return Some(Intent::ShowDesktop);
    }
    Some(if max {
        Intent::Maximize(target)
    } else {
        Intent::Minimize(target)
    })
}

fn extract_window_target(tokens: &[&str], extra_drop: &[&str]) -> Option<String> {
    let mut consumed_verb = tokens.first().is_some_and(|w| ARRANGE_VERBS.contains(w));
    let iter = if consumed_verb { &tokens[1..] } else { tokens };
    let mut target: Vec<&str> = Vec::new();
    for &w in iter {
        if w.is_empty() || extra_drop.contains(&w) {
            continue;
        }
        if !consumed_verb && ARRANGE_VERBS.contains(&w) {
            consumed_verb = true;
            continue;
        }
        if matches!(
            w,
            "jendela"
                | "jendelanya"
                | "window"
                | "aplikasi"
                | "app"
                | "ini"
                | "itu"
                | "aktif"
                | "active"
                | "this"
                | "current"
                | "yang"
                | "lagi"
                | "ke"
                | "di"
                | "to"
                | "on"
                | "the"
        ) {
            continue;
        }
        target.push(w);
    }
    (!target.is_empty()).then(|| target.join(" "))
}

fn within_unverbed_slot_budget(has_verb: bool, has_win_word: bool, target: Option<&str>) -> bool {
    has_verb || has_win_word || target.is_none_or(|t| t.split(' ').count() <= 2)
}

fn parse_side_slot_suffix(w: &[&str]) -> Option<(usize, WindowSlot)> {
    let mut trim = w.len();
    while trim > 1
        && matches!(
            w[trim - 1],
            "half" | "side" | "screen" | "layar" | "monitor"
        )
    {
        trim -= 1;
    }
    let last = *w.get(trim.checked_sub(1)?)?;
    let slot = match last {
        "kiri" | "left" => WindowSlot::Left,
        "kanan" | "right" => WindowSlot::Right,
        "tengah" | "center" | "centre" => WindowSlot::Center,
        _ => return None,
    };
    Some((trim, slot))
}

/// "chrome kiri", "snap word left", "geser ke kanan", "pindahkan ke layar lain".
pub(crate) fn parse_arrange_window(w: &[&str]) -> Option<Intent> {
    if w.is_empty() {
        return None;
    }
    if matches!(
        w[0],
        "apa"
            | "apakah"
            | "kenapa"
            | "mengapa"
            | "siapa"
            | "dimana"
            | "bagaimana"
            | "gimana"
            | "kapan"
            | "what"
            | "why"
            | "how"
            | "who"
            | "where"
            | "when"
            | "is"
            | "are"
            | "does"
    ) {
        return None;
    }
    if super::intent::has_any(
        w,
        &[
            "suara",
            "volume",
            "audio",
            "speaker",
            "headset",
            "mic",
            "mikrofon",
            "otak",
            "jantung",
            "tangan",
            "kaki",
            "mata",
            "belok",
            "turn",
            "jalan",
            "arah",
            "lirik",
            "lagu",
            "music",
            "musik",
            "font",
            "teks",
            "tulisan",
            "kecerahan",
            "brightness",
            "screenshot",
            "tangkapan",
            "potong",
        ],
    ) {
        return None;
    }
    let has_verb = super::intent::has_any(w, ARRANGE_VERBS);
    let has_win_word = super::intent::has_any(w, &["jendela", "window", "aplikasi", "app"]);
    let side_match = parse_side_slot_suffix(w);

    if side_match.is_none()
        && super::intent::has_any(w, &["layar", "monitor", "screen"])
        && super::intent::has_any(
            w,
            &["sebelah", "lain", "berikutnya", "other", "next", "second"],
        )
    {
        let target = extract_window_target(
            w,
            &[
                "layar",
                "monitor",
                "screen",
                "sebelah",
                "lain",
                "lainnya",
                "berikutnya",
                "other",
                "next",
                "second",
            ],
        );
        if within_unverbed_slot_budget(has_verb, has_win_word, target.as_deref()) {
            return Some(Intent::ArrangeWindow {
                target,
                slot: WindowSlot::OtherMonitor,
            });
        }
        return None;
    }

    let (trim, slot) = side_match?;
    let head = &w[..trim - 1];
    let target = extract_window_target(
        head,
        &[
            "sebelah", "sisi", "bagian", "setengah", "separuh", "half", "side", "layar", "screen",
            "monitor",
        ],
    );
    within_unverbed_slot_budget(has_verb, has_win_word, target.as_deref())
        .then_some(Intent::ArrangeWindow { target, slot })
}
