//! Mengubah kalimat perintah (setelah prefix) menjadi niat yang bisa dijalankan.
//! Murni teks, tanpa efek samping, supaya mudah dites.

use strsim::jaro_winkler;

use crate::settings::UserCommand;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowSlot {
    Left,
    Right,
    Center,
    OtherMonitor,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Intent {
    /// Baris tabel perintah buatan pengguna (indeks).
    User(usize),
    /// Buka aplikasi, situs, atau folder berdasarkan nama yang diucapkan.
    Open(String),
    /// Tutup jendela/tab (judul cocok) atau aplikasi (nama proses), mis. "YouTube", "Spotify".
    Close(String),
    /// Kecilkan jendela ke taskbar. Isinya nama aplikasi/judul, `None` = jendela aktif.
    Minimize(Option<String>),
    /// Besarkan jendela memenuhi layar. Isinya nama aplikasi/judul, `None` = jendela aktif.
    Maximize(Option<String>),
    /// Atur posisi jendela ke kiri, kanan, tengah, atau monitor lain.
    ArrangeWindow {
        target: Option<String>,
        slot: WindowSlot,
    },
    Search(String),
    Time,
    Date,
    VolumeUp(u8),
    VolumeDown(u8),
    VolumeSet(u8),
    Mute,
    PlayPause,
    /// Putar di Spotify: buka kalau belum jalan, tunggu siap, lalu Play. Isinya judul
    /// yang disebut (mis. "hindia"), `None` = lanjutkan musik terakhir.
    PlaySpotify(Option<String>),
    /// Putar video YouTube pertama untuk judul ini. `None` = judulnya belum disebut.
    PlayYouTube(Option<String>),
    /// Putar musik dari folder Music. Isinya judul/artis untuk menyaring, `None` = acak.
    PlayLocal(Option<String>),
    /// "ingat bahwa …": simpan fakta ke memori.
    Remember(String),
    /// "apa yang kamu ingat tentang aku".
    Recall,
    /// "lupakan semua ingatan".
    Forget,
    /// Briefing: cuaca, jadwal, dan berita.
    Briefing,
    /// Prakiraan cuaca saja (opsional nama kota dari ucapan).
    Weather(Option<String>),
    /// Jadwal kalender hari ini saja.
    Schedule,
    /// Status baterai dan pengisian daya perangkat.
    Battery,
    /// Bacakan notifikasi Windows terakhir dari memori (`summary` = ringkas maks 3).
    ReadNotifications {
        summary: bool,
    },
    /// Salin jawaban terakhir Jarvis ke clipboard.
    CopyLastReply,
    /// Salin teks tertentu ke clipboard (dipakai tool AI `copy_to_clipboard`).
    CopyText(String),
    /// Pasang alarm pada jam tertentu (`hour` 0..24, `minute` 0..60).
    SetAlarmAt {
        hour: u32,
        minute: u32,
        label: String,
    },
    /// Pasang alarm/timer relatif (`seconds` detik dari sekarang).
    SetAlarmIn {
        seconds: u64,
        label: String,
    },
    /// Tampilkan daftar alarm aktif.
    ListAlarms,
    /// Batalkan alarm yang cocok (atau semua bila `None`).
    CancelAlarm(Option<String>),
    /// Hentikan alarm yang sedang berbunyi tanpa menghapus alarm terjadwal.
    StopAlarmRing,
    /// "ketik …": ketik teks (huruf besar dan tanda baca apa adanya) ke jendela aktif.
    Type(String),
    /// "kirim pesan …" / "kirim pesan … ke Budi di WhatsApp": minta konfirmasi dulu, lalu kirim.
    SendMessage {
        text: String,
        recipient: Option<String>,
    },
    /// Pesan yang sudah dikonfirmasi "ya" oleh pengguna untuk dikirim ke jendela chat tertentu.
    SendMessageConfirmed {
        text: String,
        hwnd: isize,
        app: String,
        identity: String,
        recipient: Option<String>,
    },
    /// Kalkulator & konversi satuan suara offline ("berapa 125 kali 18", "20 persen dari 450 ribu").
    Calculate(String),
    /// Atur kecerahan layar naik / turun / ke persentase tertentu (`0..=100`).
    BrightnessUp(u8),
    BrightnessDown(u8),
    BrightnessSet(u8),
    /// "bacakan clipboard".
    ReadClipboard,
    /// "jendela apa ini" / "aplikasi apa ini".
    ActiveWindow,
    NextTrack,
    PrevTrack,
    ScreenOff,
    Lock,
    ShowDesktop,
    Screenshot,
    Sleep,
    Shutdown,
    Restart,
    Yes,
    No,
    Unknown,
}

impl Intent {
    /// Aksi yang mengganggu kalau salah dengar: minta konfirmasi dulu.
    pub fn is_risky(&self) -> bool {
        matches!(
            self,
            Intent::Shutdown | Intent::Restart | Intent::Sleep | Intent::ScreenOff
        )
    }
}

/// Kata pengisi yang tidak mengubah makna perintah.
const FILLERS: &[&str] = &[
    "oke", "ok", "okay", "hei", "tolong", "dong", "donk", "ya", "yah", "deh", "sih", "coba", "kak",
    "bang", "please", "pls", "can", "you", "could", "would", "the", "untuk", "saya", "aku", "gue",
    "mau", "ingin", "pengen", "sekarang", "now", "for", "me", "nya", "aja", "saja", "kamu",
];

/// Kata kerja "buka" dalam berbagai bentuk.
const OPEN_VERBS: &[&str] = &[
    "buka",
    "bukakan",
    "bukain",
    "jalankan",
    "jalanin",
    "nyalakan",
    "luncurkan",
    "open",
    "launch",
    "start",
    "run",
];

const CLOSE_VERBS: &[&str] = &[
    "tutup",
    "tutupkan",
    "tutupin",
    "close",
    "keluar",
    "keluarkan",
    "hentikan",
    "matikan",
    "quit",
    "exit",
    "kill",
];
/// Kata kerja yang pasti soal jendela: boleh langsung diikuti nama aplikasi.
const MINIMIZE_VERBS: &[&str] = &[
    "minimize",
    "minimise",
    "minimalkan",
    "minimalin",
    "minimkan",
];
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

/// Target "semua jendela" untuk minimize: artinya tampilkan desktop.
pub(crate) fn is_all_windows(target: &str) -> bool {
    matches!(
        target.trim(),
        "semua" | "semuanya" | "semua jendela" | "all" | "all windows" | "everything"
    )
}

/// "minimize chrome", "kecilkan jendela ini", "maximize" → (maximize?, target).
/// Target `None` = jendela yang sedang aktif.
fn parse_window(norm: &str, w: &[&str]) -> Option<Intent> {
    let first = *w.first()?;
    let window_word = has_any(w, &["jendela", "window"]);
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
    let named_app = has_any(w, &["aplikasi", "app"]);
    if !max && !named_app && target.as_deref().is_some_and(is_all_windows) {
        return Some(Intent::ShowDesktop);
    }
    Some(if max {
        Intent::Maximize(target)
    } else {
        Intent::Minimize(target)
    })
}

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
fn parse_arrange_window(w: &[&str]) -> Option<Intent> {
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
    if has_any(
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
    let has_verb = has_any(w, ARRANGE_VERBS);
    let has_win_word = has_any(w, &["jendela", "window", "aplikasi", "app"]);
    let side_match = parse_side_slot_suffix(w);

    if side_match.is_none()
        && has_any(w, &["layar", "monitor", "screen"])
        && has_any(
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

/// Kata kerja "putar" (bukan jeda).
const PLAY_VERBS: &[&str] = &[
    "putar", "putarkan", "putarin", "puter", "puterin", "muter", "setel", "setelin", "mainkan",
    "play",
];
/// Kata yang dibuang saat mengambil judul dari "putar … di Spotify/YouTube".
const PLAY_NOISE: &[&str] = &[
    "di", "on", "in", "dari", "pakai", "pake", "lewat", "via", "musik", "music", "lagu", "lagunya",
    "song", "songs", "video", "videonya", "spotify", "spotifai", "youtube", "yutub", "yang",
    "pertama", "first", "paling", "atas", "teratas", "satu", "dan",
];

/// Judul yang disebut setelah kata kerja putar/buka, tanpa kata pelengkap.
fn play_query(words: &[&str]) -> Option<String> {
    let q: Vec<&str> = words
        .iter()
        .copied()
        .filter(|w| !PLAY_VERBS.contains(w) && !OPEN_VERBS.contains(w) && !PLAY_NOISE.contains(w))
        .collect();
    (!q.is_empty()).then(|| q.join(" "))
}

/// Kata yang menandai musik lokal, dibuang dari judul.
const LOCAL_NOISE: &[&str] = &[
    "lokal", "local", "offline", "folder", "file", "komputer", "laptop", "pc", "my", "dari", "di",
    "from", "ini",
];

fn is_local(norm: &str, w: &[&str]) -> bool {
    has_any(w, &["lokal", "local", "offline"])
        || norm.contains("folder musik")
        || norm.contains("folder music")
        || norm.contains("music folder")
        || ((norm.contains("di komputer") || norm.contains("di laptop") || norm.contains("di pc"))
            && has_any(w, &["lagu", "musik", "music"]))
}

/// Perintah memori. Memakai kata asli (sebelum kata pengisi dibuang), karena
/// "aku"/"kamu" penting di sini.
fn parse_memory(raw: &[&str]) -> Option<Intent> {
    let first = *raw.first()?;
    let joined = raw.join(" ");
    let memory_words = ["ingatan", "ingatanmu", "memori", "memorimu", "memory"];
    let about_memory = raw.iter().skip(1).any(|x| memory_words.contains(x));
    // "lupakan semua" cukup; "hapus …" harus menyebut ingatan/memori ("hapus semua riwayat" bukan).
    if (matches!(first, "lupakan" | "lupain" | "forget")
        && (about_memory || raw.iter().any(|x| matches!(*x, "semua" | "everything"))))
        || (matches!(first, "hapus" | "clear" | "reset") && about_memory)
    {
        return Some(Intent::Forget);
    }
    let asks = joined.contains("apa yang kamu ingat")
        || joined.contains("apa yang kau ingat")
        || joined.contains("apa yang kamu tahu tentang aku")
        || joined.contains("apa yang kamu tahu tentang saya")
        || joined.contains("apa saja yang kamu ingat")
        || joined.contains("what do you remember")
        || joined.contains("what do you know about me");
    if asks {
        return Some(Intent::Recall);
    }
    // "ingat bahwa …", "tolong ingat kalau …", "catat bahwa …", "remember that …".
    let start = raw
        .iter()
        .position(|x| !matches!(*x, "tolong" | "coba" | "please" | "oke" | "ok" | "hei"))?;
    let verb = raw.get(start)?;
    if !matches!(
        *verb,
        "ingat" | "ingatlah" | "ingetin" | "inget" | "catat" | "remember"
    ) {
        return None;
    }
    let mut rest = &raw[start + 1..];
    if matches!(
        rest.first(),
        Some(&("bahwa" | "kalau" | "kalo" | "that" | "ya"))
    ) {
        rest = &rest[1..];
    }
    // "ingat nggak …", "ingat apa …" adalah pertanyaan, bukan perintah menyimpan.
    if rest.len() < 2
        || matches!(
            rest[0],
            "nggak" | "gak" | "ga" | "tidak" | "enggak" | "apa" | "siapa" | "kapan" | "me"
        )
    {
        return None;
    }
    Some(Intent::Remember(rest.join(" ")))
}

/// Kata kerja dikte. "tulis" sengaja tidak termasuk ("tuliskan puisi" = minta AI).
const TYPE_VERBS: &[&str] = &["ketik", "ketikkan", "ketikan", "ketikin", "type"];

/// "ketik halo, apa kabar?" → "halo, apa kabar?" dari teks asli, supaya huruf besar
/// dan tanda baca dari pengenalan suara tetap terbawa.
fn parse_dictation(text: &str) -> Option<String> {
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
        // Mis. "kirim WA ke Budi halo" (tanpa tanda baca / kata penghubung → nama 1 kata).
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

/// "kirim pesan Halo!" / "kirim pesan halo ke Budi di WhatsApp" → `(isi_pesan, kontak_opsional)`.
fn parse_send_message(text: &str) -> Option<(String, Option<String>)> {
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

/// Perubahan kecerahan bawaan (persen) bila pengguna tidak menyebut angka.
pub const DEFAULT_BRIGHTNESS_STEP: u8 = 15;

fn parse_brightness(w: &[&str]) -> Option<Intent> {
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

fn percent_after_marker(words: &[&str]) -> Option<u8> {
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

fn extract_percent(words: &[&str]) -> Option<u8> {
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
    };
    val.map(|n| n.min(100))
}

/// Perubahan volume bawaan (persen) bila pengguna tidak menyebut angka.
pub const DEFAULT_VOLUME_STEP: u8 = 10;

fn unit_word(w: &str) -> Option<u8> {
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

pub(crate) fn parse_volume_amount(words: &[&str]) -> u8 {
    for (i, &w) in words.iter().enumerate() {
        if let Some(n) = w.parse::<u16>().ok().filter(|&n| n > 0) {
            return n.min(100) as u8;
        }
        let val = match w {
            "sedikit" | "dikit" | "little" | "bit" => Some(4),
            "setengah" | "half" => Some(50),
            "penuh" | "maksimal" | "maks" | "full" | "max" => Some(100),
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
        };
        if let Some(n) = val {
            return n.clamp(1, 100);
        }
    }
    DEFAULT_VOLUME_STEP
}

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
fn parse_alarm(raw: &[&str]) -> Option<Intent> {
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

const SEARCH_VERBS: &[&str] = &["cari", "carikan", "cariin", "googling", "search", "google"];
/// Nama layanan/aplikasi Google yang seharusnya dibuka langsung, bukan dicari di Google.
const GOOGLE_OPEN_TARGETS: &[&str] = &[
    "google chrome",
    "google maps",
    "google translate",
    "google drive",
    "google docs",
    "google meet",
    "google calendar",
    "google sheets",
    "google slides",
];

/// Kata waktu di luar hari ini yang belum didukung parser cuaca/jadwal lokal (serahkan ke AI).
const UNSUPPORTED_DATES: &[&str] = &[
    "besok",
    "lusa",
    "kemarin",
    "tomorrow",
    "yesterday",
    "minggu",
    "week",
    "bulan",
    "month",
];

fn is_conceptual_question(w: &[&str]) -> bool {
    let joined = w.join(" ");
    joined.starts_with("apa itu ")
        || joined.starts_with("what is ")
        || has_any(
            w,
            &[
                "jelaskan",
                "jelasin",
                "ceritakan",
                "ceritain",
                "pengertian",
                "definisi",
                "explain",
                "define",
            ],
        )
}

fn is_open_or_close(w: &[&str]) -> bool {
    w.iter()
        .copied()
        .find(|x| !FILLERS.contains(x))
        .is_some_and(|first| OPEN_VERBS.contains(&first) || CLOSE_VERBS.contains(&first))
}

fn parse_weather(w: &[&str]) -> Option<Intent> {
    if is_open_or_close(w) || is_conceptual_question(w) || has_any(w, UNSUPPORTED_DATES) {
        return None;
    }
    let asks_weather = has_any(w, &["cuaca", "weather", "forecast", "prakiraan", "ramalan"])
        || (has_any(w, &["hujan", "rain", "suhu", "temperature"])
            && has_any(w, &["hari", "ini", "sekarang", "today", "now", "bakal"]));
    if !asks_weather {
        return None;
    }
    if let Some(pos) = w
        .iter()
        .position(|x| matches!(*x, "di" | "in" | "at" | "for" | "untuk"))
    {
        let city: Vec<&str> = w[pos + 1..]
            .iter()
            .copied()
            .take_while(|x| {
                !matches!(
                    *x,
                    "hari"
                        | "ini"
                        | "sekarang"
                        | "gimana"
                        | "bagaimana"
                        | "today"
                        | "now"
                        | "how"
                        | "dong"
                        | "ya"
                        | "sih"
                        | "nih"
                        | "deh"
                        | "lah"
                        | "please"
                )
            })
            .collect();
        if !city.is_empty() {
            return Some(Intent::Weather(Some(city.join(" "))));
        }
    }
    Some(Intent::Weather(None))
}

fn parse_schedule(w: &[&str]) -> Option<Intent> {
    if has_any(w, UNSUPPORTED_DATES) {
        return None;
    }
    let has_sched = has_any(w, &["jadwal", "agenda", "schedule", "kalender", "calendar"]);
    let has_today =
        has_any(w, &["hari", "ini", "today", "apa", "cek", "check", "my"]) || w.len() <= 3;
    if has_sched && has_today && !has_any(w, &["buka", "open", "tutup", "close"]) {
        return Some(Intent::Schedule);
    }
    if has_any(w, &["acara", "events"])
        && has_any(w, &["hari", "today"])
        && has_any(w, &["ada", "apa", "any", "what"])
    {
        return Some(Intent::Schedule);
    }
    None
}

fn parse_battery(w: &[&str]) -> Option<Intent> {
    if is_open_or_close(w) || is_conceptual_question(w) {
        return None;
    }
    if has_any(w, &["baterai", "batre", "batere", "battery"])
        && (w.len() <= 5
            || has_any(
                w,
                &[
                    "berapa", "tinggal", "sisa", "persen", "status", "cek", "check", "left",
                    "level", "penuh", "charge", "charging", "cas", "ngecas", "dicas",
                ],
            ))
    {
        return Some(Intent::Battery);
    }
    if w.len() <= 4 && has_any(w, &["ngecas", "dicas", "charging"]) {
        return Some(Intent::Battery);
    }
    None
}

fn parse_notifications(w: &[&str]) -> Option<Intent> {
    if !has_any(w, &["notifikasi", "notif", "notification", "notifications"]) {
        return None;
    }
    if !has_any(
        w,
        &[
            "baca", "bacakan", "bacain", "ada", "cek", "check", "apa", "terakhir", "terbaru",
            "barusan", "baru", "read", "latest", "last", "recent", "any", "daftar", "list",
        ],
    ) {
        return None;
    }
    let wants_latest = has_any(
        w,
        &[
            "terakhir", "barusan", "last", "latest", "bacakan", "bacain", "read",
        ],
    ) && !has_any(w, &["daftar", "semua", "list", "recent", "notifications"]);
    let summary = !wants_latest
        || (has_any(
            w,
            &["ada", "apa", "daftar", "semua", "list", "any", "recent"],
        ) && !has_any(w, &["terakhir", "barusan", "last", "latest"]));
    Some(Intent::ReadNotifications { summary })
}

fn parse_copy_last(w: &[&str]) -> Option<Intent> {
    if has_any(w, &["salin", "salinkan", "copy", "kopas", "copas"])
        && has_any(
            w,
            &[
                "jawaban",
                "balasan",
                "hasil",
                "tadi",
                "terakhir",
                "barusan",
                "itu",
                "clipboard",
                "klipbor",
                "reply",
                "answer",
                "response",
                "last",
                "that",
            ],
        )
    {
        return Some(Intent::CopyLastReply);
    }
    None
}

/// Huruf kecil, tanda baca jadi spasi, buang kata pengisi.
pub fn normalize(text: &str) -> String {
    normalize_with(text, FILLERS)
}

fn normalize_with(text: &str, fillers: &[&str]) -> String {
    let cleaned: String = text
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '.' || c == '\'' {
                c
            } else {
                ' '
            }
        })
        .collect();
    cleaned
        .split_whitespace()
        .map(|w| w.trim_matches('.'))
        .filter(|w| !w.is_empty() && !fillers.contains(w))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Lepas imbuhan "-nya" pada kata benda bahasa Indonesia (mis. "suaranya" → "suara",
/// "layarnya" → "layar") agar pencocokan niat lebih natural tanpa mengubah target pencarian.
fn strip_nya(word: &str) -> &str {
    match word.strip_suffix("nya") {
        Some(stem)
            if stem.len() >= 4 && !matches!(word, "berikutnya" | "sebelumnya" | "selanjutnya") =>
        {
            stem
        }
        _ => word,
    }
}

fn has_any(words: &[&str], set: &[&str]) -> bool {
    words
        .iter()
        .any(|w| set.contains(w) || set.contains(&strip_nya(w)))
}

fn has_all(words: &[&str], set: &[&str]) -> bool {
    set.iter()
        .all(|s| words.iter().any(|w| *w == *s || strip_nya(w) == *s))
}

/// Cocokkan dengan tabel perintah pengguna: sama persis, "buka <frasa>", atau sangat mirip.
fn match_user(norm: &str, commands: &[UserCommand]) -> Option<usize> {
    let mut best: Option<(usize, f64)> = None;
    for (i, c) in commands.iter().enumerate() {
        let phrase = normalize(&c.phrase);
        if phrase.is_empty() {
            continue;
        }
        let stripped = strip_verb(norm, OPEN_VERBS).unwrap_or(norm);
        let score = if norm == phrase || stripped == phrase {
            1.0
        } else {
            jaro_winkler(norm, &phrase).max(jaro_winkler(stripped, &phrase))
        };
        if score >= 0.93 && best.map_or(true, |(_, s)| score > s) {
            best = Some((i, score));
        }
    }
    best.map(|(i, _)| i)
}

/// Kalau kalimat diawali salah satu kata kerja, kembalikan sisanya.
fn strip_verb<'a>(norm: &'a str, verbs: &[&str]) -> Option<&'a str> {
    let (first, rest) = norm.split_once(' ').unwrap_or((norm, ""));
    if verbs.contains(&first) {
        let rest = rest
            .trim_start_matches("aplikasi ")
            .trim_start_matches("app ")
            .trim_start_matches("situs ")
            .trim_start_matches("website ")
            .trim_start_matches("web ")
            .trim_start_matches("tentang ")
            .trim_start_matches("about ")
            .trim();
        (!rest.is_empty()).then_some(rest)
    } else {
        None
    }
}

pub fn parse(text: &str, commands: &[UserCommand]) -> Intent {
    // Jawaban singkat dicek sebelum kata pengisi dibuang ("ya" juga pengisi).
    // Hanya kalau semua katanya kata jawaban, supaya "oke buka Chrome" tetap perintah.
    const NO: &[&str] = &[
        "batal", "batalkan", "tidak", "nggak", "gak", "enggak", "jangan", "no", "cancel", "jadi",
    ];
    const YES: &[&str] = &[
        "ya",
        "iya",
        "yes",
        "yup",
        "lanjut",
        "lanjutkan",
        "oke",
        "ok",
        "betul",
        "benar",
        "boleh",
    ];
    let raw = normalize_with(text, &[]);
    let raw_words: Vec<&str> = raw.split(' ').filter(|w| !w.is_empty()).collect();
    let answer_only = !raw_words.is_empty()
        && raw_words
            .iter()
            .all(|w| NO.contains(w) || YES.contains(w) || FILLERS.contains(w));
    if answer_only {
        if has_any(&raw_words, NO) {
            return Intent::No;
        }
        if has_any(&raw_words, YES) {
            return Intent::Yes;
        }
    }
    let norm = normalize(text);
    if norm.is_empty() {
        return Intent::Unknown;
    }
    if let Some(i) = match_user(&norm, commands) {
        return Intent::User(i);
    }
    if let Some(t) = parse_dictation(text) {
        return Intent::Type(t);
    }
    if let Some((msg, recipient)) = parse_send_message(text) {
        return Intent::SendMessage {
            text: msg,
            recipient,
        };
    }
    if let Some(memory) = parse_memory(&raw_words) {
        let start = raw_words
            .iter()
            .position(|w| !matches!(*w, "tolong" | "coba" | "please" | "oke" | "ok" | "hei"));
        let is_ingetin_reminder = start.is_some_and(|i| {
            raw_words[i] == "ingetin"
                && !matches!(
                    raw_words.get(i + 1).copied(),
                    Some("bahwa" | "kalau" | "kalo" | "that")
                )
        });
        return if is_ingetin_reminder {
            parse_alarm(&raw_words).unwrap_or(memory)
        } else {
            memory
        };
    }
    if let Some(alarm) = parse_alarm(&raw_words) {
        return alarm;
    }
    if super::calc::evaluate(text, false).is_some() {
        return Intent::Calculate(text.trim().to_string());
    }
    let w: Vec<&str> = norm.split(' ').collect();

    if let Some(bright) = parse_brightness(&w) {
        return bright;
    }

    if has_any(&w, &["briefing", "brifing"])
        || (has_any(&w, &["rangkuman", "ringkasan"]) && has_any(&w, &["pagi", "hari"]))
        || has_all(&w, &["morning", "briefing"])
    {
        return Intent::Briefing;
    }

    // Pencarian web dicek lebih awal agar "cari cara restart router" atau "cari video ganti oli"
    // tidak salah memicu Restart/NextTrack/Sleep/Battery.
    if let Some(q) = strip_verb(&norm, SEARCH_VERBS) {
        if GOOGLE_OPEN_TARGETS.contains(&norm.as_str()) {
            return Intent::Open(norm);
        }
        return Intent::Search(q.to_string());
    }

    // Musik lokal & Spotify/YouTube dicek sebelum baterai/cuaca/jadwal/sleep agar
    // "play Battery on Spotify" atau "play sleep music on spotify" tetap memutar lagu.
    if has_any(&w, PLAY_VERBS) && is_local(&norm, &w) {
        let rest: Vec<&str> = w
            .iter()
            .copied()
            .filter(|x| !LOCAL_NOISE.contains(x))
            .collect();
        return Intent::PlayLocal(play_query(&rest));
    }
    if has_any(&w, PLAY_VERBS) {
        if has_any(&w, &["spotify", "spotifai"]) {
            return Intent::PlaySpotify(play_query(&w));
        }
        if has_any(&w, &["youtube", "yutub"]) {
            return Intent::PlayYouTube(play_query(&w));
        }
        // "putar video pertama", "play video lofi" (tanpa judul = lanjutkan video yang dijeda).
        if has_any(&w, &["video", "videonya"]) {
            let q = play_query(&w);
            if q.is_some() || has_any(&w, &["pertama", "first", "teratas"]) {
                return Intent::PlayYouTube(q);
            }
        }
    }

    if let Some(intent) = parse_copy_last(&w) {
        return intent;
    }
    if let Some(intent) = parse_notifications(&w) {
        return intent;
    }
    if let Some(intent) = parse_battery(&w) {
        return intent;
    }
    if let Some(intent) = parse_weather(&raw_words) {
        return intent;
    }
    if let Some(intent) = parse_schedule(&w) {
        return intent;
    }

    if has_any(&w, &["clipboard", "klipbor"])
        && has_any(&w, &["baca", "bacakan", "bacain", "isi", "read"])
        && !has_any(
            &w,
            &[
                "ringkas",
                "ringkaskan",
                "terjemahkan",
                "jelaskan",
                "summarize",
                "translate",
            ],
        )
    {
        return Intent::ReadClipboard;
    }
    if w.len() <= 5
        && has_any(&w, &["jendela", "aplikasi", "window", "app", "program"])
        && has_any(&w, &["apa", "what", "which"])
        && has_any(&w, &["ini", "this", "aktif"])
    {
        return Intent::ActiveWindow;
    }

    let is_pc = has_any(&w, &["komputer", "laptop", "pc", "computer", "windows"]);
    let turn_off = has_any(&w, &["matikan", "matiin", "shutdown", "shut"]);

    // Daya dan layar.
    if has_any(&w, &["restart", "reboot"])
        || (has_any(&w, &["mulai", "nyalakan"]) && has_any(&w, &["ulang"]))
    {
        return Intent::Restart;
    }
    if has_any(&w, &["layar", "monitor", "screen", "display"])
        && (turn_off || has_any(&w, &["off"]))
    {
        return Intent::ScreenOff;
    }
    if (turn_off && is_pc) || norm == "shutdown" || has_all(&w, &["shut", "down"]) {
        return Intent::Shutdown;
    }
    if has_any(&w, &["tidurkan", "sleep"]) || (has_any(&w, &["mode"]) && has_any(&w, &["tidur"])) {
        return Intent::Sleep;
    }
    // "kunci" juga kata biasa ("kunci gitar", "caps lock"): hanya kalau jelas soal komputer/layar,
    // atau diucapkan sendiri.
    if has_any(&w, &["kunci", "lock"])
        && (is_pc || has_any(&w, &["layar", "screen"]) || w.len() == 1)
    {
        return Intent::Lock;
    }

    // Volume dan media.
    let volume = has_any(
        &w,
        &[
            "volume",
            "volumenya",
            "suara",
            "suaranya",
            "sound",
            "soundnya",
            "audio",
            "audionya",
        ],
    );
    if has_any(&w, &["bisukan", "mute", "unmute", "senyap"]) {
        return Intent::Mute;
    }
    if volume {
        let up = has_any(
            &w,
            &[
                "naikkan",
                "naikan",
                "naikin",
                "besarkan",
                "kencangkan",
                "keraskan",
                "tingkatkan",
                "naik",
                "up",
                "louder",
                "increase",
                "raise",
                "tambah",
                "tambahkan",
                "gedein",
            ],
        );
        let down = has_any(
            &w,
            &[
                "turunkan", "turunan", "turunin", "kecilkan", "pelankan", "turun", "down",
                "kurangi", "kecilin", "quieter", "decrease", "lower",
            ],
        );
        let has_set_verb = has_any(&w, &["atur", "set", "ubah", "jadikan", "jadi"]);
        let bare_volume = !up && !down && has_any(&w, &["volume", "volumenya"]) && w.len() <= 3;
        let target_level = percent_after_marker(&w).or_else(|| {
            (has_set_verb || bare_volume)
                .then(|| extract_percent(&w))
                .flatten()
        });
        if let Some(level) = target_level {
            return Intent::VolumeSet(level.min(100));
        }
        let max_words = ["maksimal", "maksimum", "penuh", "full", "max", "tertinggi"];
        let marker_max = w.iter().enumerate().any(|(pos, &tok)| {
            matches!(tok, "ke" | "to") && has_any(&w[pos + 1..(pos + 3).min(w.len())], &max_words)
        });
        if ((has_set_verb || bare_volume) && has_any(&w, &max_words)) || marker_max {
            return Intent::VolumeSet(100);
        }
        if up && !down {
            return Intent::VolumeUp(parse_volume_amount(&w));
        }
        if down && !up {
            return Intent::VolumeDown(parse_volume_amount(&w));
        }
    }
    if has_any(&w, &["lagu", "musik", "music", "track", "song", "video"]) {
        if has_any(
            &w,
            &[
                "berikutnya",
                "selanjutnya",
                "next",
                "skip",
                "lewati",
                "ganti",
            ],
        ) {
            return Intent::NextTrack;
        }
        if has_any(&w, &["sebelumnya", "previous", "prev", "kembali"]) {
            return Intent::PrevTrack;
        }
        if has_any(
            &w,
            &[
                "putar",
                "play",
                "jeda",
                "pause",
                "lanjutkan",
                "hentikan",
                "stop",
                "resume",
            ],
        ) {
            return Intent::PlayPause;
        }
    }
    if matches!(norm.as_str(), "play" | "pause" | "jeda" | "putar") {
        return Intent::PlayPause;
    }

    // Lain-lain.
    if has_any(&w, &["screenshot", "tangkapan"]) || has_all(&w, &["potong", "layar"]) {
        return Intent::Screenshot;
    }
    // Kata kerjanya harus di depan: "pindahkan file ke desktop" bukan perintah ini.
    if has_any(&w, &["desktop"])
        && ["tampilkan", "lihat", "show", "kecilkan", "minimize", "ke"].contains(&w[0])
    {
        return Intent::ShowDesktop;
    }
    if let Some(intent) = parse_window(&norm, &w) {
        return intent;
    }
    // Pertanyaan jam/tanggal yang pendek dan tanpa tempat ("jam berapa di Tokyo" → AI,
    // "apa merek jam bagus" → AI).
    let short_question = w.len() <= 4 && !has_any(&w, &["di", "in", "at"]);
    if short_question
        && ((has_any(&w, &["jam", "pukul"]) && has_any(&w, &["berapa"]))
            || has_all(&w, &["what", "time"]))
    {
        return Intent::Time;
    }
    if short_question
        && ((has_any(&w, &["tanggal", "date"]) && has_any(&w, &["berapa", "what"]))
            || norm.contains("hari apa")
            || norm.contains("what day"))
    {
        return Intent::Date;
    }

    if let Some(target) = strip_verb(&norm, CLOSE_VERBS) {
        let target = target
            .trim_start_matches("dari ")
            .trim_start_matches("tab ")
            .trim_start_matches("jendela ")
            .trim_start_matches("window ")
            .trim();
        if !target.is_empty() && !matches!(target, "tab" | "jendela" | "window") {
            return Intent::Close(target.to_string());
        }
    }
    if let Some(target) = strip_verb(&norm, OPEN_VERBS) {
        return Intent::Open(target.to_string());
    }
    if let Some(intent) = parse_arrange_window(&w) {
        return intent;
    }
    Intent::Unknown
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::CommandKind;

    fn p(text: &str) -> Intent {
        parse(text, &[])
    }

    #[test]
    fn close_variants() {
        assert_eq!(p("tutup YouTube"), Intent::Close("youtube".into()));
        assert_eq!(
            p("coba close Spotify dong"),
            Intent::Close("spotify".into())
        );
        assert_eq!(p("tutup tab YouTube"), Intent::Close("youtube".into()));
        assert_eq!(p("keluar dari Chrome"), Intent::Close("chrome".into()));
        // Daya tetap dikenali lebih dulu.
        assert_eq!(p("matikan komputer"), Intent::Shutdown);
        assert_eq!(p("matikan layar"), Intent::ScreenOff);
    }

    #[test]
    fn open_variants() {
        assert_eq!(p("buka Chrome."), Intent::Open("chrome".into()));
        assert_eq!(
            p("Tolong bukakan YouTube dong"),
            Intent::Open("youtube".into())
        );
        assert_eq!(p("open notepad please"), Intent::Open("notepad".into()));
        assert_eq!(
            p("buka aplikasi Visual Studio Code"),
            Intent::Open("visual studio code".into())
        );
        assert_eq!(p("buka kompas.com"), Intent::Open("kompas.com".into()));
    }

    #[test]
    fn search() {
        assert_eq!(
            p("cari resep nasi goreng"),
            Intent::Search("resep nasi goreng".into())
        );
        assert_eq!(
            p("search about rust tauri"),
            Intent::Search("rust tauri".into())
        );
    }

    #[test]
    fn system() {
        assert_eq!(p("matikan layar"), Intent::ScreenOff);
        assert_eq!(p("matikan komputer"), Intent::Shutdown);
        assert_eq!(p("restart laptop"), Intent::Restart);
        assert_eq!(p("kunci komputer"), Intent::Lock);
        assert_eq!(p("naikkan volume"), Intent::VolumeUp(10));
        assert_eq!(p("naikan volume"), Intent::VolumeUp(10));
        assert_eq!(p("naikkan volume 20"), Intent::VolumeUp(20));
        assert_eq!(p("naikin volume 30 persen"), Intent::VolumeUp(30));
        assert_eq!(p("naikan volume ke 60%"), Intent::VolumeSet(60));
        assert_eq!(p("Naikkan volume ke 60%."), Intent::VolumeSet(60));
        assert_eq!(p("turunkan volume ke 30%"), Intent::VolumeSet(30));
        assert_eq!(p("atur volume 50 persen"), Intent::VolumeSet(50));
        assert_eq!(p("set volume to 40%"), Intent::VolumeSet(40));
        assert_eq!(p("set volume 60 percent"), Intent::VolumeSet(60));
        assert_eq!(
            p("raise volume from 20 to 60 percent"),
            Intent::VolumeSet(60)
        );
        assert_eq!(
            p("raise volume to 60 percent to avoid missing calls"),
            Intent::VolumeSet(60)
        );
        assert_eq!(
            p("raise volume to 60 percent to answer two calls"),
            Intent::VolumeSet(60)
        );
        assert_eq!(
            p("set volume to twenty five percent"),
            Intent::VolumeSet(25)
        );
        assert_eq!(
            p("raise volume 20 to avoid missing calls"),
            Intent::VolumeUp(20)
        );
        assert_eq!(
            p("naikkan volume dari 20 ke 60 persen"),
            Intent::VolumeSet(60)
        );
        assert_eq!(p("volume 60%"), Intent::VolumeSet(60));
        assert_eq!(p("volume maksimal"), Intent::VolumeSet(100));
        assert_eq!(p("naikkan volume ke maksimal"), Intent::VolumeSet(100));
        assert_eq!(p("turunkan suara 5"), Intent::VolumeDown(5));
        assert_eq!(p("kecilkan volume dua puluh lima"), Intent::VolumeDown(25));
        assert_eq!(p("besarkan suara setengah"), Intent::VolumeUp(50));
        assert_eq!(p("volume down 15%"), Intent::VolumeDown(15));
        assert_eq!(
            p("volume down one hundred percent"),
            Intent::VolumeDown(100)
        );
        assert_eq!(p("naikkan suara sedikit"), Intent::VolumeUp(4));
        assert_eq!(p("kecilkan suaranya"), Intent::VolumeDown(10));
        assert_eq!(p("matikan layarnya"), Intent::ScreenOff);
        assert_eq!(p("ganti lagunya"), Intent::NextTrack);
        assert_eq!(p("gedein volumenya"), Intent::VolumeUp(10));
        assert_eq!(p("kecilkan suara"), Intent::VolumeDown(10));
        assert_eq!(p("bisukan"), Intent::Mute);
        assert_eq!(p("lagu berikutnya"), Intent::NextTrack);
        assert_eq!(p("jeda musik"), Intent::PlayPause);
        assert_eq!(p("putar video"), Intent::PlayPause);
    }

    #[test]
    fn play_on_services() {
        assert_eq!(p("play music di spotify"), Intent::PlaySpotify(None));
        assert_eq!(p("putar lagu di Spotify dong"), Intent::PlaySpotify(None));
        assert_eq!(
            p("putar Hindia di Spotify"),
            Intent::PlaySpotify(Some("hindia".into()))
        );
        assert_eq!(
            p("play lofi hip hop di YouTube"),
            Intent::PlayYouTube(Some("lofi hip hop".into()))
        );
        assert_eq!(p("play video pertama"), Intent::PlayYouTube(None));
        assert_eq!(
            p("putar video pertama di youtube"),
            Intent::PlayYouTube(None)
        );
        assert_eq!(
            p("putar video kucing lucu"),
            Intent::PlayYouTube(Some("kucing lucu".into()))
        );
        assert_eq!(p("tutup Spotify"), Intent::Close("spotify".into()));
        assert_eq!(p("jam berapa sekarang?"), Intent::Time);
        assert_eq!(p("hari apa ini"), Intent::Date);
        assert_eq!(p("tampilkan desktop"), Intent::ShowDesktop);
        assert_eq!(
            p("minimize Chrome"),
            Intent::Minimize(Some("chrome".into()))
        );
        assert_eq!(p("minimize"), Intent::Minimize(None));
        assert_eq!(p("kecilkan jendela ini"), Intent::Minimize(None));
        assert_eq!(
            p("kecilkan jendela Spotify"),
            Intent::Minimize(Some("spotify".into()))
        );
        assert_eq!(p("minimize semua jendela"), Intent::ShowDesktop);
        assert_eq!(p("minimize all windows"), Intent::ShowDesktop);
        assert_eq!(p("minimize everything"), Intent::ShowDesktop);
        assert_eq!(
            p("minimize aplikasi everything"),
            Intent::Minimize(Some("everything".into()))
        );
        assert_eq!(
            p("minimize chrome"),
            Intent::Minimize(Some("chrome".into()))
        );
        assert_eq!(p("maximize Word"), Intent::Maximize(Some("word".into())));
        assert_eq!(p("maksimalkan jendela ini"), Intent::Maximize(None));
        assert_eq!(p("besarkan jendela"), Intent::Maximize(None));
        // Tanpa kata "jendela", kata kerja umum bukan perintah jendela.
        assert!(!matches!(p("perbesar tulisan"), Intent::Maximize(_)));
        assert_eq!(p("kecilkan suara"), Intent::VolumeDown(10));

        // Penataan jendela (§7.4).
        assert_eq!(
            p("Chrome kiri"),
            Intent::ArrangeWindow {
                target: Some("chrome".into()),
                slot: WindowSlot::Left,
            }
        );
        assert_eq!(
            p("Spotify kanan"),
            Intent::ArrangeWindow {
                target: Some("spotify".into()),
                slot: WindowSlot::Right,
            }
        );
        assert_eq!(
            p("snap Word left"),
            Intent::ArrangeWindow {
                target: Some("word".into()),
                slot: WindowSlot::Left,
            }
        );
        assert_eq!(
            p("move this window to the center"),
            Intent::ArrangeWindow {
                target: None,
                slot: WindowSlot::Center,
            }
        );
        assert_eq!(
            p("geser ke tengah"),
            Intent::ArrangeWindow {
                target: None,
                slot: WindowSlot::Center,
            }
        );
        assert_eq!(
            p("pindahkan Chrome ke layar sebelah"),
            Intent::ArrangeWindow {
                target: Some("chrome".into()),
                slot: WindowSlot::OtherMonitor,
            }
        );
        assert_eq!(
            p("move to other monitor"),
            Intent::ArrangeWindow {
                target: None,
                slot: WindowSlot::OtherMonitor,
            }
        );
        assert_eq!(
            p("geser jendela ini ke sebelah kiri layar"),
            Intent::ArrangeWindow {
                target: None,
                slot: WindowSlot::Left,
            }
        );
        assert_eq!(
            p("move left notes to other monitor"),
            Intent::ArrangeWindow {
                target: Some("left notes".into()),
                slot: WindowSlot::OtherMonitor,
            }
        );
        assert_eq!(
            p("geser jendela ini ke monitor kiri"),
            Intent::ArrangeWindow {
                target: None,
                slot: WindowSlot::Left,
            }
        );
        assert_eq!(
            p("snap Move left"),
            Intent::ArrangeWindow {
                target: Some("move".into()),
                slot: WindowSlot::Left,
            }
        );
        assert_eq!(p("tutup Chrome kiri"), Intent::Close("chrome kiri".into()));
        assert!(!matches!(p("apa arti kiri"), Intent::ArrangeWindow { .. }));
        assert!(!matches!(p("belok kiri"), Intent::ArrangeWindow { .. }));
    }

    #[test]
    fn memory_commands() {
        assert_eq!(
            p("Ingat bahwa lagu favoritku Evaluasi"),
            Intent::Remember("lagu favoritku evaluasi".into())
        );
        assert_eq!(
            p("tolong ingat kalau aku suka kunci gitar"),
            Intent::Remember("aku suka kunci gitar".into())
        );
        assert_eq!(p("apa yang kamu ingat tentang aku?"), Intent::Recall);
        assert_eq!(p("lupakan semua ingatanmu"), Intent::Forget);
        assert_ne!(
            p("ingat nggak lagu favoritku"),
            Intent::Remember("nggak lagu favoritku".into())
        );
    }

    #[test]
    fn local_music_and_briefing() {
        assert_eq!(p("putar musik lokal"), Intent::PlayLocal(None));
        assert_eq!(
            p("putar lagu Hindia dari folder musik"),
            Intent::PlayLocal(Some("hindia".into()))
        );
        assert_eq!(p("play local music"), Intent::PlayLocal(None));
        assert_eq!(p("putar lagu di komputer"), Intent::PlayLocal(None));
        assert_eq!(p("briefing pagi dong"), Intent::Briefing);
        assert_eq!(p("rangkuman pagi"), Intent::Briefing);
    }

    #[test]
    fn alarm_commands() {
        assert_eq!(
            p("pasang alarm jam 7 pagi"),
            Intent::SetAlarmAt {
                hour: 7,
                minute: 0,
                label: String::new(),
            }
        );
        assert_eq!(
            p("atur alarm jam 06.30 untuk bangun"),
            Intent::SetAlarmAt {
                hour: 6,
                minute: 30,
                label: "bangun".into(),
            }
        );
        assert_eq!(
            p("pasang alarm jam 7 malam buat rapat"),
            Intent::SetAlarmAt {
                hour: 19,
                minute: 0,
                label: "rapat".into(),
            }
        );
        assert_eq!(
            p("set alarm 7:30 pm"),
            Intent::SetAlarmAt {
                hour: 19,
                minute: 30,
                label: String::new(),
            }
        );
        assert_eq!(
            p("pasang alarm setengah 7 pagi"),
            Intent::SetAlarmAt {
                hour: 6,
                minute: 30,
                label: String::new(),
            }
        );
        assert_eq!(
            p("pasang alarm 10 menit lagi"),
            Intent::SetAlarmIn {
                seconds: 600,
                label: String::new(),
            }
        );
        assert_eq!(
            p("setel timer 1 jam 30 menit untuk masak"),
            Intent::SetAlarmIn {
                seconds: 5400,
                label: "masak".into(),
            }
        );
        assert_eq!(
            p("pasang alarm setengah jam lagi"),
            Intent::SetAlarmIn {
                seconds: 1800,
                label: String::new(),
            }
        );
        assert_eq!(p("cek alarm"), Intent::ListAlarms);
        assert_eq!(p("batalkan semua alarm"), Intent::CancelAlarm(None));
        assert_eq!(
            p("hapus alarm rapat"),
            Intent::CancelAlarm(Some("rapat".into()))
        );
        assert_eq!(
            p("hapus alarm jam 06:30"),
            Intent::CancelAlarm(Some("06.30".into()))
        );
        assert_eq!(
            p("buat alarm jam 7"),
            Intent::SetAlarmAt {
                hour: 7,
                minute: 0,
                label: String::new(),
            }
        );
        assert_eq!(
            p("set alarm for 7 am"),
            Intent::SetAlarmAt {
                hour: 7,
                minute: 0,
                label: String::new(),
            }
        );
        assert_eq!(
            p("set timer twenty five minutes"),
            Intent::SetAlarmIn {
                seconds: 1500,
                label: String::new(),
            }
        );
        assert_eq!(
            p("set timer for 10 minutes for 7-minute workout"),
            Intent::SetAlarmIn {
                seconds: 600,
                label: "7 minute workout".into(),
            }
        );
        assert_eq!(
            p("pasang alarm 10 menit untuk matikan kompor"),
            Intent::SetAlarmIn {
                seconds: 600,
                label: "matikan kompor".into(),
            }
        );
        assert_eq!(
            p("pasang alarm 10 menit untuk putar musik"),
            Intent::SetAlarmIn {
                seconds: 600,
                label: "putar musik".into(),
            }
        );
        assert_eq!(
            p("ingetin 10 menit lagi"),
            Intent::SetAlarmIn {
                seconds: 600,
                label: String::new(),
            }
        );
        assert_eq!(
            p("ingat bahwa alarm saya jam 7"),
            Intent::Remember("alarm saya jam 7".into())
        );
        assert_eq!(
            p("ingetin bahwa alarm saya jam 7"),
            Intent::Remember("alarm saya jam 7".into())
        );
        assert_eq!(
            p("ingetin saya suka kopi"),
            Intent::Remember("saya suka kopi".into())
        );
        assert_eq!(
            p("putar video alarm 10 menit di youtube"),
            Intent::PlayYouTube(Some("alarm 10 menit".into()))
        );
        assert_eq!(
            p("setel video alarm 10 menit di youtube"),
            Intent::PlayYouTube(Some("alarm 10 menit".into()))
        );
        assert_eq!(p("set timer 0 minutes"), Intent::Unknown);
        assert_eq!(p("set alarm 7:60 am"), Intent::Unknown);
        assert_eq!(p("pasang alarm jam 07.60"), Intent::Unknown);
        assert_eq!(p("matikan alarmnya"), Intent::StopAlarmRing);
        assert_eq!(p("hentikan alarm"), Intent::StopAlarmRing);
        assert_eq!(p("stop alarm"), Intent::StopAlarmRing);
        assert_eq!(p("silence the alarm"), Intent::StopAlarmRing);
        assert_eq!(p("silence the alarm now"), Intent::StopAlarmRing);
        assert_eq!(p("alarmnya matikan"), Intent::StopAlarmRing);
        assert_eq!(p("alarmnya matikan sekarang"), Intent::StopAlarmRing);
        assert_eq!(p("matikan semua alarm"), Intent::CancelAlarm(None));
        assert_eq!(
            p("batalkan semua alarm sekarang"),
            Intent::CancelAlarm(None)
        );
        assert_eq!(
            p("matikan alarm rapat"),
            Intent::CancelAlarm(Some("rapat".into()))
        );
        assert_eq!(
            p("hapus alarm silence"),
            Intent::CancelAlarm(Some("silence".into()))
        );
        assert_eq!(
            p("hapus alarm untuk berhenti"),
            Intent::CancelAlarm(Some("berhenti".into()))
        );
        assert_eq!(
            p("cancel alarm for the meeting"),
            Intent::CancelAlarm(Some("the meeting".into()))
        );
        assert_eq!(p("jam berapa sekarang"), Intent::Time);
    }

    #[test]
    fn dictation_keeps_original_text() {
        assert_eq!(
            p("Ketik, Halo Bos, rapat jam 3 ya?"),
            Intent::Type("Halo Bos, rapat jam 3 ya?".into())
        );
        assert_eq!(
            p("tolong ketikkan terima kasih dan sampai jumpa"),
            Intent::Type("terima kasih dan sampai jumpa".into())
        );
        assert_eq!(p("type hello world."), Intent::Type("hello world.".into()));
        assert_eq!(p("ketik"), Intent::Type(String::new()));
        assert_eq!(p("tuliskan puisi tentang hujan"), Intent::Unknown);
    }

    #[test]
    fn send_message_keeps_original_text_and_skips_non_chat() {
        let msg = |t: &str, r: Option<&str>| Intent::SendMessage {
            text: t.into(),
            recipient: r.map(str::to_string),
        };
        assert_eq!(
            p("Kirim pesan Halo, aku bentar lagi sampai!"),
            msg("Halo, aku bentar lagi sampai!", None)
        );
        assert_eq!(
            p("tolong kirimkan pesan ke WhatsApp: Oke siap"),
            msg("Oke siap", None)
        );
        assert_eq!(
            p("balas di Discord bilang lagi otw nih"),
            msg("lagi otw nih", None)
        );
        assert_eq!(p("balas oke, makasih ya"), msg("oke, makasih ya", None));
        assert_eq!(
            p("send message Hey, be right there!"),
            msg("Hey, be right there!", None)
        );
        assert_eq!(p("reply on Discord: sounds good"), msg("sounds good", None));
        assert_eq!(p("Kirim pesan: Ini penting!"), msg("Ini penting!", None));
        assert_eq!(
            p("Kirim pesan: Dengan hormat, saya izin"),
            msg("Dengan hormat, saya izin", None)
        );
        assert_eq!(
            p("kirim pesan bentar lagi sampai ke Budi di WhatsApp"),
            msg("bentar lagi sampai", Some("Budi"))
        );
        assert_eq!(
            p("kirim pesan halo ke kontak Mama di WA"),
            msg("halo", Some("Mama"))
        );
        assert_eq!(
            p("kirim pesan ke Budi di WhatsApp: Halo bos"),
            msg("Halo bos", Some("Budi"))
        );
        assert_eq!(
            p("kirim WA ke Mama bilang aku sudah pulang"),
            msg("aku sudah pulang", Some("Mama"))
        );
        assert_eq!(p("kirim WA ke Budi halo"), msg("halo", Some("Budi")));
        assert_eq!(
            p("Kirim pesan ke Alvin, ada apa?"),
            msg("ada apa?", Some("Alvin"))
        );
        assert_eq!(
            p("kirim pesan ke Alvin bilang bentar lagi sampai"),
            msg("bentar lagi sampai", Some("Alvin"))
        );
        assert_eq!(
            p("kirim ke Alvin, halo bos"),
            msg("halo bos", Some("Alvin"))
        );
        assert_eq!(p("kirim pesan ke Alvin"), msg("", Some("Alvin")));
        assert_eq!(p("kirim pesan"), msg("", None));
        assert_eq!(p("kirim email ke bos"), Intent::Unknown);
        assert_eq!(p("kirim file laporan"), Intent::Unknown);
        assert_eq!(p("balas dendam itu buruk"), Intent::Unknown);
    }

    #[test]
    fn parses_offline_calculator_and_brightness_intents() {
        assert!(matches!(p("Berapa 125 kali 18?"), Intent::Calculate(_)));
        assert!(matches!(
            p("20 persen dari 450 ribu berapa?"),
            Intent::Calculate(_)
        ));
        assert_eq!(
            p("naikkan kecerahan"),
            Intent::BrightnessUp(DEFAULT_BRIGHTNESS_STEP)
        );
        assert_eq!(
            p("redupkan layar"),
            Intent::BrightnessDown(DEFAULT_BRIGHTNESS_STEP)
        );
        assert_eq!(p("atur kecerahan 60 persen"), Intent::BrightnessSet(60));
        assert_eq!(p("kecerahan maksimal"), Intent::BrightnessSet(100));
        assert_eq!(p("set brightness to 40%"), Intent::BrightnessSet(40));
    }

    #[test]
    fn clipboard_and_window() {
        assert_eq!(p("bacakan clipboard"), Intent::ReadClipboard);
        assert_eq!(p("apa isi clipboard"), Intent::ReadClipboard);
        assert_eq!(p("ringkas isi clipboard"), Intent::Unknown);
        assert_eq!(p("jendela apa ini"), Intent::ActiveWindow);
        assert_eq!(p("aplikasi apa yang aktif ini"), Intent::ActiveWindow);
        assert_eq!(p("buka aplikasi spotify"), Intent::Open("spotify".into()));
    }

    #[test]
    fn confirm() {
        assert_eq!(p("ya"), Intent::Yes);
        assert_eq!(p("iya lanjut"), Intent::Yes);
        assert_eq!(p("jangan"), Intent::No);
        assert_eq!(p("batal"), Intent::No);
        assert_eq!(p("tidak jadi"), Intent::No);
        assert_eq!(p("oke buka chrome"), Intent::Open("chrome".into()));
        assert!(Intent::Shutdown.is_risky());
        assert!(!Intent::Lock.is_risky());
    }

    #[test]
    fn user_table_wins() {
        let cmds = vec![UserCommand {
            phrase: "mode kerja".into(),
            kind: CommandKind::Shell,
            target: "start slack".into(),
        }];
        assert_eq!(parse("Mode kerja.", &cmds), Intent::User(0));
        assert_eq!(parse("buka mode kerja", &cmds), Intent::User(0));
        assert_eq!(parse("buka chrome", &cmds), Intent::Open("chrome".into()));
    }

    #[test]
    fn ordinary_words_are_not_commands() {
        assert_eq!(p("cari kunci gitar"), Intent::Search("kunci gitar".into()));
        assert_eq!(p("apa itu caps lock"), Intent::Unknown);
        assert_eq!(p("kunci"), Intent::Lock);
        assert_eq!(p("kunci layar"), Intent::Lock);
        assert_eq!(p("jam berapa di Tokyo"), Intent::Unknown);
        assert_eq!(p("apa merek jam tangan bagus"), Intent::Unknown);
        assert_eq!(p("apa yang terjadi tanggal 17 agustus"), Intent::Unknown);
        assert_eq!(p("tanggal berapa sekarang"), Intent::Date);
        assert_eq!(p("what time is it"), Intent::Time);
        assert_eq!(p("pindahkan file ke desktop"), Intent::Unknown);
        assert_eq!(p("Google Chrome"), Intent::Open("google chrome".into()));
        assert_eq!(p("google maps"), Intent::Open("google maps".into()));
        assert_eq!(
            p("google translate"),
            Intent::Open("google translate".into())
        );
    }

    #[test]
    fn new_local_intents_and_precedence() {
        assert_eq!(
            p("cari cara restart router"),
            Intent::Search("cara restart router".into())
        );
        assert_eq!(
            p("cari video cara ganti oli"),
            Intent::Search("video cara ganti oli".into())
        );
        assert_eq!(
            p("play sleep music on spotify"),
            Intent::PlaySpotify(Some("sleep".into()))
        );
        assert_eq!(
            p("play Battery on Spotify"),
            Intent::PlaySpotify(Some("battery".into()))
        );
        assert_eq!(
            p("putar Weather di Spotify"),
            Intent::PlaySpotify(Some("weather".into()))
        );
        assert_eq!(p("tutup tab"), Intent::Unknown);
        assert_eq!(p("baterai tinggal berapa"), Intent::Battery);
        assert_eq!(p("lagi ngecas gak"), Intent::Battery);
        assert_eq!(p("cuaca hari ini gimana"), Intent::Weather(None));
        assert_eq!(
            p("cuaca di Surabaya gimana"),
            Intent::Weather(Some("surabaya".into()))
        );
        assert_eq!(
            p("weather for London"),
            Intent::Weather(Some("london".into()))
        );
        assert_eq!(
            p("weather in New York today"),
            Intent::Weather(Some("new york".into()))
        );
        assert_eq!(p("cuaca besok gimana"), Intent::Unknown);
        assert_eq!(p("weather tomorrow"), Intent::Unknown);
        assert_eq!(p("open weather"), Intent::Open("weather".into()));
        assert_eq!(p("close weather"), Intent::Close("weather".into()));
        assert_eq!(p("open battery"), Intent::Open("battery".into()));
        assert_eq!(p("close battery"), Intent::Close("battery".into()));
        assert_eq!(p("ada jadwal apa hari ini"), Intent::Schedule);
        assert_eq!(p("jadwal besok apa aja"), Intent::Unknown);
        assert_eq!(p("schedule next week"), Intent::Unknown);
        assert_eq!(
            p("bacakan notifikasi terakhir"),
            Intent::ReadNotifications { summary: false }
        );
        assert_eq!(
            p("ada notif apa aja"),
            Intent::ReadNotifications { summary: true }
        );
        assert_eq!(p("salin jawaban tadi"), Intent::CopyLastReply);
    }

    #[test]
    fn unknown() {
        assert_eq!(p("apa kabar hari ini"), Intent::Unknown);
        assert_eq!(p(""), Intent::Unknown);
    }
}
