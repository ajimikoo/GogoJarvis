//! Membaca lama waktu ("10 menit", "satu setengah jam", "half an hour") dan jam
//! ("jam 6 pagi", "jam setengah tujuh", "7.30 pm") dari kata-kata perintah.
//! Murni teks, tanpa efek samping.

fn small(w: &str) -> Option<f64> {
    Some(match w {
        "nol" | "zero" => 0.0,
        "satu" | "se" | "one" | "a" | "an" => 1.0,
        "dua" | "two" => 2.0,
        "tiga" | "three" => 3.0,
        "empat" | "four" => 4.0,
        "lima" | "five" => 5.0,
        "enam" | "six" => 6.0,
        "tujuh" | "seven" => 7.0,
        "delapan" | "eight" => 8.0,
        "sembilan" | "nine" => 9.0,
        "sepuluh" | "ten" => 10.0,
        "sebelas" | "eleven" => 11.0,
        "twelve" => 12.0,
        "thirteen" => 13.0,
        "fourteen" => 14.0,
        "fifteen" => 15.0,
        "sixteen" => 16.0,
        "seventeen" => 17.0,
        "eighteen" => 18.0,
        "nineteen" => 19.0,
        _ => return None,
    })
}

fn tens(w: &str) -> Option<f64> {
    Some(match w {
        "twenty" => 20.0,
        "thirty" => 30.0,
        "forty" => 40.0,
        "fifty" => 50.0,
        "sixty" => 60.0,
        _ => return None,
    })
}

/// Angka yang dimulai di `words[i]`: (nilai, jumlah kata yang dipakai).
/// "dua puluh lima" → 25, "satu setengah" → 1,5, "setengah" → 0,5, "15" → 15.
pub fn number_at(words: &[&str], i: usize) -> Option<(f64, usize)> {
    let w = *words.get(i)?;
    let next = |k: usize| words.get(i + k).copied();
    let (mut value, mut used) = if let Ok(n) = w.replace(',', ".").parse::<f64>() {
        (n, 1)
    } else if matches!(w, "setengah" | "half") {
        (0.5, 1)
    } else if matches!(w, "seperempat" | "quarter") {
        (0.25, 1)
    } else if let Some(t) = tens(w) {
        match next(1).and_then(small).filter(|v| *v >= 1.0 && *v < 10.0) {
            Some(u) => (t + u, 2),
            None => (t, 1),
        }
    } else {
        let u = small(w)?;
        // "a"/"an" hanya angka kalau langsung diikuti satuan ("an hour").
        if matches!(w, "a" | "an") && !next(1).is_some_and(|n| unit_secs(n).is_some()) {
            return None;
        }
        match next(1) {
            Some("belas") if u < 10.0 => (10.0 + u, 2),
            Some("puluh") if u < 10.0 => match next(2).and_then(small).filter(|v| *v < 10.0) {
                Some(o) if o >= 1.0 => (u * 10.0 + o, 3),
                _ => (u * 10.0, 2),
            },
            _ => (u, 1),
        }
    };
    // "satu setengah jam" = 1,5 jam.
    if value >= 1.0 && matches!(next(used), Some("setengah" | "half")) {
        value += 0.5;
        used += 1;
    }
    // "half an hour": lewati "a"/"an" setelah "half".
    if value == 0.5 && matches!(next(used), Some("a" | "an")) {
        used += 1;
    }
    Some((value, used))
}

fn unit_secs(w: &str) -> Option<u64> {
    Some(match w {
        "detik" | "second" | "seconds" | "sec" | "secs" | "dtk" => 1,
        "menit" | "minute" | "minutes" | "min" | "mins" | "mnt" => 60,
        "jam" | "hour" | "hours" | "hr" | "hrs" => 3600,
        _ => return None,
    })
}

/// Lama waktu dalam detik. "1 jam 30 menit" dijumlahkan. Satu angka tanpa satuan
/// ("timer 10") dianggap menit. `None` kalau tidak ada angka sama sekali.
pub fn duration_secs(words: &[&str]) -> Option<u64> {
    let mut total = 0f64;
    let mut found = false;
    let mut bare: Option<f64> = None;
    let mut i = 0;
    while i < words.len() {
        if let Some((n, used)) = number_at(words, i) {
            if let Some(unit) = words.get(i + used).and_then(|w| unit_secs(w)) {
                total += n * unit as f64;
                found = true;
                i += used + 1;
                continue;
            }
            bare.get_or_insert(n);
            i += used;
            continue;
        }
        i += 1;
    }
    if !found {
        total = bare? * 60.0;
    }
    let secs = total.round() as u64;
    (secs > 0).then_some(secs.min(24 * 3600))
}

/// Jam yang disebut, dalam format 24 jam (jam, menit), sudah memperhitungkan
/// pagi/siang/sore/malam dan am/pm. Tanpa keterangan, jam ≤ 12 yang sudah lewat hari
/// ini diartikan sore/malam kalau itu masih akan datang (jam sekarang `now_h`:`now_m`).
pub fn clock_time(words: &[&str], now_h: u32, now_m: u32) -> Option<(u32, u32)> {
    // Cari angka setelah "jam"/"pukul"/"at", atau angka berformat 7.30.
    let mut start = None;
    for (i, w) in words.iter().enumerate() {
        if matches!(*w, "jam" | "pukul" | "at") && number_at(words, i + 1).is_some() {
            start = Some(i + 1);
            break;
        }
    }
    let start = start.or_else(|| {
        words.iter().position(|w| {
            w.split_once(['.', ':'])
                .is_some_and(|(a, b)| a.parse::<u32>().is_ok() && b.parse::<u32>().is_ok())
        })
    })?;

    let w = words[start];
    // "05.45" (nol di depan) jelas format 24 jam.
    let explicit24 = w.starts_with('0') && w.len() > 1;
    let (mut h, mut m, mut next) = if let Some((a, b)) = w.split_once(['.', ':']) {
        (a.parse::<u32>().ok()?, b.parse::<u32>().ok()?, start + 1)
    } else if matches!(w, "setengah" | "half") {
        // "jam setengah tujuh" = 6.30 (bahasa Indonesia: setengah menuju jam berikutnya).
        let (n, used) = number_at(words, start + 1)?;
        let hour = (n as u32).checked_sub(1).unwrap_or(23);
        (hour, 30, start + 1 + used)
    } else {
        let (n, used) = number_at(words, start)?;
        if n.fract() != 0.0 {
            return None;
        }
        (n as u32, 0, start + used)
    };
    // "jam 7 30", "jam tujuh lewat lima belas", "jam 7 kurang 15".
    match words.get(next).copied() {
        Some("lewat" | "lebih" | "past") => {
            if let Some((n, used)) = number_at(words, next + 1) {
                m = n as u32;
                next += 1 + used;
            }
        }
        Some("kurang") => {
            if let Some((n, used)) = number_at(words, next + 1) {
                let n = n as u32;
                if (1..60).contains(&n) {
                    h = (h + 23) % 24;
                    m = 60 - n;
                    next += 1 + used;
                }
            }
        }
        Some(x) if m == 0 && unit_secs(x).is_none() => {
            if let Some((n, used)) = number_at(words, next) {
                if n.fract() == 0.0 && (n as u32) < 60 {
                    m = n as u32;
                    next += used;
                }
            }
        }
        _ => {}
    }
    if words
        .get(next)
        .is_some_and(|w| matches!(*w, "menit" | "minute" | "minutes"))
    {
        next += 1;
    }
    if h > 23 || m > 59 {
        return None;
    }
    let period = words[next.min(words.len())..]
        .iter()
        .chain(words[..start].iter())
        .find_map(|w| match *w {
            "pagi" | "am" | "subuh" => Some("pagi"),
            "siang" => Some("siang"),
            "sore" => Some("sore"),
            "malam" | "pm" => Some("malam"),
            _ => None,
        });
    match period {
        Some("pagi") if h == 12 => h = 0,
        Some("siang") if h < 11 => h += 12,
        Some("sore") if h < 12 => h += 12,
        // "jam 12 malam" = 00.00; "jam 2 malam" = 02.00; "jam 9 malam" = 21.00.
        Some("malam") if h == 12 => h = 0,
        Some("malam") if (5..12).contains(&h) => h += 12,
        None if h <= 12 && !explicit24 => {
            let passed = (h, m) <= (now_h, now_m);
            if h < 12 && passed && (h + 12, m) > (now_h, now_m) {
                h += 12;
            }
        }
        _ => {}
    }
    Some((h % 24, m))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(s: &str) -> Vec<&str> {
        s.split(' ').collect()
    }

    #[test]
    fn durations() {
        assert_eq!(duration_secs(&w("timer 10 menit")), Some(600));
        assert_eq!(duration_secs(&w("timer lima menit")), Some(300));
        assert_eq!(duration_secs(&w("timer dua puluh lima menit")), Some(1500));
        assert_eq!(duration_secs(&w("timer setengah jam")), Some(1800));
        assert_eq!(duration_secs(&w("timer satu setengah jam")), Some(5400));
        assert_eq!(duration_secs(&w("timer 1 jam 30 menit")), Some(5400));
        assert_eq!(duration_secs(&w("timer 45 detik")), Some(45));
        assert_eq!(duration_secs(&w("timer lima belas menit")), Some(900));
        assert_eq!(
            duration_secs(&w("set a timer for half an hour")),
            Some(1800)
        );
        assert_eq!(
            duration_secs(&w("timer for twenty five minutes")),
            Some(1500)
        );
        assert_eq!(duration_secs(&w("timer an hour")), Some(3600));
        assert_eq!(duration_secs(&w("timer 10")), Some(600));
        assert_eq!(duration_secs(&w("pasang timer")), None);
    }

    #[test]
    fn clock_times() {
        // Sekarang 14.00.
        let at = |s: &str| clock_time(&w(s), 14, 0);
        assert_eq!(at("alarm jam 6 pagi"), Some((6, 0)));
        assert_eq!(at("alarm jam 7.30"), Some((19, 30)));
        assert_eq!(at("alarm jam 18 45"), Some((18, 45)));
        assert_eq!(at("alarm jam setengah tujuh pagi"), Some((6, 30)));
        assert_eq!(at("alarm jam 9 malam"), Some((21, 0)));
        assert_eq!(at("alarm jam 12 malam"), Some((0, 0)));
        assert_eq!(at("alarm jam 1 siang"), Some((13, 0)));
        assert_eq!(at("alarm jam 4 sore"), Some((16, 0)));
        assert_eq!(at("alarm jam 3"), Some((15, 0)));
        assert_eq!(at("alarm jam 7 kurang 15"), Some((18, 45)));
        assert_eq!(at("alarm jam tujuh lewat sepuluh pagi"), Some((7, 10)));
        assert_eq!(at("wake me at 6 am"), Some((6, 0)));
        assert_eq!(at("alarm at 7.15 pm"), Some((19, 15)));
        assert_eq!(at("alarm 05.45"), Some((5, 45)));
        assert_eq!(at("pasang alarm"), None);
        // Pagi hari: "jam 9" berarti 09.00 yang masih akan datang.
        assert_eq!(clock_time(&w("alarm jam 9"), 7, 0), Some((9, 0)));
    }
}
