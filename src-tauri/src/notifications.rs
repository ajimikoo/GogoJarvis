//! Penangkap notifikasi Windows untuk Dynamic Island Jarvis.
//!
//! - Membaca notifikasi toast baru secara real-time dari basis data notifikasi Windows
//!   (`%LOCALAPPDATA%\Microsoft\Windows\Notifications\wpndatabase.db`) tanpa butuh izin khusus
//!   atau paket MSIX.
//! - Menampilkan notifikasi sebagai banner elegan di Dynamic Island Jarvis dengan antrean,
//!   tutup otomatis, dan klik untuk menutup langsung.
//! - Memblokir banner bawaan Windows 11 selama opsi aktif lewat antarmuka `IQuietHoursSettings`
//!   (`Microsoft.QuietHoursProfile.AlarmsOnly`) sambil tetap menerima semua notifikasi di
//!   `wpndatabase.db`, lalu mengembalikan profil awal secara otomatis saat opsi dimatikan,
//!   saat Jarvis keluar, atau pulih setelah crash.
//! - Memutar bunyi lembut (`voice::notify_chime`) hanya untuk notifikasi yang tidak memiliki
//!   suara bawaan, dan opsional membacakan pesan chat masuk (WhatsApp/Discord/dll.) beserta
//!   nama pengirimnya bila diaktifkan di Pengaturan.

use std::collections::VecDeque;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

use crate::overlay::{self, NotificationBanner};
use crate::settings::SettingsStore;

/// Warna aksen oranye bawaan Jarvis (sama dengan `SIGNAL` di `island_view`).
const DEFAULT_ACCENT: u32 = 0xff6a33;
/// Lama minimal tampil bila ada notifikasi lain menunggu di antrean.
const MIN_QUEUE_SHOW: Duration = Duration::from_millis(2200);
/// Batas antrean notifikasi agar tidak menumpuk bila terjadi banjir pesan.
const MAX_QUEUED: usize = 8;
/// Jumlah notifikasi terakhir yang disimpan di RAM (untuk perintah "bacakan notifikasi terakhir").
const MAX_RECENT: usize = 5;

static RECENT: OnceLock<Mutex<VecDeque<NotificationBanner>>> = OnceLock::new();

fn recent_store() -> &'static Mutex<VecDeque<NotificationBanner>> {
    RECENT.get_or_init(|| Mutex::new(VecDeque::with_capacity(MAX_RECENT)))
}

fn push_recent(banner: &NotificationBanner) {
    let mut guard = recent_store().lock().unwrap_or_else(|e| e.into_inner());
    if guard.front().is_some_and(|b| b.id == banner.id) {
        return;
    }
    if guard.len() >= MAX_RECENT {
        guard.pop_back();
    }
    guard.push_front(banner.clone());
}

/// Ambil daftar notifikasi terakhir (paling baru di depan) dari memori.
pub fn recent(limit: usize) -> Vec<NotificationBanner> {
    let guard = recent_store().lock().unwrap_or_else(|e| e.into_inner());
    guard.iter().take(limit).cloned().collect()
}

/// Susun teks balasan untuk perintah suara "bacakan notifikasi terakhir" atau "ada notif apa aja".
pub fn format_recent(summary: bool, en: bool) -> String {
    let list = recent(if summary { 3 } else { 1 });
    if list.is_empty() {
        return if en {
            "No notifications have arrived since GogoJarvis started.".into()
        } else {
            "Belum ada notifikasi yang masuk sejak GogoJarvis berjalan.".into()
        };
    }
    if summary && list.len() > 1 {
        let items: Vec<String> = list
            .iter()
            .map(|n| {
                let title = n.title.trim();
                if title.is_empty() {
                    n.app.clone()
                } else {
                    format!("{} ({title})", n.app)
                }
            })
            .collect();
        return if en {
            format!("Recent notifications: {}.", items.join(", "))
        } else {
            format!("Notifikasi terakhir: {}.", items.join(", "))
        };
    }
    let n = &list[0];
    let title = n.title.trim();
    let body = n.body.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut short_body: String = body.chars().take(160).collect();
    if short_body.chars().count() < body.chars().count() {
        short_body.push('…');
    }
    let detail = match (title.is_empty(), short_body.is_empty()) {
        (false, false) => format!("{title}: {short_body}"),
        (false, true) => title.to_string(),
        (true, false) => short_body,
        (true, true) => String::new(),
    };
    if detail.is_empty() {
        return if en {
            format!("Latest notification from {}.", n.app)
        } else {
            format!("Notifikasi terakhir dari {}.", n.app)
        };
    }
    if en {
        format!("From {}: {detail}.", n.app)
    } else {
        format!("Dari {}: {detail}.", n.app)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedToast {
    pub title: String,
    pub body: String,
    /// `<audio silent="true"/>` tertulis eksplisit di payload XML toast.
    pub silent_in_xml: bool,
}

#[derive(Debug, Clone)]
struct QueuedBanner {
    banner: NotificationBanner,
    play_sound: bool,
}

enum QueueEvent {
    Push(QueuedBanner),
    Dismiss(u64),
    ClearAll,
}

static QUEUE_TX: OnceLock<Mutex<Sender<QueueEvent>>> = OnceLock::new();
static WATCHER_TX: OnceLock<Mutex<Sender<()>>> = OnceLock::new();
static READER_TX: OnceLock<Mutex<Sender<String>>> = OnceLock::new();

/// Mulai pemantau notifikasi Windows, antrean banner, dan pembaca pesan chat opsional.
pub fn start(app: &AppHandle) {
    let (qtx, qrx) = mpsc::channel();
    let _ = QUEUE_TX.set(Mutex::new(qtx.clone()));
    let ui_app = app.clone();
    let _ = std::thread::Builder::new()
        .name("jarvis-notify-ui".into())
        .spawn(move || run_queue(ui_app, qrx));

    let (rtx, rrx) = mpsc::channel();
    let _ = READER_TX.set(Mutex::new(rtx));
    let reader_app = app.clone();
    let _ = std::thread::Builder::new()
        .name("jarvis-chat-reader".into())
        .spawn(move || run_chat_reader(reader_app, rrx));

    let (wtx, wrx) = mpsc::channel();
    let _ = WATCHER_TX.set(Mutex::new(wtx));
    let watch_app = app.clone();
    let _ = std::thread::Builder::new()
        .name("jarvis-notify-watch".into())
        .spawn(move || imp::watch(watch_app, qtx, wrx));
}

fn enqueue_chat_speech(text: String) {
    if let Some(tx) = READER_TX.get() {
        let _ = tx.lock().unwrap_or_else(|e| e.into_inner()).send(text);
    }
}

fn run_chat_reader(app: AppHandle, rx: mpsc::Receiver<String>) {
    while let Ok(first) = rx.recv() {
        // Bila beberapa pesan masuk bersamaan, baca paling banyak 3 pesan terbaru agar tidak basi.
        let mut batch = VecDeque::from([first]);
        while let Ok(more) = rx.try_recv() {
            if batch.len() >= 3 {
                batch.pop_front();
            }
            batch.push_back(more);
        }
        for msg in batch {
            let s = app.state::<SettingsStore>().get();
            if !s.jarvis_enabled
                || !s.read_incoming_messages
                || !s.voice_enabled
                || s.voice_volume == 0
            {
                continue;
            }
            // Tunggu sebentar jika Jarvis sedang bicara/mendengar, jangan memotong perintah pengguna.
            let wait_deadline = Instant::now() + Duration::from_secs(4);
            while (app.state::<crate::assistant::Assistant>().is_busy()
                || app.state::<crate::ear::Ear>().is_armed())
                && Instant::now() < wait_deadline
            {
                std::thread::sleep(Duration::from_millis(120));
            }
            if app.state::<crate::assistant::Assistant>().is_busy()
                || app.state::<crate::ear::Ear>().is_armed()
            {
                continue;
            }
            let alive = || {
                let s = app.state::<SettingsStore>().get();
                s.jarvis_enabled
                    && s.read_incoming_messages
                    && !app.state::<crate::assistant::Assistant>().is_busy()
                    && !app.state::<crate::ear::Ear>().is_armed()
            };
            if let Err(e) = crate::voice::speak(&app, &msg, alive) {
                log::debug!("notifikasi suara chat: {e}");
            }
        }
    }
}

/// Dipanggil saat pengaturan Dynamic Island berubah.
pub fn wake_settings() {
    if let Some(tx) = WATCHER_TX.get() {
        let _ = tx.lock().unwrap_or_else(|e| e.into_inner()).send(());
    }
}

/// Tutup notifikasi yang sedang tampil di Dynamic Island bila ID-nya masih cocok.
pub fn dismiss_current(id: u64) {
    if let Some(tx) = QUEUE_TX.get() {
        let _ = tx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .send(QueueEvent::Dismiss(id));
    }
}

/// Dipanggil saat Jarvis keluar agar penekanan banner bawaan Windows selalu dikembalikan.
pub fn shutdown() {
    imp::shutdown();
}

fn run_queue(app: AppHandle, rx: mpsc::Receiver<QueueEvent>) {
    let mut pending: VecDeque<QueuedBanner> = VecDeque::new();
    let mut showing: Option<(u64, Instant)> = None;

    loop {
        let show_secs = app
            .state::<SettingsStore>()
            .get()
            .hide_after_secs
            .clamp(2, 15) as u64;
        let full_duration = Duration::from_secs(show_secs);

        let timeout = showing.map(|(_, shown_at)| {
            let target = if pending.is_empty() {
                full_duration
            } else {
                MIN_QUEUE_SHOW
            };
            target.saturating_sub(shown_at.elapsed())
        });

        let event = match timeout {
            Some(wait) => match rx.recv_timeout(wait) {
                Ok(ev) => Some(ev),
                Err(RecvTimeoutError::Timeout) => {
                    advance_queue(&app, &mut pending, &mut showing);
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => return,
            },
            None => match rx.recv() {
                Ok(ev) => Some(ev),
                Err(_) => return,
            },
        };

        let Some(event) = event else { continue };
        match event {
            QueueEvent::Push(item) => {
                push_recent(&item.banner);
                if crate::overlay::is_island_dnd_active() {
                    continue;
                }
                if showing.is_none() {
                    show_banner(&app, item, &mut showing);
                } else {
                    if pending.len() >= MAX_QUEUED {
                        pending.pop_front();
                    }
                    pending.push_back(item);
                }
            }
            QueueEvent::Dismiss(id) => {
                if showing.is_some_and(|(cur, _)| cur == id) {
                    advance_queue(&app, &mut pending, &mut showing);
                }
            }
            QueueEvent::ClearAll => {
                pending.clear();
                showing = None;
                overlay::set_notification(None);
            }
        }
    }
}

fn show_banner(app: &AppHandle, item: QueuedBanner, showing: &mut Option<(u64, Instant)>) {
    let id = item.banner.id;
    let play_sound = item.play_sound;
    overlay::set_notification(Some(item.banner));
    *showing = Some((id, Instant::now()));
    if play_sound {
        crate::voice::notify_chime(app);
    }
}

fn advance_queue(
    app: &AppHandle,
    pending: &mut VecDeque<QueuedBanner>,
    showing: &mut Option<(u64, Instant)>,
) {
    if crate::overlay::is_island_dnd_active() {
        pending.clear();
        *showing = None;
        overlay::set_notification(None);
        return;
    }
    if let Some(next) = pending.pop_front() {
        show_banner(app, next, showing);
    } else {
        *showing = None;
        overlay::set_notification(None);
    }
}

/// Urai XML payload toast Windows menjadi judul, isi, dan status audio senyap.
#[cfg(test)]
pub fn parse_toast_xml(xml: &str, app_name: &str) -> Option<ParsedToast> {
    parse_toast_xml_for_app(xml, "", app_name)
}

/// Urai XML payload toast dengan menyertakan `primary_id` untuk deteksi app (mis. Discord).
pub fn parse_toast_xml_for_app(xml: &str, primary_id: &str, app_name: &str) -> Option<ParsedToast> {
    let stripped = strip_xml_comments(xml);
    let lower = stripped.to_ascii_lowercase();
    let is_discord = is_discord_notification(primary_id, app_name);
    let mut texts: Vec<String> = Vec::new();
    let mut cursor = 0;

    while let Some(rel_start) = lower[cursor..].find("<text") {
        let start = cursor + rel_start;
        let after_tag = start + 5;
        let boundary = lower
            .as_bytes()
            .get(after_tag)
            .copied()
            .is_some_and(|b| b == b'>' || b == b'/' || b.is_ascii_whitespace());
        if !boundary {
            cursor = after_tag;
            continue;
        }
        let Some(rel_open_end) = stripped[after_tag..].find('>') else {
            break;
        };
        let open_end = after_tag + rel_open_end;
        // Tag self-closing `<text/>` tidak punya isi.
        if stripped[..open_end].trim_end().ends_with('/') {
            cursor = open_end + 1;
            continue;
        }
        let content_start = open_end + 1;
        let Some(rel_close) = lower[content_start..].find("</text>") else {
            break;
        };
        let content_end = content_start + rel_close;
        let extracted = extract_xml_text(&stripped[content_start..content_end]);
        // Bidi control harus dibuang sebelum deteksi prefix baris Discord karena
        // Discord sering membungkus awal baris dengan U+2068..U+2069.
        let no_bidi = strip_bidi_controls(&extracted);
        let cleaned = if is_discord {
            collapse_whitespace(&clean_discord_markdown(&no_bidi))
        } else {
            collapse_whitespace(&no_bidi)
        };
        if !cleaned.is_empty() {
            texts.push(cleaned);
        }
        cursor = content_end + 7;
    }

    if texts.is_empty() {
        return None;
    }

    // Bila baris pertama sama persis dengan nama aplikasi (mis. Electron/Antigravity),
    // naikkan baris kedua sebagai judul agar tidak tampil ganda di banner.
    if texts.len() >= 2 && texts[0].eq_ignore_ascii_case(app_name.trim()) {
        texts.remove(0);
    }

    let title = texts.remove(0);
    let body = texts.join(" · ");
    let silent_in_xml = has_silent_audio_tag(&strip_cdata(&lower));

    Some(ParsedToast {
        title,
        body,
        silent_in_xml,
    })
}

fn strip_cdata(lower_xml: &str) -> String {
    let mut out = String::with_capacity(lower_xml.len());
    let mut rest = lower_xml;
    while let Some(start) = rest.find("<![cdata[") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 9..];
        let Some(end) = after.find("]]>") else {
            return out;
        };
        rest = &after[end + 3..];
    }
    out.push_str(rest);
    out
}

/// Buang komentar XML (`<!-- ... -->`) di luar bagian CDATA agar tag di dalam komentar
/// tidak ikut terbaca, sekaligus tetap mempertahankan isi `<![CDATA[...]]>`.
fn strip_xml_comments(xml: &str) -> String {
    let mut out = String::with_capacity(xml.len());
    let mut rest = xml;
    while !rest.is_empty() {
        let next_comment = rest.find("<!--");
        let next_cdata = rest.find("<![CDATA[");
        match (next_comment, next_cdata) {
            (Some(c), Some(cd)) if cd < c => {
                out.push_str(&rest[..cd]);
                let after = &rest[cd + 9..];
                if let Some(end) = after.find("]]>") {
                    out.push_str(&rest[cd..cd + 9 + end + 3]);
                    rest = &after[end + 3..];
                } else {
                    out.push_str(&rest[cd..]);
                    break;
                }
            }
            (Some(c), _) => {
                out.push_str(&rest[..c]);
                let after = &rest[c + 4..];
                let Some(end) = after.find("-->") else {
                    break;
                };
                rest = &after[end + 3..];
            }
            (None, _) => {
                out.push_str(rest);
                break;
            }
        }
    }
    out
}

/// Urai isi elemen `<text>`: bagian `<![CDATA[...]]>` diambil apa adanya tanpa delimiter,
/// sedangkan teks biasa di luar CDATA di-unescape entitas XML-nya.
fn extract_xml_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find("<![CDATA[") {
        out.push_str(&decode_xml_entities(&rest[..start]));
        let after = &rest[start + 9..];
        if let Some(end) = after.find("]]>") {
            out.push_str(&after[..end]);
            rest = &after[end + 3..];
        } else {
            out.push_str(after);
            return out;
        }
    }
    out.push_str(&decode_xml_entities(rest));
    out
}

/// Cek apakah ada elemen XML `<audio ...>` dengan atribut tepat `silent="true"`.
fn has_silent_audio_tag(lower_xml: &str) -> bool {
    let mut cursor = 0;
    while let Some(rel) = lower_xml[cursor..].find("<audio") {
        let after_name = cursor + rel + 6;
        let boundary = lower_xml
            .as_bytes()
            .get(after_name)
            .copied()
            .is_some_and(|b| b == b'>' || b == b'/' || b.is_ascii_whitespace());
        if !boundary {
            cursor = after_name;
            continue;
        }
        let Some(end_rel) = lower_xml[after_name..].find('>') else {
            break;
        };
        let attrs = &lower_xml[after_name..after_name + end_rel];
        if xml_attr_equals(attrs, "silent", "true") {
            return true;
        }
        cursor = after_name + end_rel + 1;
    }
    false
}

/// Urai daftar atribut di dalam tag pembuka XML dan cek kecocokan `name="expected"`.
fn xml_attr_equals(attrs: &str, target_name: &str, expected_value: &str) -> bool {
    let bytes = attrs.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        let name_start = i;
        while i < bytes.len()
            && !bytes[i].is_ascii_whitespace()
            && bytes[i] != b'='
            && bytes[i] != b'/'
        {
            i += 1;
        }
        let name = &attrs[name_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let quote = bytes[i];
        let val = if quote == b'"' || quote == b'\'' {
            i += 1;
            let val_start = i;
            while i < bytes.len() && bytes[i] != quote {
                i += 1;
            }
            let v = &attrs[val_start..i];
            if i < bytes.len() {
                i += 1;
            }
            v
        } else {
            let val_start = i;
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'/' {
                i += 1;
            }
            &attrs[val_start..i]
        };
        if name == target_name && val.trim() == expected_value {
            return true;
        }
    }
    false
}

fn decode_xml_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let Some(semi) = after.find(';') else {
            out.push('&');
            rest = after;
            continue;
        };
        let entity = &after[..semi];
        match entity {
            "amp" => out.push('&'),
            "lt" => out.push('<'),
            "gt" => out.push('>'),
            "quot" => out.push('"'),
            "apos" => out.push('\''),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                if let Some(ch) = u32::from_str_radix(&entity[2..], 16)
                    .ok()
                    .and_then(char::from_u32)
                {
                    out.push(ch);
                }
            }
            _ if entity.starts_with('#') => {
                if let Some(ch) = entity[1..].parse::<u32>().ok().and_then(char::from_u32) {
                    out.push(ch);
                }
            }
            _ => {
                out.push('&');
                out.push_str(entity);
                out.push(';');
            }
        }
        rest = &after[semi + 1..];
    }
    out.push_str(rest);
    out
}

fn strip_bidi_controls(input: &str) -> String {
    input
        .chars()
        .filter(|&c| {
            !matches!(
                c,
                '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
            )
        })
        .collect()
}

fn collapse_whitespace(input: &str) -> String {
    input.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn clean_text(input: &str) -> String {
    collapse_whitespace(&strip_bidi_controls(input))
}

fn is_discord_notification(primary_id: &str, app_name: &str) -> bool {
    let has_discord_token = |s: &str| {
        s.to_ascii_lowercase()
            .split(['.', '_', '!', '\\', '/', '-', ' '])
            .any(|tok| matches!(tok, "discord" | "discordptb" | "discordcanary"))
    };
    has_discord_token(app_name) || has_discord_token(primary_id)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DelimKind {
    Star,
    Underline,
    Strike,
    Spoiler,
}

enum InlineToken {
    Text(String),
    Delim {
        kind: DelimKind,
        len: usize,
        can_open: bool,
        can_close: bool,
        raw: String,
    },
}

/// Bersihkan format Markdown Discord per baris sebelum newline digabung menjadi spasi.
fn clean_discord_markdown(input: &str) -> String {
    let lines: Vec<&str> = input
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    let mut out = String::with_capacity(input.len());
    let mut in_code_block = false;
    let mut quoted_code_block = false;

    for (idx, raw_line) in lines.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        if in_code_block {
            let trimmed = if quoted_code_block {
                strip_quote_prefix(raw_line.trim_start_matches([' ', '\t'])).1
            } else {
                raw_line.trim_start_matches([' ', '\t'])
            };
            if let Some(after) = trimmed.strip_prefix("```") {
                in_code_block = false;
                quoted_code_block = false;
                let rest = after.trim_start_matches([' ', '\t']);
                if !rest.is_empty() {
                    out.push_str(&clean_discord_inline(rest));
                }
            } else {
                out.push_str(raw_line);
            }
            continue;
        }

        let (had_quote, after_quote) = strip_quote_prefix(raw_line.trim_start_matches([' ', '\t']));
        if let Some(after_fence) = after_quote.strip_prefix("```") {
            // Jika penutup ``` ada di baris yang sama (mis. ```kode```), serahkan ke inline.
            if after_fence.contains("```") {
                out.push_str(&clean_discord_inline(after_quote));
            } else {
                in_code_block = true;
                quoted_code_block = had_quote;
                let trimmed_after = after_fence.trim();
                let has_more_lines = idx + 1 < lines.len();
                let is_lang_tag = has_more_lines
                    && !trimmed_after.is_empty()
                    && trimmed_after.len() <= 20
                    && trimmed_after.bytes().all(|b| {
                        b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'_' | b'#')
                    });
                if !trimmed_after.is_empty() && !is_lang_tag {
                    out.push_str(after_fence.trim_start_matches([' ', '\t']));
                }
            }
            continue;
        }

        let stripped = strip_discord_block_prefix(after_quote);
        out.push_str(&clean_discord_inline(stripped));
    }
    out
}

fn strip_quote_prefix(s: &str) -> (bool, &str) {
    if let Some(rest) = s.strip_prefix(">>>") {
        if rest.is_empty() || rest.as_bytes()[0].is_ascii_whitespace() {
            return (true, rest.trim_start_matches([' ', '\t']));
        }
    } else if let Some(rest) = s.strip_prefix('>') {
        if rest.is_empty() || rest.as_bytes()[0].is_ascii_whitespace() {
            return (true, rest.trim_start_matches([' ', '\t']));
        }
    }
    (false, s)
}

fn strip_discord_block_prefix(s: &str) -> &str {
    if let Some(rest) = s.strip_prefix("-#") {
        if rest.as_bytes().first().is_some_and(u8::is_ascii_whitespace) {
            return rest.trim_start_matches([' ', '\t']);
        }
    }
    let hashes = s.bytes().take(4).take_while(|&b| b == b'#').count();
    if (1..=3).contains(&hashes)
        && s.as_bytes()
            .get(hashes)
            .is_some_and(|b| matches!(b, b' ' | b'\t'))
    {
        return s[hashes..].trim_start_matches([' ', '\t']);
    }
    s
}

fn push_inline_text(tokens: &mut Vec<InlineToken>, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(InlineToken::Text(last)) = tokens.last_mut() {
        last.push_str(text);
    } else {
        tokens.push(InlineToken::Text(text.to_string()));
    }
}

fn push_inline_char(tokens: &mut Vec<InlineToken>, ch: char) {
    if let Some(InlineToken::Text(last)) = tokens.last_mut() {
        last.push(ch);
    } else {
        let mut s = String::new();
        s.push(ch);
        tokens.push(InlineToken::Text(s));
    }
}

fn parse_discord_custom_emoji(s: &str) -> Option<(usize, &str)> {
    let prefix_len = if s.starts_with("<a:") {
        3
    } else if s.starts_with("<:") {
        2
    } else {
        return None;
    };
    let rest = &s[prefix_len..];
    let colon = rest.find(':')?;
    let name = &rest[..colon];
    if name.is_empty()
        || name
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '<' | '>' | '\\'))
    {
        return None;
    }
    let after_colon = &rest[colon + 1..];
    let gt = after_colon.find('>')?;
    let id = &after_colon[..gt];
    if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((prefix_len + colon + 1 + gt + 1, name))
}

fn parse_discord_autolink(s: &str) -> Option<(usize, &str)> {
    if !(s.starts_with("<http://") || s.starts_with("<https://")) {
        return None;
    }
    let gt = s[1..].find('>')?;
    let url = &s[1..1 + gt];
    if url.is_empty() || url.chars().any(|c| c.is_whitespace() || c == '<') {
        return None;
    }
    Some((1 + gt + 1, url))
}

fn parse_markdown_link(s: &str) -> Option<(usize, &str)> {
    let bytes = s.as_bytes();
    if bytes.first() != Some(&b'[') {
        return None;
    }
    let mut i = 1;
    let mut bracket_depth = 1usize;
    let mut label_end = None;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() && bytes[i + 1].is_ascii() {
            i += 2;
            continue;
        }
        if bytes[i] == b'[' {
            bracket_depth += 1;
        } else if bytes[i] == b']' {
            bracket_depth -= 1;
            if bracket_depth == 0 {
                label_end = Some(i);
                break;
            }
        }
        i += 1;
    }
    let label_end = label_end?;
    if bytes.get(label_end + 1) != Some(&b'(') {
        return None;
    }
    let url_start = label_end + 2;
    let after_paren = &s[url_start..];
    if !(after_paren.starts_with("http://") || after_paren.starts_with("https://")) {
        return None;
    }
    let mut j = url_start;
    let mut paren_depth = 1usize;
    while j < bytes.len() {
        if bytes[j].is_ascii_whitespace() {
            return None;
        }
        if bytes[j] == b'(' {
            paren_depth += 1;
        } else if bytes[j] == b')' {
            paren_depth -= 1;
            if paren_depth == 0 {
                let label = &s[1..label_end];
                if label.trim().is_empty() {
                    return None;
                }
                return Some((j + 1, label));
            }
        }
        j += 1;
    }
    None
}

fn find_closing_backticks(s: &str, start: usize, tick_len: usize) -> Option<(usize, usize)> {
    let bytes = s.as_bytes();
    let mut i = start;
    while i < bytes.len() {
        if bytes[i] == b'`' {
            let run_start = i;
            while i < bytes.len() && bytes[i] == b'`' {
                i += 1;
            }
            if i - run_start == tick_len {
                return Some((run_start, i));
            }
        } else {
            i += 1;
        }
    }
    None
}

fn find_matching_opener(
    tokens: &[InlineToken],
    open_stack: &[usize],
    kind: DelimKind,
    close_len: usize,
    close_open: bool,
    close_close: bool,
) -> Option<usize> {
    let star_allowed = |open_len: usize, open_open: bool, open_close: bool| -> bool {
        let either_both = (open_open && open_close) || (close_open && close_close);
        !(either_both
            && (open_len + close_len) % 3 == 0
            && (open_len % 3 != 0 || close_len % 3 != 0))
    };

    if kind == DelimKind::Star && close_len == 2 {
        if let Some(pos) = open_stack.iter().rposition(|&idx| {
            matches!(
                tokens[idx],
                InlineToken::Delim {
                    kind: DelimKind::Star,
                    len,
                    can_open,
                    can_close,
                    ..
                } if len >= 2 && star_allowed(len, can_open, can_close)
            )
        }) {
            return Some(pos);
        }
    }

    open_stack.iter().rposition(|&idx| match tokens[idx] {
        InlineToken::Delim {
            kind: k,
            len,
            can_open,
            can_close,
            ..
        } if k == kind && len > 0 => {
            kind != DelimKind::Star || star_allowed(len, can_open, can_close)
        }
        _ => false,
    })
}

fn match_inline_delims(tokens: &mut [InlineToken]) {
    let mut open_stack: Vec<usize> = Vec::new();

    for i in 0..tokens.len() {
        while let InlineToken::Delim {
            kind,
            len: close_len,
            can_open: close_open,
            can_close: close_close,
            ..
        } = tokens[i]
        {
            if !close_close || close_len == 0 {
                break;
            }
            let Some(stack_pos) = find_matching_opener(
                tokens,
                &open_stack,
                kind,
                close_len,
                close_open,
                close_close,
            ) else {
                break;
            };
            let open_idx = open_stack[stack_pos];
            // Abaikan opener di dalam rentang agar pasangan yang tidak tuntas tidak menyilang.
            open_stack.truncate(stack_pos + 1);

            let used = match tokens[open_idx] {
                InlineToken::Delim { len: open_len, .. } => open_len.min(close_len),
                InlineToken::Text(_) => unreachable!(),
            };
            if let InlineToken::Delim { len, raw, .. } = &mut tokens[open_idx] {
                *len -= used;
                raw.truncate(*len);
                if *len == 0 {
                    open_stack.pop();
                }
            }
            if let InlineToken::Delim { len, raw, .. } = &mut tokens[i] {
                *len -= used;
                raw.truncate(*len);
            }
        }

        if let InlineToken::Delim {
            len,
            can_open: true,
            ..
        } = tokens[i]
        {
            if len > 0 {
                open_stack.push(i);
            }
        }
    }
}

fn clean_discord_inline(line: &str) -> String {
    let bytes = line.as_bytes();
    let has_http_link = line.contains("](http://") || line.contains("](https://");
    let mut failed_tick_mask = 0u64;
    let mut tokens: Vec<InlineToken> = Vec::new();
    let mut i = 0;

    while i < bytes.len() {
        let b = bytes[i];

        if b == b'\\' {
            if bytes
                .get(i + 1)
                .is_some_and(|next| b"#*_~|`>[]".contains(next))
            {
                push_inline_char(&mut tokens, bytes[i + 1] as char);
                i += 2;
            } else {
                push_inline_char(&mut tokens, '\\');
                i += 1;
            }
            continue;
        }

        if b == b'`' {
            let start = i;
            while i < bytes.len() && bytes[i] == b'`' {
                i += 1;
            }
            let tick_len = i - start;
            let mask_bit = if tick_len <= 64 {
                1u64 << (tick_len - 1)
            } else {
                0
            };
            if (failed_tick_mask & mask_bit) == 0 {
                if let Some((close_start, close_end)) = find_closing_backticks(line, i, tick_len) {
                    let inner = &line[i..close_start];
                    let trimmed = if inner.len() >= 2
                        && inner.starts_with(' ')
                        && inner.ends_with(' ')
                        && inner.bytes().any(|c| c != b' ')
                    {
                        &inner[1..inner.len() - 1]
                    } else {
                        inner
                    };
                    push_inline_text(&mut tokens, trimmed);
                    i = close_end;
                    continue;
                }
                failed_tick_mask |= mask_bit;
            }
            push_inline_text(&mut tokens, &line[start..i]);
            continue;
        }

        if b == b'<' {
            if let Some((consumed, name)) = parse_discord_custom_emoji(&line[i..]) {
                push_inline_char(&mut tokens, ':');
                push_inline_text(&mut tokens, name);
                push_inline_char(&mut tokens, ':');
                i += consumed;
                continue;
            }
            if let Some((consumed, url)) = parse_discord_autolink(&line[i..]) {
                push_inline_text(&mut tokens, url);
                i += consumed;
                continue;
            }
            push_inline_char(&mut tokens, '<');
            i += 1;
            continue;
        }

        if b == b'[' && has_http_link {
            if let Some((consumed, label)) = parse_markdown_link(&line[i..]) {
                push_inline_text(&mut tokens, &clean_discord_inline(label));
                i += consumed;
                continue;
            }
            push_inline_char(&mut tokens, '[');
            i += 1;
            continue;
        }

        if matches!(b, b'*' | b'_' | b'~' | b'|') {
            let start = i;
            while i < bytes.len() && bytes[i] == b {
                i += 1;
            }
            let len = i - start;
            let delim = match (b, len) {
                (b'*', 1..=3) => Some(DelimKind::Star),
                (b'_', 2) => Some(DelimKind::Underline),
                (b'~', 2) => Some(DelimKind::Strike),
                (b'|', 2) => Some(DelimKind::Spoiler),
                _ => None,
            };
            if let Some(kind) = delim {
                let prev_char = line[..start].chars().next_back();
                let next_char = line[i..].chars().next();
                let intraword_single_star = kind == DelimKind::Star
                    && len == 1
                    && prev_char.is_some_and(char::is_alphanumeric)
                    && next_char.is_some_and(char::is_alphanumeric);
                let can_open =
                    !intraword_single_star && next_char.is_some_and(|c| !c.is_whitespace());
                let can_close =
                    !intraword_single_star && prev_char.is_some_and(|c| !c.is_whitespace());
                tokens.push(InlineToken::Delim {
                    kind,
                    len,
                    can_open,
                    can_close,
                    raw: line[start..i].to_string(),
                });
            } else {
                push_inline_text(&mut tokens, &line[start..i]);
            }
            continue;
        }

        let ch = line[i..].chars().next().expect("valid utf-8 boundary");
        push_inline_char(&mut tokens, ch);
        i += ch.len_utf8();
    }

    match_inline_delims(&mut tokens);

    let mut out = String::with_capacity(line.len());
    for token in tokens {
        match token {
            InlineToken::Text(s) => out.push_str(&s),
            InlineToken::Delim { raw, .. } => out.push_str(&raw),
        }
    }
    out
}

/// Nama aplikasi yang rapi dari `PrimaryId` dan `DisplayName` (bila tersedia).
pub fn friendly_app_name(primary_id: &str, display_name: &str) -> String {
    let display = clean_text(display_name);
    if !display.is_empty() {
        return display;
    }
    let lower = primary_id.to_ascii_lowercase();
    let known: &[(&str, &str)] = &[
        ("whatsapp", "WhatsApp"),
        ("discord", "Discord"),
        ("telegram", "Telegram"),
        ("antigravity", "Antigravity"),
        ("screensketch", "Snipping Tool"),
        ("youtubemusic", "YouTube Music"),
        ("youtube", "YouTube"),
        ("spotify", "Spotify"),
        ("msedge", "Edge"),
        ("chrome", "Chrome"),
        ("firefox", "Firefox"),
        ("brave", "Brave"),
        ("opera", "Opera"),
        ("slack", "Slack"),
        ("teams", "Teams"),
        ("steam", "Steam"),
        ("vscode", "VS Code"),
        ("visual studio code", "VS Code"),
        ("outlook", "Outlook"),
        ("communicationsapps", "Mail"),
        ("defender", "Windows Security"),
        ("nvidia", "NVIDIA"),
        ("acrobat", "Adobe Acrobat"),
        ("adobe", "Adobe"),
        ("yourphone", "Phone Link"),
        ("immersivecontrolpanel", "Windows"),
        ("windows.systemtoast", "Windows"),
        ("windows.system", "Windows"),
        ("windows.actioncenter", "Windows"),
        ("microsoft.windows.", "Windows"),
    ];
    if let Some((_, name)) = known.iter().find(|(k, _)| lower.contains(k)) {
        return (*name).to_string();
    }

    let trimmed = primary_id
        .split('!')
        .next()
        .unwrap_or(primary_id)
        .split('_')
        .next()
        .unwrap_or(primary_id);
    let candidate = trimmed
        .rsplit(['.', '\\', '/'])
        .find(|seg| {
            let s = seg.trim().to_ascii_lowercase();
            !s.is_empty() && !matches!(s.as_str(), "app" | "exe" | "com" | "desktop" | "squirrel")
        })
        .unwrap_or("Notifikasi");
    let mut chars = candidate.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => "Notifikasi".to_string(),
    }
}

/// Warna aksen badge notifikasi berdasarkan aplikasi pengirim.
pub fn accent_for_app(app_name: &str, primary_id: &str) -> u32 {
    let key = format!("{app_name} {primary_id}").to_ascii_lowercase();
    if key.contains("whatsapp") {
        0x25d366
    } else if key.contains("discord") {
        0x5865f2
    } else if key.contains("telegram") {
        0x26a5e4
    } else if key.contains("spotify") {
        0x1ed760
    } else if key.contains("youtube") {
        0xff5555
    } else if key.contains("slack") {
        0xe01e5a
    } else if key.contains("teams") {
        0x6264a7
    } else if key.contains("chrome")
        || key.contains("edge")
        || key.contains("brave")
        || key.contains("mail")
        || key.contains("outlook")
    {
        0x4ea1ff
    } else {
        DEFAULT_ACCENT
    }
}

/// Aplikasi chat/panggilan yang memutar suara notifikasinya sendiri lewat WASAPI
/// meskipun mengirim `<audio silent="true"/>` ke sistem toast Windows.
/// Dicocokkan per token / nama persis agar tidak salah cocok (mis. "online" ≠ "line").
fn app_plays_own_sound(primary_id: &str, app_name: &str) -> bool {
    const KNOWN_APPS: &[&str] = &[
        "discord",
        "whatsapp",
        "whatsappdesktop",
        "telegram",
        "telegramdesktop",
        "slack",
        "teams",
        "msteams",
        "microsoft teams",
        "signal",
        "line",
        "steam",
        "skype",
        "zoom",
    ];
    let norm_name = app_name.trim().to_ascii_lowercase();
    if KNOWN_APPS.contains(&norm_name.as_str()) {
        return true;
    }
    let lower_id = primary_id.to_ascii_lowercase();
    lower_id
        .split(['.', '_', '!', '\\', '/', '-', ' '])
        .any(|tok| KNOWN_APPS.contains(&tok))
}

/// Tentukan apakah notifikasi berasal dari aplikasi pesan/chat (WhatsApp, Discord, dll.).
pub fn is_chat_notification(primary_id: &str, app_name: &str) -> bool {
    const CHAT_APPS: &[&str] = &[
        "whatsapp",
        "whatsappdesktop",
        "discord",
        "telegram",
        "telegramdesktop",
        "slack",
        "teams",
        "msteams",
        "microsoft teams",
        "signal",
        "line",
        "messenger",
        "instagram",
    ];
    let norm = app_name.trim().to_ascii_lowercase();
    if CHAT_APPS.contains(&norm.as_str()) {
        return true;
    }
    let lower_id = primary_id.to_ascii_lowercase();
    lower_id
        .split(['.', '_', '!', '\\', '/', '-', ' '])
        .any(|tok| CHAT_APPS.contains(&tok))
}

/// Susun kalimat pengumuman suara untuk pesan chat masuk (selalu menyebut nama pengirim).
pub fn format_chat_announcement(
    app_name: &str,
    sender: &str,
    body: &str,
    en: bool,
) -> Option<String> {
    let sender = sender.trim();
    let body = body.trim();
    if sender.is_empty() && body.is_empty() {
        return None;
    }
    let clipped_body: String = if body.chars().count() > 200 {
        let head: String = body.chars().take(197).collect();
        format!("{head}...")
    } else {
        body.to_string()
    };
    let app = app_name.trim();
    if sender.is_empty() {
        return Some(if en {
            format!("New message on {app}: {clipped_body}")
        } else {
            format!("Pesan baru di {app}: {clipped_body}")
        });
    }
    if clipped_body.is_empty() {
        return Some(if en {
            format!("New message from {sender} on {app}.")
        } else {
            format!("Pesan baru dari {sender} di {app}.")
        });
    }
    Some(if en {
        format!("Message from {sender} on {app}: {clipped_body}")
    } else {
        format!("Pesan dari {sender} di {app}: {clipped_body}")
    })
}

/// Aplikasi yang mematikan suara in-app sendiri saat Focus Assist (`AlarmsOnly`) aktif.
fn app_mutes_in_focus_assist(primary_id: &str, app_name: &str) -> bool {
    const APPS: &[&str] = &["telegram", "telegramdesktop"];
    let norm_name = app_name.trim().to_ascii_lowercase();
    if APPS.contains(&norm_name.as_str()) {
        return true;
    }
    let lower_id = primary_id.to_ascii_lowercase();
    lower_id
        .split(['.', '_', '!', '\\', '/', '-', ' '])
        .any(|tok| APPS.contains(&tok))
}

/// Tentukan apakah Jarvis perlu memutar bunyi notifikasi lembut.
/// Hanya bernilai `true` untuk notifikasi yang tidak memiliki suara bawaan, atau ketika
/// suara bawaan aplikasi dibisukan semata-mata karena Jarvis mengaktifkan `AlarmsOnly`.
pub fn should_play_jarvis_sound(
    silent_in_xml: bool,
    handler_audio_disabled: bool,
    windows_sound_suppressed: bool,
    jarvis_induced_alarms_only: bool,
    primary_id: &str,
    app_name: &str,
) -> bool {
    if app_plays_own_sound(primary_id, app_name) {
        return jarvis_induced_alarms_only
            && !handler_audio_disabled
            && app_mutes_in_focus_assist(primary_id, app_name);
    }
    silent_in_xml || handler_audio_disabled || windows_sound_suppressed
}

#[cfg(windows)]
mod imp {
    use super::{
        accent_for_app, enqueue_chat_speech, format_chat_announcement, friendly_app_name,
        is_chat_notification, parse_toast_xml_for_app, should_play_jarvis_sound, QueueEvent,
        QueuedBanner,
    };
    use crate::overlay::NotificationBanner;
    use crate::settings::SettingsStore;
    use rusqlite::{
        backup::{Backup, StepResult},
        Connection, OpenFlags,
    };
    use serde::{Deserialize, Serialize};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    use tauri::{AppHandle, Manager};

    const NOTIFY_REG_SUBKEY: &str =
        "Software\\Microsoft\\Windows\\CurrentVersion\\Notifications\\Settings";
    const TOASTS_ENABLED_VALUE: &str = "NOC_GLOBAL_SETTING_TOASTS_ENABLED";
    const BACKUP_FILE: &str = "notify_banner_backup.json";
    /// Profil Jangan Ganggu (AlarmsOnly) di Windows 11: memblokir seluruh banner popup toast
    /// sambil tetap mencatat semua notifikasi ke `wpndatabase.db` untuk Dynamic Island Jarvis.
    const PROFILE_ALARMS_ONLY: &str = "Microsoft.QuietHoursProfile.AlarmsOnly";
    const PROFILE_PRIORITY_ONLY: &str = "Microsoft.QuietHoursProfile.PriorityOnly";

    fn profile_is_dnd(profile: &str) -> bool {
        profile.eq_ignore_ascii_case(PROFILE_ALARMS_ONLY)
            || profile.eq_ignore_ascii_case(PROFILE_PRIORITY_ONLY)
    }

    /// True bila `AlarmsOnly` saat ini masih aktif semata-mata karena Jarvis menekan banner
    /// (pengguna sebelumnya tidak sedang mengaktifkan Jangan Ganggu dan belum menggantinya).
    fn is_jarvis_induced_alarms_only() -> bool {
        let mut st = SUPPRESSION_STATE.lock().unwrap_or_else(|e| e.into_inner());
        let Some(prev) = st.original_profile.clone() else {
            return false;
        };
        match quiet_hours::get_profile() {
            Some(cur) if cur.eq_ignore_ascii_case(PROFILE_ALARMS_ONLY) => !profile_is_dnd(&prev),
            Some(_) => {
                st.original_profile = None;
                st.user_overrode_profile = true;
                if !remove_backup_file() {
                    let _ = write_backup_file(&prev, true);
                }
                false
            }
            None => false,
        }
    }

    static SUPPRESS_ACTIVE: AtomicBool = AtomicBool::new(false);

    #[derive(Debug, Default)]
    struct SuppressionState {
        shutting_down: bool,
        /// Profil QuietHours awal sebelum diubah Jarvis (`None` = belum diubah).
        original_profile: Option<String>,
        /// True bila pengguna mengganti profil Windows sendiri selama blokir banner aktif;
        /// cegah Jarvis mengambil alih lagi sampai opsi dimatikan lalu dinyalakan ulang.
        user_overrode_profile: bool,
        /// Sisa cadangan Registry versi lama yang belum berhasil dipulihkan.
        pending_legacy_reg: Option<Option<u32>>,
    }

    #[derive(Debug, Serialize, Deserialize)]
    struct BannerBackup {
        #[serde(default)]
        profile: Option<String>,
        /// Sisa cadangan Registry dari versi lama (`NOC_GLOBAL_SETTING_TOASTS_ENABLED`).
        #[serde(default)]
        value: Option<u32>,
        #[serde(default)]
        restored: bool,
    }

    static SUPPRESSION_STATE: Mutex<SuppressionState> = Mutex::new(SuppressionState {
        shutting_down: false,
        original_profile: None,
        user_overrode_profile: false,
        pending_legacy_reg: None,
    });

    struct RawToast {
        id: i64,
        primary_id: String,
        display_name: String,
        payload: String,
        handler_audio_enabled: bool,
    }

    pub fn watch(app: AppHandle, queue_tx: Sender<QueueEvent>, settings_rx: Receiver<()>) {
        // Pulihkan sisa penekanan banner dari sesi sebelumnya bila Jarvis sempat tertutup paksa.
        recover_stale_backup();

        // Pasang WinEventHook ringan di thread khusus untuk menyembunyikan popup toast
        // Windows secara instan saat penekanan banner aktif.
        let _ = std::thread::Builder::new()
            .name("jarvis-toast-suppress".into())
            .spawn(run_toast_window_hook);

        let mut last_id: i64 = 0;
        let mut was_enabled = false;
        let mut dir_handle = open_dir_watcher();

        loop {
            let s = app.state::<SettingsStore>().snapshot();
            let island_notif = s.island_enabled && s.island_notifications;
            let chat_read = s.jarvis_enabled && s.read_incoming_messages;
            let watch_needed = island_notif || chat_read;
            let suppress = island_notif && s.island_hide_windows_banner;

            set_windows_banner_suppression(suppress);
            // Cek kepemilikan profil QuietHours di setiap iterasi, tidak bergantung pada
            // keberhasilan membaca database notifikasi.
            let _ = is_jarvis_induced_alarms_only();
            if !island_notif {
                let _ = queue_tx.send(QueueEvent::ClearAll);
            }

            if !watch_needed {
                was_enabled = false;
                if has_pending_restore() {
                    match settings_rx.recv_timeout(Duration::from_secs(2)) {
                        Ok(()) | Err(RecvTimeoutError::Timeout) => {}
                        Err(RecvTimeoutError::Disconnected) => break,
                    }
                } else if settings_rx.recv().is_err() {
                    break;
                }
                while settings_rx.try_recv().is_ok() {}
                continue;
            }

            if !was_enabled {
                match read_max_toast_id() {
                    Ok(id) => {
                        last_id = id;
                        was_enabled = true;
                    }
                    Err(e) => {
                        log::debug!("notifikasi: menunggu wpndatabase siap ({e})");
                        let _ = settings_rx.recv_timeout(Duration::from_millis(1200));
                        continue;
                    }
                }
            }

            if dir_handle.is_none() {
                dir_handle = open_dir_watcher();
            }

            // Tunggu perubahan folder notifikasi Windows (bangun instan saat toast masuk)
            // dengan batas 1,2 detik agar tetap responsif jika perubahan pengaturan datang.
            wait_for_db_change(&mut dir_handle, 1200);
            let _ = settings_rx.try_recv();

            // Jeda singkat agar transaksi WAL SQLite selesai ditulis sebelum dibaca.
            std::thread::sleep(Duration::from_millis(60));

            let s = app.state::<SettingsStore>().snapshot();
            let island_notif = s.island_enabled && s.island_notifications;
            let chat_read = s.jarvis_enabled && s.read_incoming_messages;
            if !island_notif && !chat_read {
                continue;
            }

            if let Ok(toasts) = poll_new_toasts(&mut last_id) {
                let win_dnd = is_windows_dnd_active();
                // Cek ulang setelah menunggu database agar pilihan DND pengguna terbaru dihormati.
                let jarvis_induced_alarms_only = is_jarvis_induced_alarms_only();
                let jarvis_alarms_only = win_dnd && jarvis_induced_alarms_only;
                let en = s.language == "en";
                for raw in toasts {
                    let app_name = friendly_app_name(&raw.primary_id, &raw.display_name);
                    let Some(parsed) =
                        parse_toast_xml_for_app(&raw.payload, &raw.primary_id, &app_name)
                    else {
                        continue;
                    };
                    if let Some(speech) = (chat_read
                        && is_chat_notification(&raw.primary_id, &app_name))
                    .then(|| format_chat_announcement(&app_name, &parsed.title, &parsed.body, en))
                    .flatten()
                    {
                        enqueue_chat_speech(speech);
                    }
                    if !island_notif {
                        continue;
                    }
                    let accent = accent_for_app(&app_name, &raw.primary_id);
                    let play_sound = should_play_jarvis_sound(
                        parsed.silent_in_xml,
                        !raw.handler_audio_enabled,
                        win_dnd,
                        jarvis_alarms_only,
                        &raw.primary_id,
                        &app_name,
                    );
                    let icon = crate::app_icon::icon_for(&raw.primary_id);
                    let banner = NotificationBanner {
                        id: raw.id.max(0) as u64,
                        primary_id: raw.primary_id,
                        app: app_name,
                        title: parsed.title,
                        body: parsed.body,
                        accent,
                        icon,
                    };
                    let _ = queue_tx.send(QueueEvent::Push(QueuedBanner { banner, play_sound }));
                }
            }
        }

        shutdown();
        close_dir_watcher(dir_handle);
    }

    pub fn shutdown() {
        let mut st = SUPPRESSION_STATE.lock().unwrap_or_else(|e| e.into_inner());
        st.shutting_down = true;
        SUPPRESS_ACTIVE.store(false, Ordering::SeqCst);
        let _ = restore_locked(&mut st);
    }

    fn wpn_dir() -> Option<PathBuf> {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .map(|p| p.join("Microsoft").join("Windows").join("Notifications"))
    }

    fn backup_file_path() -> PathBuf {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join("id.gogojarvis.app")
            .join(BACKUP_FILE)
    }

    fn write_backup_file(profile: &str, restored: bool) -> bool {
        let path = backup_file_path();
        if path
            .parent()
            .is_some_and(|p| std::fs::create_dir_all(p).is_err())
        {
            return false;
        }
        let Ok(json) = serde_json::to_vec(&BannerBackup {
            profile: Some(profile.to_string()),
            value: None,
            restored,
        }) else {
            return false;
        };
        let tmp = path.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_err() {
            return false;
        }
        if std::fs::rename(&tmp, &path).is_err() {
            let _ = std::fs::remove_file(&tmp);
            return false;
        }
        true
    }

    fn read_backup_file() -> Option<BannerBackup> {
        let data = std::fs::read(backup_file_path()).ok()?;
        serde_json::from_slice::<BannerBackup>(&data).ok()
    }

    fn remove_backup_file() -> bool {
        match std::fs::remove_file(backup_file_path()) {
            Ok(()) => true,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
            Err(_) => false,
        }
    }

    fn has_pending_restore() -> bool {
        let st = SUPPRESSION_STATE.lock().unwrap_or_else(|e| e.into_inner());
        st.original_profile.is_some() || st.pending_legacy_reg.is_some()
    }

    fn try_restore_legacy_locked(st: &mut SuppressionState) -> bool {
        let Some(val) = st.pending_legacy_reg else {
            return true;
        };
        let ok = match val {
            Some(v) => write_reg_dword(NOTIFY_REG_SUBKEY, TOASTS_ENABLED_VALUE, v),
            None => delete_reg_value(NOTIFY_REG_SUBKEY, TOASTS_ENABLED_VALUE),
        };
        if ok {
            st.pending_legacy_reg = None;
            let _ = remove_backup_file();
            broadcast_setting_change();
            true
        } else {
            false
        }
    }

    fn recover_stale_backup() {
        let mut st = SUPPRESSION_STATE.lock().unwrap_or_else(|e| e.into_inner());
        let Some(b) = read_backup_file() else {
            return;
        };
        if b.restored {
            let _ = remove_backup_file();
            return;
        }
        match b.profile {
            Some(profile) => {
                if st.original_profile.is_none() {
                    st.original_profile = Some(profile);
                    let _ = restore_locked(&mut st);
                }
            }
            None => {
                // Pulihkan cadangan Registry dari versi lama (`NOC_GLOBAL_SETTING_TOASTS_ENABLED`).
                st.pending_legacy_reg = Some(b.value);
                let _ = try_restore_legacy_locked(&mut st);
            }
        }
    }

    fn with_wpn_conn<T>(f: impl Fn(&Connection) -> rusqlite::Result<T>) -> Result<T, String> {
        let dir = wpn_dir().ok_or("LOCALAPPDATA tidak ditemukan")?;
        let db = dir.join("wpndatabase.db");
        if !db.exists() {
            return Err("wpndatabase.db belum tersedia".into());
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(&db, flags).map_err(|e| e.to_string())?;
        let _ = conn.busy_timeout(Duration::from_millis(250));
        match f(&conn) {
            Ok(res) => Ok(res),
            Err(first_err) => {
                // Fallback konsisten di memori via SQLite Backup API berbatas waktu.
                let mut mem = Connection::open_in_memory().map_err(|e| e.to_string())?;
                {
                    let deadline = Instant::now() + Duration::from_millis(500);
                    let backup = Backup::new(&conn, &mut mem).map_err(|_| first_err.to_string())?;
                    loop {
                        match backup.step(64).map_err(|e| e.to_string())? {
                            StepResult::Done => break,
                            StepResult::More => {}
                            StepResult::Busy | StepResult::Locked => {
                                if Instant::now() >= deadline {
                                    return Err("batas waktu snapshot notifikasi habis".into());
                                }
                                std::thread::sleep(Duration::from_millis(10));
                            }
                            _ => {
                                if Instant::now() >= deadline {
                                    return Err("batas waktu snapshot notifikasi habis".into());
                                }
                            }
                        }
                        if Instant::now() >= deadline {
                            return Err("batas waktu snapshot notifikasi habis".into());
                        }
                    }
                }
                f(&mem).map_err(|e| e.to_string())
            }
        }
    }

    fn read_max_toast_id() -> Result<i64, String> {
        with_wpn_conn(|conn| {
            conn.query_row(
                "SELECT COALESCE(MAX(Id), 0) FROM Notification WHERE Type = 'toast'",
                [],
                |row| row.get(0),
            )
        })
    }

    fn poll_new_toasts(last_id: &mut i64) -> Result<Vec<RawToast>, String> {
        let prev = *last_id;
        let (next_id, items) = with_wpn_conn(|conn| {
            // Jalankan cek reset dan pembacaan baris dalam satu transaksi baca konsisten.
            conn.execute_batch("BEGIN DEFERRED")?;
            let result = (|| -> rusqlite::Result<(i64, Vec<RawToast>)> {
                let current_max: i64 = conn.query_row(
                    "SELECT COALESCE(MAX(Id), 0) FROM Notification WHERE Type = 'toast'",
                    [],
                    |row| row.get(0),
                )?;
                if current_max < prev {
                    // Database baru dibuat ulang oleh Windows: sinkronkan tanpa memutar ulang lama.
                    return Ok((current_max, Vec::new()));
                }
                if current_max == prev {
                    return Ok((prev, Vec::new()));
                }
                let mut stmt = conn.prepare(
                    "SELECT n.Id,
                            COALESCE(h.PrimaryId, ''),
                            COALESCE(a.AssetValue, ''),
                            COALESCE(CAST(n.Payload AS TEXT), ''),
                            COALESCE(s.Value, 1)
                     FROM Notification n
                     LEFT JOIN NotificationHandler h ON n.HandlerId = h.RecordId
                     LEFT JOIN HandlerAssets a
                            ON a.HandlerId = h.RecordId AND a.AssetKey = 'DisplayName'
                     LEFT JOIN HandlerSettings s
                            ON s.HandlerId = h.RecordId AND s.SettingKey = 's:audio'
                     WHERE n.Type = 'toast' AND n.Id > ?1
                     ORDER BY n.Id ASC
                     LIMIT 16",
                )?;
                let rows = stmt
                    .query_map([prev], |row| {
                        let audio_val: i64 = row.get(4)?;
                        Ok(RawToast {
                            id: row.get(0)?,
                            primary_id: row.get(1)?,
                            display_name: row.get(2)?,
                            payload: row.get(3)?,
                            handler_audio_enabled: audio_val != 0,
                        })
                    })?
                    .filter_map(Result::ok)
                    .collect::<Vec<_>>();
                // Majukan hanya sampai ID baris terakhir yang benar-benar dikembalikan,
                // agar baris melebihi LIMIT 16 tetap terbaca pada siklus berikutnya.
                let next = rows.last().map_or(prev, |r| r.id);
                Ok((next, rows))
            })();
            let _ = conn.execute_batch("COMMIT");
            result
        })?;
        *last_id = next_id;
        Ok(items)
    }

    struct DirWatchHandle(windows_sys::Win32::Foundation::HANDLE);
    // SAFETY: handle notifikasi direktori hanya dipakai oleh satu thread pemantau.
    unsafe impl Send for DirWatchHandle {}

    fn open_dir_watcher() -> Option<DirWatchHandle> {
        use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
        use windows_sys::Win32::Storage::FileSystem::{
            FindFirstChangeNotificationW, FILE_NOTIFY_CHANGE_FILE_NAME,
            FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
        };
        let dir = wpn_dir()?;
        let wide: Vec<u16> = dir
            .to_string_lossy()
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let mask =
            FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_FILE_NAME;
        // SAFETY: `wide` berakhiran nol dan hanya membaca perubahan folder lokal.
        let handle = unsafe { FindFirstChangeNotificationW(wide.as_ptr(), 0, mask) };
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            None
        } else {
            Some(DirWatchHandle(handle))
        }
    }

    fn wait_for_db_change(handle: &mut Option<DirWatchHandle>, timeout_ms: u32) {
        use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
        use windows_sys::Win32::Storage::FileSystem::FindNextChangeNotification;
        use windows_sys::Win32::System::Threading::WaitForSingleObject;

        let Some(h) = handle.as_ref() else {
            std::thread::sleep(Duration::from_millis(u64::from(timeout_ms)));
            return;
        };
        // SAFETY: `h.0` adalah handle valid dari `FindFirstChangeNotificationW`.
        let res = unsafe { WaitForSingleObject(h.0, timeout_ms) };
        if res == WAIT_OBJECT_0 {
            // SAFETY: minta event perubahan berikutnya pada handle yang sama.
            let ok = unsafe { FindNextChangeNotification(h.0) };
            if ok == 0 {
                close_dir_watcher(handle.take());
            }
        }
    }

    fn close_dir_watcher(handle: Option<DirWatchHandle>) {
        use windows_sys::Win32::Storage::FileSystem::FindCloseChangeNotification;
        if let Some(h) = handle {
            // SAFETY: menutup handle milik pemantau ini.
            unsafe {
                let _ = FindCloseChangeNotification(h.0);
            }
        }
    }

    /// Baca status Do Not Disturb / Focus Assist aktif di Windows 10/11 lewat WNF.
    fn is_windows_dnd_active() -> bool {
        use std::ffi::c_void;
        use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};

        #[repr(C)]
        struct WnfStateName {
            data: [u32; 2],
        }
        type NtQueryWnfStateDataFn = unsafe extern "system" fn(
            *const WnfStateName,
            *const c_void,
            *const c_void,
            *mut u32,
            *mut c_void,
            *mut u32,
        ) -> i32;

        let ntdll_name: Vec<u16> = "ntdll.dll\0".encode_utf16().collect();
        // SAFETY: memanggil fungsi query baca-saja dari `ntdll.dll` sistem.
        unsafe {
            let ntdll = GetModuleHandleW(ntdll_name.as_ptr());
            if ntdll.is_null() {
                return false;
            }
            let Some(proc) = GetProcAddress(ntdll, c"NtQueryWnfStateData".as_ptr().cast()) else {
                return false;
            };
            let query: NtQueryWnfStateDataFn = std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                NtQueryWnfStateDataFn,
            >(proc);
            // WNF_SHEL_QUIETHOURS_ACTIVE_PROFILE_CHANGED
            let state = WnfStateName {
                data: [0xA3BF_1C75, 0x0D83_063E],
            };
            let mut stamp: u32 = 0;
            let mut value: u32 = 0;
            let mut size: u32 = std::mem::size_of::<u32>() as u32;
            let status = query(
                &state,
                std::ptr::null(),
                std::ptr::null(),
                &mut stamp,
                (&mut value as *mut u32).cast(),
                &mut size,
            );
            status >= 0 && value != 0
        }
    }

    /// Antarmuka COM `IQuietHoursSettings` di Windows 11 (`QuietHours.dll`, `WpnUserService`).
    /// Mengatur profil Jangan Ganggu (`AlarmsOnly`) sehingga banner popup Windows 100% diblokir
    /// namun seluruh notifikasi tetap masuk ke `wpndatabase.db` untuk Dynamic Island Jarvis.
    mod quiet_hours {
        use std::ffi::c_void;
        use windows::core::{IUnknown, Interface, GUID, HRESULT};
        use windows::Win32::System::Com::{
            CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_LOCAL_SERVER,
            COINIT_MULTITHREADED,
        };

        const CLSID_QUIET_HOURS_SETTINGS: GUID =
            GUID::from_u128(0xf533_21fa_34f8_4b7f_b9a3_3618_77cb_94cf);
        const IID_IQUIET_HOURS_SETTINGS: GUID =
            GUID::from_u128(0x6bff_4732_81ec_4ffb_ae67_b6c1_bc29_631f);

        #[repr(C)]
        struct Vtbl {
            query_interface:
                unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
            add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
            release: unsafe extern "system" fn(*mut c_void) -> u32,
            get_user_selected_profile:
                unsafe extern "system" fn(*mut c_void, *mut *mut u16) -> HRESULT,
            put_user_selected_profile:
                unsafe extern "system" fn(*mut c_void, *const u16) -> HRESULT,
        }

        struct Handle(*mut c_void);

        impl Drop for Handle {
            fn drop(&mut self) {
                if !self.0.is_null() {
                    // SAFETY: `self.0` adalah pointer COM valid dari `IUnknown::query`.
                    unsafe {
                        let vtbl = *(self.0 as *const *const Vtbl);
                        ((*vtbl).release)(self.0);
                    }
                }
            }
        }

        fn open() -> Option<Handle> {
            // SAFETY: memanggil COM `CLSID_QuietHoursSettings` pada layanan sesi pengguna.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let unk: IUnknown =
                    CoCreateInstance(&CLSID_QUIET_HOURS_SETTINGS, None, CLSCTX_LOCAL_SERVER)
                        .ok()?;
                let mut raw: *mut c_void = std::ptr::null_mut();
                let hr = unk.query(&IID_IQUIET_HOURS_SETTINGS, &mut raw);
                if hr.is_err() || raw.is_null() {
                    return None;
                }
                Some(Handle(raw))
            }
        }

        pub fn get_profile() -> Option<String> {
            let h = open()?;
            let mut ptr: *mut u16 = std::ptr::null_mut();
            // SAFETY: memanggil `get_user_selected_profile` sesuai vtable COM.
            unsafe {
                let vtbl = *(h.0 as *const *const Vtbl);
                let hr = ((*vtbl).get_user_selected_profile)(h.0, &mut ptr);
                if hr.is_err() || ptr.is_null() {
                    return None;
                }
                let mut len = 0usize;
                while len < 512 && *ptr.add(len) != 0 {
                    len += 1;
                }
                let text = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
                CoTaskMemFree(Some(ptr.cast()));
                Some(text)
            }
        }

        pub fn set_profile(profile: &str) -> bool {
            let Some(h) = open() else {
                return false;
            };
            let wide: Vec<u16> = profile.encode_utf16().chain(std::iter::once(0)).collect();
            // SAFETY: `wide` berakhiran nol dan hidup sampai panggilan COM selesai.
            unsafe {
                let vtbl = *(h.0 as *const *const Vtbl);
                ((*vtbl).put_user_selected_profile)(h.0, wide.as_ptr()).is_ok()
            }
        }
    }

    fn set_windows_banner_suppression(enable: bool) {
        let mut st = SUPPRESSION_STATE.lock().unwrap_or_else(|e| e.into_inner());
        if !try_restore_legacy_locked(&mut st) {
            // Jangan timpa file cadangan Registry lama sebelum berhasil dipulihkan.
            return;
        }
        if enable {
            if st.shutting_down {
                return;
            }
            SUPPRESS_ACTIVE.store(true, Ordering::SeqCst);
            if st.original_profile.is_some() || st.user_overrode_profile {
                return;
            }
            let Some(prev) = quiet_hours::get_profile() else {
                log::warn!(
                    "notifikasi: IQuietHoursSettings tidak tersedia; blokir banner hanya lewat hook jendela"
                );
                return;
            };
            if prev.eq_ignore_ascii_case(PROFILE_ALARMS_ONLY) {
                // Pengguna sudah mengaktifkan mode AlarmsOnly sendiri; jangan ubah saat keluar.
                return;
            }
            if write_backup_file(&prev, false) && quiet_hours::set_profile(PROFILE_ALARMS_ONLY) {
                st.original_profile = Some(prev.clone());
                log::info!(
                    "notifikasi: banner bawaan Windows diblokir via QuietHours AlarmsOnly (profil awal: {prev})"
                );
            } else if !remove_backup_file() {
                let _ = write_backup_file(&prev, true);
            }
        } else {
            SUPPRESS_ACTIVE.store(false, Ordering::SeqCst);
            st.user_overrode_profile = false;
            let _ = restore_locked(&mut st);
        }
    }

    fn restore_locked(st: &mut SuppressionState) -> bool {
        let _ = try_restore_legacy_locked(st);
        let Some(prev) = st.original_profile.clone() else {
            return false;
        };
        match quiet_hours::get_profile() {
            Some(cur) if !cur.eq_ignore_ascii_case(PROFILE_ALARMS_ONLY) => {
                st.original_profile = None;
                if !remove_backup_file() {
                    let _ = write_backup_file(&prev, true);
                }
                log::info!(
                    "notifikasi: profil QuietHours sudah diubah pengguna ({cur}); tidak ditimpa"
                );
                return true;
            }
            Some(_) => {}
            None => {
                // Profil saat ini tidak terbaca: jangan menimpa pilihan pengguna, simpan
                // cadangan dan coba lagi nanti.
                log::warn!("notifikasi: profil QuietHours tidak terbaca; pemulihan dicoba ulang");
                return false;
            }
        }
        if quiet_hours::set_profile(&prev) {
            st.original_profile = None;
            if !remove_backup_file() {
                let _ = write_backup_file(&prev, true);
            }
            log::info!("notifikasi: profil banner bawaan Windows dikembalikan ({prev})");
            true
        } else {
            log::warn!(
                "notifikasi: gagal mengembalikan profil QuietHours ({prev}); akan dicoba ulang"
            );
            false
        }
    }

    fn write_reg_dword(subkey: &str, name: &str, value: u32) -> bool {
        use windows_sys::Win32::System::Registry::{
            RegCloseKey, RegCreateKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE,
            REG_DWORD, REG_OPTION_NON_VOLATILE,
        };
        let sub: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
        let val: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        let mut key: HKEY = std::ptr::null_mut();
        // SAFETY: membuka/membuat kunci HKCU milik pengguna aktif.
        let rc = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                sub.as_ptr(),
                0,
                std::ptr::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                std::ptr::null(),
                &mut key,
                std::ptr::null_mut(),
            )
        };
        if rc != 0 {
            return false;
        }
        let bytes = value.to_le_bytes();
        // SAFETY: `key` valid dan `bytes` berukuran 4 byte (`REG_DWORD`).
        let ok = unsafe {
            RegSetValueExW(
                key,
                val.as_ptr(),
                0,
                REG_DWORD,
                bytes.as_ptr(),
                bytes.len() as u32,
            ) == 0
        };
        // SAFETY: menutup handle kunci yang dibuka di atas.
        unsafe {
            let _ = RegCloseKey(key);
        }
        ok
    }

    fn delete_reg_value(subkey: &str, name: &str) -> bool {
        use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
        use windows_sys::Win32::System::Registry::{
            RegCloseKey, RegDeleteValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE,
        };
        let sub: Vec<u16> = subkey.encode_utf16().chain(std::iter::once(0)).collect();
        let val: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        let mut key: HKEY = std::ptr::null_mut();
        // SAFETY: membuka kunci HKCU pengguna aktif.
        let rc =
            unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, sub.as_ptr(), 0, KEY_SET_VALUE, &mut key) };
        if rc == ERROR_FILE_NOT_FOUND {
            return true;
        }
        if rc != ERROR_SUCCESS {
            return false;
        }
        // SAFETY: menghapus nilai yang sebelumnya dibuat oleh Jarvis.
        let del_rc = unsafe { RegDeleteValueW(key, val.as_ptr()) };
        // SAFETY: menutup handle kunci yang dibuka di atas.
        unsafe {
            let _ = RegCloseKey(key);
        }
        del_rc == ERROR_SUCCESS || del_rc == ERROR_FILE_NOT_FOUND
    }

    fn broadcast_setting_change() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
        };
        let topic: Vec<u16> = "Windows.Notifications\0".encode_utf16().collect();
        let mut result: usize = 0;
        // SAFETY: `topic` berakhiran nol dan batas tunggu 500 ms mencegah pemblokiran.
        let ok = unsafe {
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                0,
                topic.as_ptr() as _,
                SMTO_ABORTIFHUNG,
                500,
                &mut result,
            )
        };
        if ok == 0 {
            log::debug!("notifikasi: broadcast WM_SETTINGCHANGE melewati batas waktu");
        }
    }

    /// Hook event jendela untuk langsung menyembunyikan jendela toast banner Windows
    /// (`Windows.UI.Core.CoreWindow` berjudul "New notification" / "Notifikasi baru")
    /// begitu muncul, tanpa menyentuh Notification Center atau Start Menu.
    fn run_toast_window_hook() {
        use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent};
        use windows::Win32::UI::WindowsAndMessaging::{
            DispatchMessageW, GetMessageW, TranslateMessage, EVENT_OBJECT_CREATE,
            EVENT_OBJECT_SHOW, MSG, WINEVENT_OUTOFCONTEXT,
        };
        // SAFETY: memasang WinEventHook out-of-context di thread pesan khusus.
        unsafe {
            let hooks = [EVENT_OBJECT_CREATE, EVENT_OBJECT_SHOW].map(|ev| {
                SetWinEventHook(
                    ev,
                    ev,
                    None,
                    Some(on_toast_window_event),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                )
            });
            if hooks.iter().all(|h| h.is_invalid()) {
                return;
            }
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            for hook in hooks.into_iter().filter(|h| !h.is_invalid()) {
                let _ = UnhookWinEvent(hook);
            }
        }
    }

    unsafe extern "system" fn on_toast_window_event(
        _hook: windows::Win32::UI::Accessibility::HWINEVENTHOOK,
        _event: u32,
        hwnd: windows::Win32::Foundation::HWND,
        object: i32,
        child: i32,
        _thread: u32,
        _time: u32,
    ) {
        use windows::Win32::UI::WindowsAndMessaging::{
            GetClassNameW, GetWindowTextW, GetWindowThreadProcessId, ShowWindow, OBJID_WINDOW,
            SW_HIDE,
        };
        if !SUPPRESS_ACTIVE.load(Ordering::Relaxed)
            || object != OBJID_WINDOW.0
            || child != 0
            || hwnd.is_invalid()
        {
            return;
        }
        let mut cls = [0u16; 64];
        let mut title = [0u16; 128];
        // SAFETY: membaca kelas dan judul jendela yang baru muncul.
        let (cls_len, title_len) = unsafe {
            (
                GetClassNameW(hwnd, &mut cls),
                GetWindowTextW(hwnd, &mut title),
            )
        };
        if cls_len <= 0 || title_len <= 0 {
            return;
        }
        let cls_str = String::from_utf16_lossy(&cls[..cls_len as usize]);
        if cls_str != "Windows.UI.Core.CoreWindow" {
            return;
        }
        let title_str = String::from_utf16_lossy(&title[..title_len as usize]);
        let lower_title = title_str.trim().to_ascii_lowercase();
        let is_toast_title = matches!(
            lower_title.as_str(),
            "new notification" | "notifikasi baru" | "pemberitahuan baru"
        );
        if !is_toast_title {
            return;
        }
        let mut pid: u32 = 0;
        // SAFETY: membaca PID pemilik jendela.
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
        }
        if is_shell_notification_process(pid) {
            // SAFETY: menyembunyikan jendela toast banner saja (bukan Action Center).
            unsafe {
                let _ = ShowWindow(hwnd, SW_HIDE);
            }
        }
    }

    fn is_shell_notification_process(pid: u32) -> bool {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        if pid == 0 {
            return false;
        }
        // SAFETY: hanya membaca nama proses dengan hak baca terbatas.
        unsafe {
            let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if handle.is_null() {
                return false;
            }
            let mut buf = [0u16; 512];
            let mut len = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut len) != 0;
            let _ = CloseHandle(handle);
            if !ok {
                return false;
            }
            let path = String::from_utf16_lossy(&buf[..len as usize]).to_ascii_lowercase();
            path.ends_with("\\shellexperiencehost.exe") || path.ends_with("\\shellhost.exe")
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::QueueEvent;
    use std::sync::mpsc::{Receiver, Sender};
    use tauri::AppHandle;

    pub fn watch(_app: AppHandle, _queue_tx: Sender<QueueEvent>, settings_rx: Receiver<()>) {
        while settings_rx.recv().is_ok() {}
    }

    pub fn shutdown() {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_silent_electron_toast_and_dedups_app_name() {
        let xml = r#"<toast>
            <visual>
                <binding template="ToastGeneric">
                    <text>Antigravity</text>
                    <text>Agent finished: Jarvis</text>
                </binding>
            </visual>
            <audio silent="true"/>
        </toast>"#;
        let parsed = parse_toast_xml(xml, "Antigravity").unwrap();
        assert_eq!(parsed.title, "Agent finished: Jarvis");
        assert_eq!(parsed.body, "");
        assert!(parsed.silent_in_xml);
    }

    #[test]
    fn parses_discord_toast_stripping_bidi_and_entities() {
        let xml = "<toast><visual><binding template=\"ToastGeneric\">\
            <text>\u{2068}FC Barcelona\u{2069} (&amp; News)</text>\
            <text id=\"2\">\u{2068}@Culer\u{2069}\r\n\r\nMatchday &lt;tonight&gt;</text>\
            </binding></visual><audio silent=\"true\"/></toast>";
        let parsed = parse_toast_xml(xml, "Discord").unwrap();
        assert_eq!(parsed.title, "FC Barcelona (& News)");
        assert_eq!(parsed.body, "@Culer Matchday <tonight>");
        assert!(parsed.silent_in_xml);
    }

    #[test]
    fn parses_standard_windows_toast_without_silent_audio() {
        let xml = "<toast><visual><binding template=\"ToastGeneric\">\
            <text id=\"205\">Screenshot copied to clipboard</text>\
            <text id=\"206\">Saved to screenshots folder</text>\
            </binding></visual></toast>";
        let parsed = parse_toast_xml(xml, "Snipping Tool").unwrap();
        assert_eq!(parsed.title, "Screenshot copied to clipboard");
        assert_eq!(parsed.body, "Saved to screenshots folder");
        assert!(!parsed.silent_in_xml);
    }

    #[test]
    fn ignores_commented_or_non_matching_silent_audio_attributes() {
        let commented = "<toast><!-- <audio silent=\"true\"/> -->\
            <visual><binding template=\"ToastGeneric\"><text>Hello</text></binding></visual>\
            </toast>";
        assert!(!parse_toast_xml(commented, "App").unwrap().silent_in_xml);

        let wrong_attr = "<toast><visual><binding template=\"ToastGeneric\">\
            <text>Hello</text></binding></visual><audio nonsilent=\"true\"/></toast>";
        assert!(!parse_toast_xml(wrong_attr, "App").unwrap().silent_in_xml);

        let real_attr = "<toast><visual><binding template=\"ToastGeneric\">\
            <text>Hello</text></binding></visual>\
            <audio src=\"ms-winsoundevent:Notification.Default\" silent = 'true' /></toast>";
        assert!(parse_toast_xml(real_attr, "App").unwrap().silent_in_xml);

        let cdata = "<toast><visual><binding template=\"ToastGeneric\">\
            <text><![CDATA[A & B <tag> <!-- keep -->]]></text>\
            <text>A &amp;amp; B</text>\
            </binding></visual></toast>";
        let parsed = parse_toast_xml(cdata, "App").unwrap();
        assert_eq!(parsed.title, "A & B <tag> <!-- keep -->");
        assert_eq!(parsed.body, "A &amp; B");
    }

    #[test]
    fn sound_policy_plays_only_for_notifications_without_builtin_sound() {
        // Antigravity: silent in XML, tidak punya suara bawaan -> Jarvis bunyi.
        assert!(should_play_jarvis_sound(
            true,
            false,
            false,
            false,
            "electron.app.Antigravity",
            "Antigravity"
        ));
        // Discord & WhatsApp: punya suara in-app sendiri -> jangan ganda.
        assert!(!should_play_jarvis_sound(
            true,
            false,
            true,
            true,
            "com.squirrel.Discord.Discord",
            "Discord"
        ));
        assert!(!should_play_jarvis_sound(
            true,
            false,
            true,
            true,
            "5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App",
            "WhatsApp"
        ));
        // Telegram mematikan suara sendiri saat Focus Assist aktif:
        // - bila Jarvis yang mengaktifkan AlarmsOnly -> Jarvis bunyi pengganti;
        // - bila pengguna mengaktifkan DND sendiri -> tetap hening;
        // - bila DND mati -> Telegram memutar suara sendiri.
        assert!(should_play_jarvis_sound(
            true,
            false,
            true,
            true,
            "Telegram.TelegramDesktop",
            "Telegram"
        ));
        assert!(!should_play_jarvis_sound(
            true,
            false,
            true,
            false,
            "Telegram.TelegramDesktop",
            "Telegram"
        ));
        assert!(!should_play_jarvis_sound(
            true,
            false,
            false,
            false,
            "Telegram.TelegramDesktop",
            "Telegram"
        ));
        assert!(!should_play_jarvis_sound(
            true,
            true,
            true,
            true,
            "Telegram.TelegramDesktop",
            "Telegram"
        ));
        // Substring seperti "online" atau "steamer" tidak boleh dianggap "line"/"steam".
        assert!(should_play_jarvis_sound(
            true,
            false,
            false,
            false,
            "com.example.OnlineSync",
            "OnlineSync"
        ));
        assert!(should_play_jarvis_sound(
            true,
            false,
            false,
            false,
            "com.example.SteamerApp",
            "Steamer"
        ));
        // Toast Windows biasa saat DND mati: sudah ada suara bawaan Windows -> jangan ganda.
        assert!(!should_play_jarvis_sound(
            false,
            false,
            false,
            false,
            "Microsoft.ScreenSketch_8wekyb3d8bbwe!App",
            "Snipping Tool"
        ));
        // Toast Windows biasa saat DND aktif (suara Windows dibisukan) -> Jarvis bunyi.
        assert!(should_play_jarvis_sound(
            false,
            false,
            true,
            true,
            "Microsoft.ScreenSketch_8wekyb3d8bbwe!App",
            "Snipping Tool"
        ));
    }

    #[test]
    fn friendly_app_names_cover_common_windows_ids() {
        assert_eq!(
            friendly_app_name("5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App", ""),
            "WhatsApp"
        );
        assert_eq!(
            friendly_app_name("com.squirrel.Discord.Discord", ""),
            "Discord"
        );
        assert_eq!(
            friendly_app_name("electron.app.Antigravity", ""),
            "Antigravity"
        );
        assert_eq!(
            friendly_app_name("Windows.SystemToast.CameraTroubleshooter", ""),
            "Windows"
        );
        assert_eq!(
            friendly_app_name("Microsoft.Windows.InputSwitchToastHandler", ""),
            "Windows"
        );
        assert_eq!(
            friendly_app_name("Windows.ActionCenter.QuietHours", ""),
            "Windows"
        );
        assert_eq!(friendly_app_name("Some.Custom.AppId", "My App"), "My App");
    }

    #[test]
    fn formats_incoming_chat_announcements_with_sender() {
        assert!(is_chat_notification(
            "5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App",
            "WhatsApp"
        ));
        assert!(is_chat_notification(
            "com.squirrel.Discord.Discord",
            "Discord"
        ));
        assert!(!is_chat_notification(
            "electron.app.Antigravity",
            "Antigravity"
        ));

        assert_eq!(
            format_chat_announcement("WhatsApp", "Budi", "Bentar lagi sampai", false),
            Some("Pesan dari Budi di WhatsApp: Bentar lagi sampai".into())
        );
        assert_eq!(
            format_chat_announcement("Discord", "Alex", "Ready for raid?", true),
            Some("Message from Alex on Discord: Ready for raid?".into())
        );
        assert_eq!(
            format_chat_announcement("WhatsApp", "Mama", "", false),
            Some("Pesan baru dari Mama di WhatsApp.".into())
        );
    }

    #[test]
    fn cleans_discord_block_and_inline_markdown_while_preserving_literals() {
        let xml = "<toast><visual><binding template=\"ToastGeneric\">\
            <text>\u{2068}Alex (#announcements, Guild)\u{2069}</text>\
            <text id=\"2\">\u{2068}# Release Update\u{2069}\r\n\
            ## Details\r\n\
            ### Highlights\r\n\
            \u{2068}-# minor patch\u{2069}\r\n\
            &gt; single quote\r\n\
            &gt;&gt;&gt; multi quote\r\n\
            ***bold italic*** **bold *inner*** *4 * 5* __under__ ~~strike~~ ||~~combo~~|| `foo_bar` ```inline```\r\n\
            ```rust\r\n\
            let x = 2 * 3;\r\n\
            // # kept inside code\r\n\
            ```\r\n\
            Check <:pepega:123456789012345678> <a:party:987654321> [docs](https://example.com/a_(b)) &lt;https://discord.com&gt;\r\n\
            Keep #general (#announcements) #1 C# foo_bar 2*3 + 4*5 2 * 3 **2*3** a || b &lt;tonight&gt;\r\n\
            Escaped \\#tag \\*star\\* \\_u\\_ \\~t\\~ \\|p\\| \\`c\\` \\&gt;q \\[b\\]</text>\
            </binding></visual><audio silent=\"true\"/></toast>";
        let parsed = parse_toast_xml(xml, "Discord").unwrap();
        assert_eq!(parsed.title, "Alex (#announcements, Guild)");
        assert_eq!(
            parsed.body,
            concat!(
                "Release Update Details Highlights minor patch single quote multi quote ",
                "bold italic bold inner 4 * 5 under strike combo foo_bar inline ",
                "let x = 2 * 3; // # kept inside code ",
                "Check :pepega: :party: docs https://discord.com ",
                "Keep #general (#announcements) #1 C# foo_bar 2*3 + 4*5 2 * 3 2*3 a || b <tonight> ",
                "Escaped #tag *star* _u_ ~t~ |p| `c` >q [b]"
            )
        );
        let short_xml = "<toast><visual><binding template=\"ToastGeneric\">\
            <text>\u{2068}Alex (#raid)\u{2069}</text>\
            <text>\u{2068}# Raid\r\n&gt; **Ready** &lt;:hype:123&gt; [guide](https://example.com)</text>\
            </binding></visual></toast>";
        let short_parsed = parse_toast_xml(short_xml, "Discord").unwrap();
        assert_eq!(
            format_chat_announcement("Discord", &short_parsed.title, &short_parsed.body, true),
            Some("Message from Alex (#raid) on Discord: Raid Ready :hype: guide".into())
        );
    }

    #[test]
    fn discord_markdown_cleaner_handles_primary_id_and_skips_non_discord_apps() {
        let md_xml = "<toast><visual><binding template=\"ToastGeneric\">\
            <text>**Build** failed</text>\
            <text># Summary\r\n&gt; Fix `foo_bar` in [PR #12](https://github.com/org/repo/pull/12) &lt;:ok:123&gt;</text>\
            </binding></visual></toast>";

        // Non-Discord apps (GitHub, VS Code, Terminal) tidak boleh diubah formatnya.
        for app in ["GitHub", "VS Code", "Windows Terminal"] {
            let parsed = parse_toast_xml(md_xml, app).unwrap();
            assert_eq!(parsed.title, "**Build** failed");
            assert_eq!(
                parsed.body,
                "# Summary > Fix `foo_bar` in [PR #12](https://github.com/org/repo/pull/12) <:ok:123>"
            );
        }

        // Discord tetap terdeteksi lewat primary_id meskipun display_name berbeda.
        let discord_by_id =
            parse_toast_xml_for_app(md_xml, "com.squirrel.Discord.Discord", "Guild Chat").unwrap();
        assert_eq!(discord_by_id.title, "Build failed");
        assert_eq!(discord_by_id.body, "Summary Fix foo_bar in PR #12 :ok:");
    }
}
