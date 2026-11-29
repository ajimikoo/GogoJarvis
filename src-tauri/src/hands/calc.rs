//! Kalkulator & konversi satuan suara offline (tanpa AI/internet).
//!
//! Contoh yang langsung dihitung lokal:
//! - "Berapa 125 kali 18?" → 2.250
//! - "20 persen dari 450 ribu berapa?" → 90.000
//! - "Diskon 30 persen dari 200 ribu" → 140.000
//! - "Akar 144 berapa?" → 12
//! - "50 km berapa meter?" → 50.000 meter
//! - "100 fahrenheit berapa celcius?" → 37,7778 celcius

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CalcResult {
    /// Balasan yang diucapkan Jarvis.
    pub reply: String,
    /// Label ringkas untuk overlay Dynamic Island (mis. "Kalkulator · 2.250").
    pub action: String,
}

/// Evaluasi ucapan matematika, persentase, atau konversi satuan secara offline.
/// Mengembalikan `None` jika kalimat bukan perhitungan/konversi.
pub fn evaluate(raw: &str, en: bool) -> Option<CalcResult> {
    let cleaned = clean_query(raw);
    if cleaned.is_empty() {
        return None;
    }
    if let Some(res) = try_percentage(&cleaned, en) {
        return Some(res);
    }
    if let Some(res) = try_unit_conversion(&cleaned, en) {
        return Some(res);
    }
    try_arithmetic(&cleaned, en)
}

/// Bersihkan tanda tanya, kata pembuka ("berapa", "hitung"), dan kata penutup ("berapa ya").
fn clean_query(raw: &str) -> String {
    let mut s = raw
        .trim()
        .trim_end_matches(['?', '!', '.'])
        .to_lowercase()
        .replace('×', " * ")
        .replace('÷', " / ")
        .replace('−', " - ")
        .replace('%', " persen ");

    // Pisahkan operator simbol yang menempel dengan angka, kecuali titik/koma desimal
    // dan tanda eksponen notasi ilmiah (mis. `1e-3` atau `2.5e+4`).
    let mut spaced = String::with_capacity(s.len() + 16);
    let chars: Vec<char> = s.chars().collect();
    for (i, &c) in chars.iter().enumerate() {
        let exponent_sign = matches!(c, '+' | '-')
            && i >= 2
            && chars[i - 1] == 'e'
            && chars[i - 2].is_ascii_digit()
            && chars.get(i + 1).is_some_and(|n| n.is_ascii_digit());
        if exponent_sign {
            spaced.push(c);
        } else if matches!(c, '+' | '-' | '*' | '/' | '^' | '(' | ')') {
            spaced.push(' ');
            spaced.push(c);
            spaced.push(' ');
        } else {
            spaced.push(c);
        }
    }
    s = spaced.split_whitespace().collect::<Vec<_>>().join(" ");

    let leading = [
        "tolong hitungkan ",
        "tolong hitung ",
        "coba hitungkan ",
        "coba hitung ",
        "berapa hasil dari ",
        "berapa hasil ",
        "berapa nilai ",
        "berapakah ",
        "berapa ",
        "hasil dari ",
        "hasil ",
        "hitungkan ",
        "hitung ",
        "kalkulasi ",
        "konversikan ",
        "konversi ",
        "ubah ",
        "what is ",
        "what's ",
        "whats ",
        "how much is ",
        "how many is ",
        "calculate ",
        "compute ",
        "convert ",
    ];
    let mut changed = true;
    while changed {
        changed = false;
        for p in leading {
            if let Some(rest) = s.strip_prefix(p) {
                s = rest.trim().to_string();
                changed = true;
                break;
            }
        }
    }
    let trailing = [
        " sama dengan berapa",
        " hasilnya berapa",
        " itu berapa",
        " jadi berapa",
        " berapa ya",
        " berapa dong",
        " berapa sih",
        " berapa",
        " hasilnya",
        " dong",
        " ya",
    ];
    changed = true;
    while changed {
        changed = false;
        for suf in trailing {
            if let Some(rest) = s.strip_suffix(suf) {
                s = rest.trim().to_string();
                changed = true;
                break;
            }
        }
    }
    s
}

/// Format angka rapi dengan pemisah ribuan (`2.250` untuk ID, `2,250` untuk EN).
pub fn format_number(val: f64, en: bool) -> String {
    if !val.is_finite() {
        return String::new();
    }
    let rounded = if (val - val.round()).abs() < 1e-9 {
        val.round()
    } else {
        (val * 10_000.0).round() / 10_000.0
    };
    let neg = rounded < 0.0;
    let abs = rounded.abs();
    let int_part = abs.trunc() as u64;
    let frac = abs - abs.trunc();

    let raw_int = int_part.to_string();
    let sep = if en { ',' } else { '.' };
    let dec = if en { '.' } else { ',' };
    let mut with_sep = String::with_capacity(raw_int.len() + raw_int.len() / 3);
    for (idx, ch) in raw_int.chars().rev().enumerate() {
        if idx > 0 && idx % 3 == 0 {
            with_sep.push(sep);
        }
        with_sep.push(ch);
    }
    let int_fmt: String = with_sep.chars().rev().collect();

    let out = if frac > 1e-9 {
        let f_str = format!("{frac:.4}");
        let trimmed = f_str.trim_start_matches("0.").trim_end_matches('0');
        if trimmed.is_empty() {
            int_fmt
        } else {
            format!("{int_fmt}{dec}{trimmed}")
        }
    } else {
        int_fmt
    };
    if neg && out != "0" {
        format!("-{out}")
    } else {
        out
    }
}

/// Parse angka mentah (`"450.000"`, `"12,5"`, `"12.5"`, `"1,234.5"`, `"-40"`).
fn parse_raw_number(tok: &str) -> Option<f64> {
    let trimmed =
        tok.trim_matches(|c: char| !c.is_ascii_digit() && !matches!(c, '.' | ',' | '+' | '-'));
    let (neg, t) = if let Some(rest) = trimmed.strip_prefix('-') {
        (true, rest)
    } else if let Some(rest) = trimmed.strip_prefix('+') {
        (false, rest)
    } else {
        (false, trimmed)
    };
    if t.is_empty() || !t.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    let apply_sign = |v: f64| if neg { -v } else { v };
    // Cek pemisah ribuan Indonesia seperti `450.000` atau `1.250.000`.
    let dot_parts: Vec<&str> = t.split('.').collect();
    if dot_parts.len() >= 2
        && !t.contains(',')
        && dot_parts[0].len() <= 3
        && !dot_parts[0].is_empty()
        && dot_parts[1..]
            .iter()
            .all(|p| p.len() == 3 && p.chars().all(|c| c.is_ascii_digit()))
    {
        return dot_parts.concat().parse::<f64>().ok().map(apply_sign);
    }
    // Cek koma ribuan Inggris seperti `450,000`.
    let comma_parts: Vec<&str> = t.split(',').collect();
    if comma_parts.len() >= 2
        && !t.contains('.')
        && comma_parts[0].len() <= 3
        && !comma_parts[0].is_empty()
        && comma_parts[1..]
            .iter()
            .all(|p| p.len() == 3 && p.chars().all(|c| c.is_ascii_digit()))
    {
        return comma_parts.concat().parse::<f64>().ok().map(apply_sign);
    }
    // Pemisah campuran: separator yang muncul paling kanan adalah desimal
    // (`1,234.5` → EN, `1.234,5` → ID).
    if t.contains('.') && t.contains(',') {
        let normalized = match (t.rfind('.'), t.rfind(',')) {
            (Some(d), Some(c)) if d > c => t.replace(',', ""),
            _ => t.replace('.', "").replace(',', "."),
        };
        return normalized.parse::<f64>().ok().map(apply_sign);
    }
    t.replace(',', ".").parse::<f64>().ok().map(apply_sign)
}

fn word_unit(w: &str) -> Option<f64> {
    Some(match w {
        "nol" | "kosong" | "zero" => 0.0,
        "satu" | "one" => 1.0,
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
        "twenty" => 20.0,
        "thirty" => 30.0,
        "forty" => 40.0,
        "fifty" => 50.0,
        "sixty" => 60.0,
        "seventy" => 70.0,
        "eighty" => 80.0,
        "ninety" => 90.0,
        "setengah" | "half" => 0.5,
        _ => return None,
    })
}

fn word_scale(w: &str) -> Option<f64> {
    Some(match w {
        "ratus" | "hundred" => 100.0,
        "ribu" | "rb" | "thousand" | "k" => 1_000.0,
        "juta" | "jt" | "million" => 1_000_000.0,
        "miliar" | "milyar" | "billion" => 1_000_000_000.0,
        _ => return None,
    })
}

fn word_se_scale(w: &str) -> Option<f64> {
    Some(match w {
        "seratus" => 100.0,
        "seribu" => 1_000.0,
        "sejuta" => 1_000_000.0,
        "semiliar" | "semilyar" => 1_000_000_000.0,
        _ => return None,
    })
}

/// Baca satu angka (digit atau kata Indonesia/Inggris) mulai dari `tokens[start]`,
/// mengembalikan `(nilai, posisi_berikutnya)`.
fn consume_number(tokens: &[&str], start: usize) -> Option<(f64, usize)> {
    let mut i = start;
    let mut total = 0.0f64;
    let mut hundreds = 0.0f64;
    let mut current = 0.0f64;
    let mut any = false;

    while i < tokens.len() {
        let w = tokens[i];
        if let Some(n) = parse_raw_number(w) {
            // Tangani `"12 koma 5"` / `"12 point 5"`.
            let decimal_part = (i + 2 < tokens.len()
                && matches!(tokens[i + 1], "koma" | "point" | "titik")
                && tokens[i + 2].chars().all(|c| c.is_ascii_digit()))
            .then(|| format!("{n}.{}", tokens[i + 2]).parse::<f64>().ok())
            .flatten();
            if let Some(combined) = decimal_part {
                current += combined;
                any = true;
                i += 3;
                continue;
            }
            current += n;
            any = true;
            i += 1;
            continue;
        }
        if let Some(v) = word_se_scale(w) {
            if v >= 1_000.0 {
                total += hundreds + current + v;
                hundreds = 0.0;
                current = 0.0;
            } else {
                hundreds += v;
            }
            any = true;
            i += 1;
            continue;
        }
        if let Some(u) = word_unit(w) {
            // Tangani `"dua setengah juta"` → 2.5 juta.
            if w == "setengah" && any && current > 0.0 {
                current += 0.5;
            } else {
                current += u;
            }
            any = true;
            i += 1;
            continue;
        }
        if w == "belas" && any {
            current += 10.0;
            i += 1;
            continue;
        }
        if w == "puluh" && any {
            // Hanya kalikan digit puluhan aktif, jangan mengalikan ratusan yang sudah selesai.
            current *= 10.0;
            i += 1;
            continue;
        }
        if let Some(sc) = word_scale(w) {
            if !any {
                break;
            }
            if sc >= 1_000.0 {
                let group = hundreds + current;
                total += (if group == 0.0 { 1.0 } else { group }) * sc;
                hundreds = 0.0;
                current = 0.0;
            } else {
                hundreds += (if current == 0.0 { 1.0 } else { current }) * sc;
                current = 0.0;
            }
            i += 1;
            continue;
        }
        break;
    }

    if any {
        Some((total + hundreds + current, i))
    } else {
        None
    }
}

fn parse_signed_number(tokens: &[&str]) -> Option<f64> {
    if tokens.is_empty() {
        return None;
    }
    let (neg, start) = match tokens[0] {
        "-" | "minus" => (true, 1),
        "+" | "plus" => (false, 1),
        _ => (false, 0),
    };
    let (val, end) = consume_number(tokens, start)?;
    (end == tokens.len()).then_some(if neg { -val } else { val })
}

fn parse_whole_number(s: &str) -> Option<f64> {
    let tokens: Vec<&str> = s.split_whitespace().collect();
    parse_signed_number(&tokens)
}

/// Hitung persentase:
/// - "20 persen dari 450 ribu"
/// - "diskon 30 persen dari 200 ribu" / "200 ribu diskon 30 persen"
/// - "100 ribu tambah 11 persen" / "100 ribu kurang 20 persen"
fn try_percentage(s: &str, en: bool) -> Option<CalcResult> {
    let norm = s.replace("percent", "persen");
    if !norm.contains("persen") {
        return None;
    }
    let label = if en { "Calculator" } else { "Kalkulator" };

    // 1. "diskon / potongan X persen dari Y"
    for prefix in ["diskon ", "potongan ", "discount "] {
        let split = norm.strip_prefix(prefix).and_then(|rest| {
            rest.split_once(" persen dari ")
                .or_else(|| rest.split_once(" persen of "))
        });
        if let Some((pct_s, base_s)) = split {
            let pct = parse_whole_number(pct_s)?;
            let base = parse_whole_number(base_s)?;
            let cut = base * pct / 100.0;
            let final_val = base - cut;
            let f_final = format_number(final_val, en);
            let f_cut = format_number(cut, en);
            let reply = if en {
                format!("After {pct}% discount, the total is {f_final} (saving {f_cut}).")
            } else {
                format!("Setelah diskon {pct} persen, jadinya {f_final} (potongan {f_cut}).")
            };
            return Some(CalcResult {
                reply,
                action: format!("{label} · {f_final}"),
            });
        }
    }

    // 2. "Y diskon X persen"
    let suffix_disc = norm
        .split_once(" diskon ")
        .or_else(|| norm.split_once(" potongan "))
        .or_else(|| norm.split_once(" discount "))
        .and_then(|(base_s, right)| Some((base_s, right.strip_suffix(" persen")?)));
    if let Some((base_s, pct_s)) = suffix_disc {
        let base = parse_whole_number(base_s)?;
        let pct = parse_whole_number(pct_s)?;
        let cut = base * pct / 100.0;
        let final_val = base - cut;
        let f_final = format_number(final_val, en);
        let f_cut = format_number(cut, en);
        let reply = if en {
            format!("After {pct}% discount, the total is {f_final} (saving {f_cut}).")
        } else {
            format!("Setelah diskon {pct} persen, jadinya {f_final} (potongan {f_cut}).")
        };
        return Some(CalcResult {
            reply,
            action: format!("{label} · {f_final}"),
        });
    }

    // 3. "X persen dari Y" / "X persen of Y"
    if let Some((pct_s, base_s)) = norm
        .split_once(" persen dari ")
        .or_else(|| norm.split_once(" persen of "))
    {
        let pct = parse_whole_number(pct_s)?;
        let base = parse_whole_number(base_s)?;
        let ans = base * pct / 100.0;
        let f_ans = format_number(ans, en);
        let f_pct = format_number(pct, en);
        let f_base = format_number(base, en);
        let reply = if en {
            format!("{f_pct} percent of {f_base} is {f_ans}.")
        } else {
            format!("{f_pct} persen dari {f_base} adalah {f_ans}.")
        };
        return Some(CalcResult {
            reply,
            action: format!("{label} · {f_ans}"),
        });
    }

    // 4. "Y tambah/kurang X persen"
    for (sep, add) in [
        (" tambah ", true),
        (" ditambah ", true),
        (" plus ", true),
        (" + ", true),
        (" kurang ", false),
        (" dikurang ", false),
        (" dikurangi ", false),
        (" minus ", false),
        (" - ", false),
    ] {
        let parts = norm
            .split_once(sep)
            .and_then(|(base_s, right)| Some((base_s, right.strip_suffix(" persen")?)));
        if let Some((base_s, pct_s)) = parts {
            let base = parse_whole_number(base_s)?;
            let pct = parse_whole_number(pct_s)?;
            let delta = base * pct / 100.0;
            let ans = if add { base + delta } else { base - delta };
            let f_ans = format_number(ans, en);
            let reply = if en {
                format!("The result is {f_ans}.")
            } else {
                format!("Hasilnya {f_ans}.")
            };
            return Some(CalcResult {
                reply,
                action: format!("{label} · {f_ans}"),
            });
        }
    }

    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum UnitKind {
    Length,
    Mass,
    Temp,
    Time,
    Data,
    Volume,
}

#[derive(Debug, Clone, Copy)]
struct Unit {
    kind: UnitKind,
    /// Faktor ke satuan dasar (meter, gram, detik, byte, liter). Tidak dipakai untuk suhu.
    factor: f64,
    code: &'static str,
    name_id: &'static str,
    name_en: &'static str,
}

fn parse_unit(raw: &str) -> Option<Unit> {
    let u = raw.trim();
    Some(match u {
        // Panjang (dasar: meter)
        "mm" | "milimeter" | "millimeter" | "millimeters" => Unit {
            kind: UnitKind::Length,
            factor: 0.001,
            code: "mm",
            name_id: "milimeter",
            name_en: "millimeters",
        },
        "cm" | "centimeter" | "sentimeter" | "centimeters" => Unit {
            kind: UnitKind::Length,
            factor: 0.01,
            code: "cm",
            name_id: "sentimeter",
            name_en: "centimeters",
        },
        "m" | "meter" | "meters" => Unit {
            kind: UnitKind::Length,
            factor: 1.0,
            code: "m",
            name_id: "meter",
            name_en: "meters",
        },
        "km" | "kilometer" | "kilometers" => Unit {
            kind: UnitKind::Length,
            factor: 1000.0,
            code: "km",
            name_id: "kilometer",
            name_en: "kilometers",
        },
        "in" | "inci" | "inch" | "inches" => Unit {
            kind: UnitKind::Length,
            factor: 0.0254,
            code: "in",
            name_id: "inci",
            name_en: "inches",
        },
        "ft" | "kaki" | "foot" | "feet" => Unit {
            kind: UnitKind::Length,
            factor: 0.3048,
            code: "ft",
            name_id: "kaki",
            name_en: "feet",
        },
        "mil" | "mile" | "miles" => Unit {
            kind: UnitKind::Length,
            factor: 1609.344,
            code: "mi",
            name_id: "mil",
            name_en: "miles",
        },
        // Massa (dasar: gram)
        "mg" | "miligram" | "milligram" | "milligrams" => Unit {
            kind: UnitKind::Mass,
            factor: 0.001,
            code: "mg",
            name_id: "miligram",
            name_en: "milligrams",
        },
        "g" | "gr" | "gram" | "grams" => Unit {
            kind: UnitKind::Mass,
            factor: 1.0,
            code: "g",
            name_id: "gram",
            name_en: "grams",
        },
        "ons" => Unit {
            kind: UnitKind::Mass,
            factor: 100.0,
            code: "ons",
            name_id: "ons",
            name_en: "hectograms",
        },
        "kg" | "kilo" | "kilogram" | "kilograms" => Unit {
            kind: UnitKind::Mass,
            factor: 1000.0,
            code: "kg",
            name_id: "kilogram",
            name_en: "kilograms",
        },
        "ton" | "tons" => Unit {
            kind: UnitKind::Mass,
            factor: 1_000_000.0,
            code: "ton",
            name_id: "ton",
            name_en: "metric tons",
        },
        "lb" | "lbs" | "pon" | "pound" | "pounds" => Unit {
            kind: UnitKind::Mass,
            factor: 453.592_37,
            code: "lb",
            name_id: "pon",
            name_en: "pounds",
        },
        // Suhu
        "c" | "celcius" | "celsius" | "derajat celcius" | "derajat celsius" => Unit {
            kind: UnitKind::Temp,
            factor: 1.0,
            code: "°C",
            name_id: "derajat Celcius",
            name_en: "degrees Celsius",
        },
        "f" | "fahrenheit" | "derajat fahrenheit" => Unit {
            kind: UnitKind::Temp,
            factor: 1.0,
            code: "°F",
            name_id: "derajat Fahrenheit",
            name_en: "degrees Fahrenheit",
        },
        "k" | "kelvin" => Unit {
            kind: UnitKind::Temp,
            factor: 1.0,
            code: "K",
            name_id: "Kelvin",
            name_en: "Kelvin",
        },
        // Waktu (dasar: detik)
        "detik" | "second" | "seconds" | "sec" => Unit {
            kind: UnitKind::Time,
            factor: 1.0,
            code: "detik",
            name_id: "detik",
            name_en: "seconds",
        },
        "menit" | "minute" | "minutes" | "min" => Unit {
            kind: UnitKind::Time,
            factor: 60.0,
            code: "menit",
            name_id: "menit",
            name_en: "minutes",
        },
        "jam" | "hour" | "hours" | "hr" => Unit {
            kind: UnitKind::Time,
            factor: 3600.0,
            code: "jam",
            name_id: "jam",
            name_en: "hours",
        },
        "hari" | "day" | "days" => Unit {
            kind: UnitKind::Time,
            factor: 86_400.0,
            code: "hari",
            name_id: "hari",
            name_en: "days",
        },
        "minggu" | "week" | "weeks" => Unit {
            kind: UnitKind::Time,
            factor: 604_800.0,
            code: "minggu",
            name_id: "minggu",
            name_en: "weeks",
        },
        // Data (dasar: byte, 1024-based)
        "byte" | "bytes" => Unit {
            kind: UnitKind::Data,
            factor: 1.0,
            code: "B",
            name_id: "byte",
            name_en: "bytes",
        },
        "kb" | "kilobyte" | "kilobytes" => Unit {
            kind: UnitKind::Data,
            factor: 1024.0,
            code: "KB",
            name_id: "kilobyte",
            name_en: "kilobytes",
        },
        "mb" | "megabyte" | "megabytes" => Unit {
            kind: UnitKind::Data,
            factor: 1024.0 * 1024.0,
            code: "MB",
            name_id: "megabyte",
            name_en: "megabytes",
        },
        "gb" | "gigabyte" | "gigabytes" => Unit {
            kind: UnitKind::Data,
            factor: 1024.0 * 1024.0 * 1024.0,
            code: "GB",
            name_id: "gigabyte",
            name_en: "gigabytes",
        },
        "tb" | "terabyte" | "terabytes" => Unit {
            kind: UnitKind::Data,
            factor: 1024.0 * 1024.0 * 1024.0 * 1024.0,
            code: "TB",
            name_id: "terabyte",
            name_en: "terabytes",
        },
        // Volume (dasar: liter)
        "ml" | "mililiter" | "milliliter" | "milliliters" => Unit {
            kind: UnitKind::Volume,
            factor: 0.001,
            code: "ml",
            name_id: "mililiter",
            name_en: "milliliters",
        },
        "l" | "liter" | "liters" => Unit {
            kind: UnitKind::Volume,
            factor: 1.0,
            code: "L",
            name_id: "liter",
            name_en: "liters",
        },
        "galon" | "gallon" | "gallons" => Unit {
            kind: UnitKind::Volume,
            factor: 3.785_411_784,
            code: "gal",
            name_id: "galon",
            name_en: "gallons",
        },
        _ => return None,
    })
}

fn convert_temp(val: f64, from: &str, to: &str) -> f64 {
    let celsius = match from {
        "°F" => (val - 32.0) * 5.0 / 9.0,
        "K" => val - 273.15,
        _ => val,
    };
    match to {
        "°F" => celsius * 9.0 / 5.0 + 32.0,
        "K" => celsius + 273.15,
        _ => celsius,
    }
}

/// Konversi satuan: `"50 km berapa meter"`, `"100 fahrenheit ke celcius"`, `"5 gb to mb"`.
fn try_unit_conversion(s: &str, en: bool) -> Option<CalcResult> {
    let connectors = [
        " sama dengan berapa ",
        " itu berapa ",
        " jadi berapa ",
        " berapa ",
        " ke dalam ",
        " menjadi ",
        " ke ",
        " into ",
        " to ",
        " in ",
    ];
    for conn in connectors {
        let Some((left, right)) = s.split_once(conn) else {
            continue;
        };
        let Some(to_unit) = parse_unit(right.trim()) else {
            continue;
        };
        let left_tokens: Vec<&str> = left.split_whitespace().collect();
        if left_tokens.len() < 2 {
            continue;
        }
        // Identifikasi satuan sumber dari ujung kanan lebih dulu agar `"300 k to c"`
        // dibaca sebagai 300 Kelvin (bukan 300 ribu).
        let mut matched: Option<(f64, Unit)> = None;
        for ulen in [2usize, 1] {
            if left_tokens.len() <= ulen {
                continue;
            }
            let split = left_tokens.len() - ulen;
            let from_str = left_tokens[split..].join(" ");
            let Some(from_unit) = parse_unit(&from_str) else {
                continue;
            };
            if from_unit.kind != to_unit.kind {
                continue;
            }
            if let Some(val) = parse_signed_number(&left_tokens[..split]) {
                matched = Some((val, from_unit));
                break;
            }
        }
        let Some((val, from_unit)) = matched else {
            continue;
        };
        let out = if from_unit.kind == UnitKind::Temp {
            convert_temp(val, from_unit.code, to_unit.code)
        } else {
            val * from_unit.factor / to_unit.factor
        };
        let f_in = format_number(val, en);
        let f_out = format_number(out, en);
        let from_name = if en {
            from_unit.name_en
        } else {
            from_unit.name_id
        };
        let to_name = if en { to_unit.name_en } else { to_unit.name_id };
        let reply = if en {
            format!("{f_in} {from_name} is {f_out} {to_name}.")
        } else {
            format!("{f_in} {from_name} sama dengan {f_out} {to_name}.")
        };
        let label = if en { "Convert" } else { "Konversi" };
        return Some(CalcResult {
            reply,
            action: format!("{label} · {f_out} {}", to_unit.code),
        });
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Tok {
    Num(f64),
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Sqrt,
    LParen,
    RParen,
}

fn tokenize_arithmetic(s: &str) -> Option<(Vec<Tok>, bool)> {
    let raw: Vec<&str> = s.split_whitespace().collect();
    if raw.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    let mut has_op = false;
    let mut i = 0;

    while i < raw.len() {
        // Lewati kata penghubung opsional seperti "dari" setelah "akar".
        if raw[i] == "dari" && matches!(out.last(), Some(Tok::Sqrt)) {
            i += 1;
            continue;
        }
        // Cek multi-kata operator lebih dulu.
        if i + 1 < raw.len() {
            match (raw[i], raw[i + 1]) {
                ("akar", "kuadrat") | ("square", "root") => {
                    out.push(Tok::Sqrt);
                    has_op = true;
                    i += 2;
                    continue;
                }
                ("multiplied", "by") => {
                    out.push(Tok::Mul);
                    has_op = true;
                    i += 2;
                    continue;
                }
                ("divided", "by") => {
                    out.push(Tok::Div);
                    has_op = true;
                    i += 2;
                    continue;
                }
                ("to", "the") => {
                    i += 2;
                    continue;
                }
                _ => {}
            }
        }
        match raw[i] {
            "+" | "tambah" | "ditambah" | "plus" => {
                out.push(Tok::Add);
                has_op = true;
                i += 1;
                continue;
            }
            "-" | "kurang" | "dikurang" | "dikurangi" | "minus" => {
                out.push(Tok::Sub);
                has_op = true;
                i += 1;
                continue;
            }
            "*" | "x" | "kali" | "dikali" | "dikalikan" | "times" => {
                out.push(Tok::Mul);
                has_op = true;
                i += 1;
                continue;
            }
            "/" | ":" | "bagi" | "dibagi" => {
                out.push(Tok::Div);
                has_op = true;
                i += 1;
                continue;
            }
            "^" | "pangkat" | "power" => {
                out.push(Tok::Pow);
                has_op = true;
                i += 1;
                continue;
            }
            "akar" | "sqrt" => {
                out.push(Tok::Sqrt);
                has_op = true;
                i += 1;
                continue;
            }
            "kuadrat" | "squared" => {
                out.push(Tok::Pow);
                out.push(Tok::Num(2.0));
                has_op = true;
                i += 1;
                continue;
            }
            "kubik" | "cubed" => {
                out.push(Tok::Pow);
                out.push(Tok::Num(3.0));
                has_op = true;
                i += 1;
                continue;
            }
            "(" => {
                out.push(Tok::LParen);
                i += 1;
                continue;
            }
            ")" => {
                out.push(Tok::RParen);
                i += 1;
                continue;
            }
            _ => {}
        }
        if let Some((num, next)) = consume_number(&raw, i) {
            out.push(Tok::Num(num));
            i = next;
            continue;
        }
        // Token asing (kata bukan angka/operator) → bukan ekspresi matematika murni.
        return None;
    }
    Some((out, has_op))
}

struct Parser<'a> {
    toks: &'a [Tok],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<Tok> {
        self.toks.get(self.pos).copied()
    }

    fn parse_expr(&mut self) -> Result<f64, &'static str> {
        let mut lhs = self.parse_term()?;
        while let Some(op @ (Tok::Add | Tok::Sub)) = self.peek() {
            self.pos += 1;
            let rhs = self.parse_term()?;
            lhs = if op == Tok::Add { lhs + rhs } else { lhs - rhs };
        }
        Ok(lhs)
    }

    fn parse_term(&mut self) -> Result<f64, &'static str> {
        let mut lhs = self.parse_unary()?;
        while let Some(op @ (Tok::Mul | Tok::Div)) = self.peek() {
            self.pos += 1;
            let rhs = self.parse_unary()?;
            if op == Tok::Div {
                if rhs.abs() < 1e-12 {
                    return Err("div_zero");
                }
                lhs /= rhs;
            } else {
                lhs *= rhs;
            }
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<f64, &'static str> {
        match self.peek() {
            Some(Tok::Sub) => {
                self.pos += 1;
                Ok(-self.parse_unary()?)
            }
            Some(Tok::Add) => {
                self.pos += 1;
                self.parse_unary()
            }
            Some(Tok::Sqrt) => {
                self.pos += 1;
                let v = self.parse_unary()?;
                if v < 0.0 {
                    return Err("neg_sqrt");
                }
                Ok(v.sqrt())
            }
            _ => self.parse_power(),
        }
    }

    fn parse_power(&mut self) -> Result<f64, &'static str> {
        let base = self.parse_primary()?;
        if self.peek() == Some(Tok::Pow) {
            self.pos += 1;
            let exp = self.parse_unary()?;
            if exp.abs() > 100.0 {
                return Err("overflow");
            }
            return Ok(base.powf(exp));
        }
        Ok(base)
    }

    fn parse_primary(&mut self) -> Result<f64, &'static str> {
        match self.peek() {
            Some(Tok::Num(n)) => {
                self.pos += 1;
                Ok(n)
            }
            Some(Tok::LParen) => {
                self.pos += 1;
                let v = self.parse_expr()?;
                if self.peek() != Some(Tok::RParen) {
                    return Err("syntax");
                }
                self.pos += 1;
                Ok(v)
            }
            _ => Err("syntax"),
        }
    }
}

fn try_arithmetic(s: &str, en: bool) -> Option<CalcResult> {
    let (toks, has_op) = tokenize_arithmetic(s)?;
    if !has_op {
        return None;
    }
    let mut p = Parser {
        toks: &toks,
        pos: 0,
    };
    let label = if en { "Calculator" } else { "Kalkulator" };
    match p.parse_expr() {
        Ok(val) if p.pos == toks.len() && val.is_finite() && val.abs() <= 1e15 => {
            let fmt = format_number(val, en);
            let reply = if en {
                format!("The result is {fmt}.")
            } else {
                format!("Hasilnya {fmt}.")
            };
            Some(CalcResult {
                reply,
                action: format!("{label} · {fmt}"),
            })
        }
        Err("div_zero") => Some(CalcResult {
            reply: if en {
                "Cannot divide by zero.".into()
            } else {
                "Tidak bisa membagi dengan nol.".into()
            },
            action: label.into(),
        }),
        Err("neg_sqrt") => Some(CalcResult {
            reply: if en {
                "Cannot take the square root of a negative number.".into()
            } else {
                "Tidak bisa menghitung akar dari bilangan negatif.".into()
            },
            action: label.into(),
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_spoken_arithmetic_and_percentages() {
        let r = evaluate("Berapa 125 kali 18?", false).unwrap();
        assert_eq!(r.reply, "Hasilnya 2.250.");
        assert_eq!(r.action, "Kalkulator · 2.250");

        let r = evaluate("20 persen dari 450 ribu berapa?", false).unwrap();
        assert_eq!(r.reply, "20 persen dari 450.000 adalah 90.000.");
        assert_eq!(r.action, "Kalkulator · 90.000");

        let r = evaluate("diskon 30 persen dari 200 ribu", false).unwrap();
        assert!(r.reply.contains("140.000"));
        assert!(r.reply.contains("60.000"));

        let r = evaluate("100 ribu tambah 11 persen", false).unwrap();
        assert_eq!(r.reply, "Hasilnya 111.000.");

        let r = evaluate("akar 144 berapa?", false).unwrap();
        assert_eq!(r.reply, "Hasilnya 12.");

        let r = evaluate("2 tambah 3 kali 4", false).unwrap();
        assert_eq!(r.reply, "Hasilnya 14.");

        let r = evaluate("What is 125 times 18?", true).unwrap();
        assert_eq!(r.reply, "The result is 2,250.");

        assert_eq!(evaluate("5-2", false).unwrap().reply, "Hasilnya 3.");
        assert_eq!(evaluate("-2^2", false).unwrap().reply, "Hasilnya -4.");
        assert_eq!(evaluate("(-2)^2", false).unwrap().reply, "Hasilnya 4.");
        assert_eq!(evaluate("2^-2", true).unwrap().reply, "The result is 0.25.");
        assert_eq!(
            evaluate("1,234.5 + 0.5", true).unwrap().reply,
            "The result is 1,235."
        );
        assert_eq!(
            evaluate("1.234,5 + 0,5", false).unwrap().reply,
            "Hasilnya 1.235."
        );
        assert_eq!(
            evaluate("dua ratus tiga puluh lima tambah satu", false)
                .unwrap()
                .reply,
            "Hasilnya 236."
        );
        assert_eq!(
            evaluate("300 k tambah 1", false).unwrap().reply,
            "Hasilnya 300.001."
        );
        assert_eq!(
            evaluate("1e-3 + 1", true).unwrap().reply,
            "The result is 1.001."
        );
        assert_eq!(
            evaluate("2e+3 - 500", true).unwrap().reply,
            "The result is 1,500."
        );
    }

    #[test]
    fn evaluates_offline_unit_conversions() {
        let r = evaluate("50 km berapa meter?", false).unwrap();
        assert_eq!(r.reply, "50 kilometer sama dengan 50.000 meter.");

        let r = evaluate("100 fahrenheit ke celcius", false).unwrap();
        assert!(r.reply.contains("37,7778"));

        let r = evaluate("300 k to c", true).unwrap();
        assert!(r.reply.contains("26.85"));

        let r = evaluate("-40 c to f", true).unwrap();
        assert!(r.reply.contains("-40"));

        let r = evaluate("2,5 kg berapa gram", false).unwrap();
        assert_eq!(r.reply, "2,5 kilogram sama dengan 2.500 gram.");

        let r = evaluate("4 gb to mb", true).unwrap();
        assert_eq!(r.reply, "4 gigabytes is 4,096 megabytes.");
    }

    #[test]
    fn ignores_non_math_sentences() {
        assert!(evaluate("jam berapa sekarang", false).is_none());
        assert!(evaluate("berapa umur bumi", false).is_none());
        assert!(evaluate("alarm 5 menit lagi", false).is_none());
        assert!(evaluate("buka kalkulator", false).is_none());
        assert!(evaluate("halo jarvis", false).is_none());
    }
}
