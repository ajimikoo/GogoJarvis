//! Parsing perintah dikte (`ketik …`) dan pengiriman pesan (`kirim pesan …`).
//! Diekstrak dari `intent.rs` agar logika ekstraksi penerima & pesan terpisah rapi.

/// Kata kerja dikte. "tulis" sengaja tidak termasuk ("tuliskan puisi" = minta AI).
const TYPE_VERBS: &[&str] = &["ketik", "ketikkan", "ketikan", "ketikin", "type"];

/// "ketik halo, apa kabar?" -> "halo, apa kabar?" dari teks asli, supaya huruf besar
/// dan tanda baca dari pengenalan suara tetap terbawa.
pub(crate) fn parse_dictation(text: &str) -> Option<String> {
    let mut rest = text.trim_start_matches(|c: char| !c.is_alphanumeric());
    // Boleh diawali "tolong" / "coba" / "please".
    loop {
        let word_end = rest
            .find(|c: char| !c.is_alphanumeric())
            .unwrap_or(rest.len());
        let word = rest[..word_end].to_lowercase();
        let after = rest[word_end..].trim_start_matches(|c: char| {
            c.is_whitespace() || matches!(c, ',' | ':' | ';' | '-' | '.')
        });
        if matches!(word.as_str(), "tolong" | "coba" | "please") {
            rest = after;
            continue;
        }
        return TYPE_VERBS
            .contains(&word.as_str())
            .then(|| after.to_string());
    }
}

/// Ambil kata pertama (huruf kecil), apakah diikuti pemisah eksplisit (`:`/`,`/`;`),
/// dan sisa string asli sesudahnya.
fn next_word_sep(s: &str) -> (String, bool, &str) {
    let end = s.find(|c: char| !c.is_alphanumeric()).unwrap_or(s.len());
    let word = s[..end].to_lowercase();
    let tail = &s[end..];
    let trimmed = tail.trim_start_matches(|c: char| {
        c.is_whitespace() || matches!(c, ',' | ':' | ';' | '-' | '.')
    });
    let sep = &tail[..tail.len() - trimmed.len()];
    let explicit_sep = sep.contains(':') || sep.contains(',') || sep.contains(';');
    (word, explicit_sep, trimmed)
}

fn is_chat_app_keyword(w: &str) -> bool {
    matches!(
        w,
        "whatsapp" | "wa" | "discord" | "chat" | "pesan" | "sini" | "here" | "this"
    )
}

fn clean_recipient_name(raw: &str) -> Option<String> {
    let mut s = raw.trim().trim_matches(|c: char| !c.is_alphanumeric());
    for prefix in ["kontak ", "contact ", "nomor ", "no "] {
        if let Some(rest) = s
            .to_lowercase()
            .strip_prefix(prefix)
            .map(|_| &s[prefix.len()..])
        {
            s = rest.trim();
        }
    }
    let words: Vec<&str> = s.split_whitespace().collect();
    if words.is_empty() || words.len() > 4 || is_chat_app_keyword(&words[0].to_lowercase()) {
        return None;
    }
    Some(words.join(" "))
}

/// Ekstrak pola `"<isi> ke [kontak] <nama> di whatsapp/wa"` di akhir kalimat.
fn split_suffix_whatsapp_recipient(body: &str) -> Option<(String, String)> {
    let trimmed = body.trim_end().trim_end_matches(['.', '!', '?']).trim_end();
    let lower = trimmed.to_lowercase();
    let wa_suffixes = [
        " di whatsapp",
        " di wa",
        " via whatsapp",
        " via wa",
        " lewat whatsapp",
        " lewat wa",
        " on whatsapp",
        " on wa",
    ];
    let before_wa_len = wa_suffixes
        .iter()
        .find_map(|suf| lower.strip_suffix(suf).map(str::len))?;
    let before_wa = &trimmed[..before_wa_len];
    let lower_before = before_wa.to_lowercase();
    let (split_pos, sep_len) = lower_before
        .rfind(" ke ")
        .map(|p| (p, 4))
        .or_else(|| lower_before.rfind(" to ").map(|p| (p, 4)))?;
    let msg = before_wa[..split_pos]
        .trim()
        .trim_end_matches([',', ':', ';'])
        .trim();
    let recipient = clean_recipient_name(&before_wa[split_pos + sep_len..])?;
    Some((msg.to_string(), recipient))
}

/// Ekstrak pola `"ke [kontak] <nama> di whatsapp/wa <isi>"` atau (jika `explicit_wa`)
/// `"ke [kontak] <nama> [:|bilang|bahwa|isinya] <isi>"` di awal `body`.
fn split_prefix_whatsapp_recipient(body: &str, explicit_wa: bool) -> Option<(String, String)> {
    let (w1, sep1, a1) = next_word_sep(body);
    if sep1 || !matches!(w1.as_str(), "ke" | "to") {
        return None;
    }
    let (first, _, _) = next_word_sep(a1);
    if first.is_empty() || is_chat_app_keyword(&first) {
        return None;
    }
    let lower_a1 = a1.to_lowercase();
    let wa_markers = [
        " di whatsapp",
        " di wa",
        " via whatsapp",
        " via wa",
        " lewat whatsapp",
        " lewat wa",
        " on whatsapp",
        " on wa",
    ];
    for marker in wa_markers {
        if let Some(idx) = lower_a1.find(marker) {
            let after_idx = idx + marker.len();
            let boundary = match a1.as_bytes().get(after_idx) {
                Some(b) => !b.is_ascii_alphanumeric(),
                None => true,
            };
            if !boundary {
                continue;
            }
            if let Some(name) = clean_recipient_name(&a1[..idx]) {
                let rest = a1[after_idx..].trim_start_matches(|c: char| {
                    c.is_whitespace() || matches!(c, ',' | ':' | ';' | '-')
                });
                return Some((strip_msg_connector(rest).to_string(), name));
            }
        }
    }
    // Pola "ke <nama>, <isi>", "ke <nama>: <isi>", "ke <nama> bilang <isi>", atau
    // "kirim pesan ke <nama>" (tanpa isi pesan) berlaku baik dengan maupun tanpa "di WA".
    let mut cursor = a1;
    let mut name_words: Vec<&str> = Vec::new();
    for _ in 0..4 {
        let (word, has_sep, after) = next_word_sep(cursor);
        if word.is_empty() {
            break;
        }
        if !name_words.is_empty()
            && matches!(
                word.as_str(),
                "bilang"
                    | "bahwa"
                    | "dengan"
                    | "isi"
                    | "isinya"
                    | "pesan"
                    | "saying"
                    | "that"
                    | "with"
            )
        {
            let name = clean_recipient_name(&name_words.join(" "))?;
            return Some((after.trim().to_string(), name));
        }
        let raw_end = cursor
            .find(|c: char| !c.is_alphanumeric())
            .unwrap_or(cursor.len());
        name_words.push(&cursor[..raw_end]);
        cursor = after;
        if has_sep {
            let name = clean_recipient_name(&name_words.join(" "))?;
            return Some((strip_msg_connector(cursor).to_string(), name));
        }
    }
    if explicit_wa && name_words.len() >= 2 {
        // Mis. "kirim WA ke Budi halo" (tanpa tanda baca / kata penghubung -> nama 1 kata).
        let first_end = a1.find(|c: char| !c.is_alphanumeric()).unwrap_or(a1.len());
        let name = clean_recipient_name(&a1[..first_end])?;
        let rest = a1[first_end..].trim();
        return Some((strip_msg_connector(rest).to_string(), name));
    }
    if cursor.is_empty() && name_words.len() == 1 {
        // Mis. "kirim pesan ke Alvin" (1 kata nama kontak saja, belum menyebut isi pesan).
        // Untuk 2+ kata tanpa pemisah (mis. "kirim pesan ke Alvin Ti ada apa"), biarkan
        // `resolve_contact_in_message` mencocokkan batas nama kontak tersimpan di Pengaturan.
        let name = clean_recipient_name(name_words[0])?;
        return Some((String::new(), name));
    }
    None
}

fn strip_msg_connector(s: &str) -> &str {
    let (w, _, after) = next_word_sep(s);
    if matches!(
        w.as_str(),
        "bilang" | "bahwa" | "dengan" | "isi" | "isinya" | "saying" | "that" | "with"
    ) && !after.is_empty()
    {
        after.trim()
    } else {
        s.trim()
    }
}

/// "kirim pesan Halo!" / "kirim pesan halo ke Budi di WhatsApp" -> `(isi_pesan, kontak_opsional)`.
pub(crate) fn parse_send_message(text: &str) -> Option<(String, Option<String>)> {
    let mut rest = text.trim_start_matches(|c: char| !c.is_alphanumeric());
    // Lewati kata pengisi di awal kalimat.
    loop {
        let (word, _, after) = next_word_sep(rest);
        if matches!(
            word.as_str(),
            "tolong" | "coba" | "please" | "oke" | "ok" | "hei"
        ) {
            rest = after;
            continue;
        }
        break;
    }

    let (verb, verb_sep, after_verb) = next_word_sep(rest);
    let mut explicit_wa = false;
    let (mut body, mut after_sep) = match verb.as_str() {
        "kirim" | "kirimkan" | "kirimin" => {
            let (next, next_sep, after_next) = next_word_sep(after_verb);
            if matches!(next.as_str(), "pesan" | "chat" | "balasan") {
                (after_next, next_sep)
            } else if matches!(next.as_str(), "ke" | "di") {
                let (dest, dest_sep, after_dest) = next_word_sep(after_next);
                if matches!(dest.as_str(), "whatsapp" | "wa" | "discord" | "chat") {
                    explicit_wa = matches!(dest.as_str(), "whatsapp" | "wa");
                    (after_dest, dest_sep)
                } else if next == "ke"
                    && split_prefix_whatsapp_recipient(after_verb, false).is_some()
                {
                    // Pola "kirim ke Budi di WhatsApp ..." atau "kirim ke Alvin, ada apa?"
                    (after_verb, verb_sep)
                } else {
                    return None;
                }
            } else if matches!(next.as_str(), "whatsapp" | "wa" | "discord") {
                explicit_wa = matches!(next.as_str(), "whatsapp" | "wa");
                (after_next, next_sep)
            } else {
                return None;
            }
        }
        "balas" | "balaskan" | "balasin" => {
            let (next, next_sep, after_next) = next_word_sep(after_verb);
            if next.is_empty() || matches!(next.as_str(), "dendam" | "budi" | "jasa") {
                return None;
            }
            if matches!(next.as_str(), "pesan" | "chat" | "ini") {
                (after_next, next_sep)
            } else {
                (after_verb, verb_sep)
            }
        }
        "send" => {
            let (next, next_sep, after_next) = next_word_sep(after_verb);
            if next == "a" {
                let (n2, n2_sep, a2) = next_word_sep(after_next);
                if matches!(n2.as_str(), "message" | "chat" | "reply") {
                    (a2, n2_sep)
                } else {
                    return None;
                }
            } else if matches!(next.as_str(), "message" | "chat" | "reply") {
                (after_next, next_sep)
            } else if matches!(next.as_str(), "whatsapp" | "wa") {
                explicit_wa = true;
                (after_next, next_sep)
            } else {
                return None;
            }
        }
        "reply" => {
            let (next, next_sep, after_next) = next_word_sep(after_verb);
            if next.is_empty() {
                return None;
            }
            if matches!(next.as_str(), "message" | "chat") {
                (after_next, next_sep)
            } else {
                (after_verb, verb_sep)
            }
        }
        _ => return None,
    };

    if let Some((msg, recipient)) = (!after_sep)
        .then(|| split_prefix_whatsapp_recipient(body, explicit_wa))
        .flatten()
    {
        return Some((msg, Some(recipient)));
    }

    // Buang penyebutan target aplikasi atau kata penghubung opsional sebelum isi pesan,
    // kecuali sudah melewati pemisah eksplisit (`:` / `,` / `;`).
    for _ in 0..4 {
        if after_sep {
            break;
        }
        let (w1, sep1, a1) = next_word_sep(body);
        if matches!(w1.as_str(), "ke" | "di" | "on" | "in" | "to") {
            let (w2, sep2, a2) = next_word_sep(a1);
            if matches!(w2.as_str(), "whatsapp" | "wa" | "discord" | "sini" | "here") {
                body = a2;
                after_sep = sep2;
                continue;
            }
            if matches!(w2.as_str(), "chat" | "pesan" | "this") {
                let (w3, sep3, a3) = next_word_sep(a2);
                if !sep2 && matches!(w3.as_str(), "ini" | "chat" | "message") {
                    body = a3;
                    after_sep = sep3;
                } else {
                    body = a2;
                    after_sep = sep2;
                }
                continue;
            }
        }
        if matches!(
            w1.as_str(),
            "bilang" | "bahwa" | "dengan" | "isi" | "isinya" | "saying" | "that" | "with"
        ) && !a1.is_empty()
        {
            body = a1;
            after_sep = sep1;
            continue;
        }
        break;
    }

    if let Some((msg, recipient)) = split_suffix_whatsapp_recipient(body) {
        return Some((msg, Some(recipient)));
    }

    Some((body.trim().to_string(), None))
}
