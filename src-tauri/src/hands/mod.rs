//! "Tangan" Jarvis: memahami perintah lalu menjalankannya di Windows.
//!
//! Urutan: tabel perintah pengguna → perintah bawaan (buka, cari, volume, layar, …)
//! → lanjutan perintah terakhir ("lagi dong") → tebakan model lokal (`guess.rs`).
//! Yang masih tidak dikenali dijawab AI.

pub mod calc;
pub mod chat_ui;
pub mod close;
mod followup;
mod guess;
pub mod intent;
mod intent_alarm;
mod intent_levels;
mod intent_msg;
// Bagian latihannya dipakai build.rs; aplikasi hanya memuat dan menebak.
#[allow(dead_code)]
mod intent_net;
mod intent_type;
mod intent_window;
pub mod media;
pub mod music;
mod replies;
mod skills;
pub mod spotify_ui;
pub mod system;

use chrono::{Datelike, Local, Timelike};

use crate::settings::{CommandKind, Settings};
pub use guess::Prediction;
use intent::{Intent, WindowSlot};
use system::Key;

/// Aksi yang dijalankan setelah Jarvis selesai bicara (layar mati, kunci, daya).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Deferred {
    ScreenOff,
    Lock,
    Sleep,
    Shutdown,
    Restart,
}

impl Deferred {
    pub fn run(self) {
        let result = match self {
            Deferred::ScreenOff => {
                system::screen_off();
                Ok(())
            }
            Deferred::Lock => system::lock(),
            Deferred::Sleep => system::sleep(),
            Deferred::Shutdown => system::shutdown(false),
            Deferred::Restart => system::shutdown(true),
        };
        if let Err(e) = result {
            log::warn!("{e}");
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Outcome {
    pub reply: String,
    /// Label kecil di overlay, mis. "Google Chrome".
    pub action: Option<String>,
    pub after: Option<Deferred>,
    /// Jarvis bertanya "yakin?": niat ini menunggu jawaban "ya".
    pub confirm: Option<Intent>,
    /// Bukan perintah yang dikenal: serahkan ke AI kalau tersedia.
    pub unknown: bool,
    /// AI dicoba tapi gagal (tanpa key, kuota habis, offline): boleh pakai cadangan Wikipedia.
    pub ai_failed: bool,
    /// Bagian awal `reply` yang sudah dikirim ke suara selagi AI masih menulis.
    pub streamed: String,
    /// AI mengakhiri jawabannya dengan pertanyaan balik: dengarkan jawabannya.
    pub asks: bool,
    /// Tebakan model lokal untuk kalimat ini (diterima atau tidak), untuk dicatat.
    pub guess: Option<guess::Prediction>,
    /// Jangan simpan balasan ini sebagai "jawaban terakhir" (mis. perintah salin).
    pub skip_remember: bool,
    /// Sisa kalimat dari perintah beruntun campuran yang belum dikenal lokal (diteruskan ke AI).
    pub remainder: Option<String>,
    /// Frasa perintah yang tidak dikenal (untuk aksi "Jadikan perintah" di kartu pulau).
    pub miss_phrase: Option<String>,
}

impl Outcome {
    fn say(reply: impl Into<String>) -> Self {
        Self {
            reply: reply.into(),
            ..Default::default()
        }
    }

    fn with_action(mut self, action: impl Into<String>) -> Self {
        self.action = Some(action.into());
        self
    }

    fn then(mut self, after: Deferred) -> Self {
        self.after = Some(after);
        self
    }

    fn no_remember(mut self) -> Self {
        self.skip_remember = true;
        self
    }
}

/// Pilih kalimat sesuai bahasa pengaturan.
struct Lang(bool);

impl Lang {
    fn t<'a>(&self, id: &'a str, en: &'a str) -> &'a str {
        if self.0 {
            en
        } else {
            id
        }
    }
}

fn is_bare_alarm_stop(text: &str) -> bool {
    matches!(
        intent::normalize(text).as_str(),
        "berhenti"
            | "hentikan"
            | "hentiin"
            | "stop"
            | "diam"
            | "matikan"
            | "matiin"
            | "sudah"
            | "cukup"
            | "dismiss"
            | "silence"
            | "stop it"
            | "turn off"
            | "turn it off"
    )
}

/// Jalankan perintah. `pending` = aksi berisiko yang sedang menunggu "ya".
pub fn handle(
    text: &str,
    settings: &Settings,
    pending: Option<Intent>,
    alive: &dyn Fn() -> bool,
) -> Outcome {
    let mut intent = intent::parse(text, &settings.commands);
    let stop_token = crate::alarm::recent_stop_token();
    if pending.is_none() && is_bare_alarm_stop(text) && crate::alarm::stop_or_ack_recent_ringing() {
        let l = Lang(settings.language == "en");
        return Outcome::say(l.t("Alarm dihentikan.", "Alarm stopped.")).with_action("Alarm");
    }

    // Perintah majemuk: "buka Spotify dan putar musik" → dua langkah. Kalau ada langkah
    // yang tidak dikenal, seluruh kalimat dianggap tidak dikenal (bukan digabung jadi
    // nama app), lalu masih bisa ditebak model sebagai satu kalimat utuh.
    // Teks dikte boleh berisi "dan"/koma: jangan dipecah jadi beberapa langkah.
    if pending.is_none()
        && !matches!(
            intent,
            Intent::User(_)
                | Intent::Type(_)
                | Intent::Calculate(_)
                | Intent::SendMessage { .. }
                | Intent::SendMessageConfirmed { .. }
        )
    {
        let keep_single = match &intent {
            Intent::Search(_)
            | Intent::PlaySpotify(_)
            | Intent::PlayYouTube(_)
            | Intent::PlayLocal(_)
            | Intent::Remember(_)
            | Intent::Weather(_)
            | Intent::CopyText(_)
            | Intent::VolumeUp(_)
            | Intent::VolumeDown(_)
            | Intent::VolumeSet(_)
            | Intent::BrightnessUp(_)
            | Intent::BrightnessDown(_)
            | Intent::BrightnessSet(_) => !has_sequence_joiner(text),
            Intent::SetAlarmAt { label, .. } | Intent::SetAlarmIn { label, .. } => {
                !label.is_empty() && !has_sequence_joiner(text)
            }
            _ => false,
        };
        match compound(text, settings) {
            Some(CompoundPlan::Unknown) => {
                if !keep_single {
                    intent = Intent::Unknown;
                }
            }
            Some(CompoundPlan::All(steps)) => {
                let has_stop_step = steps.iter().any(|s| matches!(s, Intent::StopAlarmRing));
                let out = run_steps(steps, settings, alive);
                if alive() && !has_stop_step {
                    crate::alarm::clear_recently_stopped_if(stop_token);
                }
                return out;
            }
            Some(CompoundPlan::Mixed { local, remainder }) if !keep_single => {
                let has_stop_step = local.iter().any(|s| matches!(s, Intent::StopAlarmRing));
                let mut out = run_steps(local, settings, alive);
                if alive() && !has_stop_step {
                    crate::alarm::clear_recently_stopped_if(stop_token);
                }
                if out.confirm.is_none() && out.after.is_none() {
                    out.remainder = Some(remainder);
                }
                return out;
            }
            Some(CompoundPlan::Mixed { .. }) | None => {}
        }
    }

    if !alive() {
        return Outcome::default();
    }
    if !matches!(intent, Intent::StopAlarmRing) {
        crate::alarm::clear_recently_stopped_if(stop_token);
    }
    if let Some(waiting) = pending {
        let confirm_send = matches!(waiting, Intent::SendMessageConfirmed { .. })
            && matches!(intent::normalize(text).as_str(), "kirim" | "send");
        if confirm_send {
            return run(waiting, settings, alive);
        }
        match intent {
            Intent::Yes => return run(waiting, settings, alive),
            Intent::No => return Outcome::say(reply(settings, "cancelled", &[])),
            _ => {}
        }
        let outcome = act(intent.clone(), settings, alive);
        remember_done(&intent, &outcome, alive);
        return outcome;
    }

    // Aturan tidak cocok: lanjutan perintah terakhir, lalu tebakan model lokal.
    let mut prediction = None;
    if intent == Intent::Unknown {
        if let Some(next) = followup::continue_last(text) {
            intent = next;
        } else {
            let (guessed, p) = guess::guess(text);
            prediction = p;
            if let Some(g) = guessed {
                log::info!("perintah ditebak model lokal: {g:?}");
                intent = g;
            }
        }
    }
    let mut outcome = act(intent.clone(), settings, alive);
    remember_done(&intent, &outcome, alive);
    outcome.guess = prediction;
    outcome
}

/// Ingat perintah yang benar-benar selesai untuk "lagi dong". Sesi yang sudah dipotong
/// (barge-in) tidak boleh menimpa perintah sesi yang lebih baru.
fn remember_done(intent: &Intent, outcome: &Outcome, alive: &dyn Fn() -> bool) {
    if followup::followable(intent) && !outcome.unknown && outcome.confirm.is_none() && alive() {
        followup::remember(intent);
    }
}

/// Balasan acak dari `data/replies.json` sesuai bahasa dan persona yang dipakai.
fn reply(settings: &Settings, key: &str, slots: &[&str]) -> String {
    replies::pick(
        settings.language == "en",
        settings.persona().map(|p| p.word.as_str()),
        key,
        slots,
    )
}

/// Kata penyambung berurutan eksplisit ("lalu", "kemudian", "then"): menandakan dua aksi terpisah.
fn has_sequence_joiner(text: &str) -> bool {
    let padded = format!(" {} ", text.to_lowercase());
    [
        " lalu ",
        " terus ",
        " trus ",
        " kemudian ",
        " habis itu ",
        " abis itu ",
        " setelah itu ",
        " udah gitu ",
        " sudah gitu ",
        " sekalian ",
        " sambil ",
        " and then ",
        " then ",
    ]
    .iter()
    .any(|j| padded.contains(j))
}

/// Kata penyambung antar langkah (urutan dari frasa panjang agar tidak terpotong di tengah).
const JOINERS: &[&str] = &[
    " setelah itu ",
    " habis itu ",
    " abis itu ",
    " udah gitu ",
    " sudah gitu ",
    " and then ",
    " kemudian ",
    " sekalian ",
    " sambil ",
    " terus ",
    " trus ",
    " lalu ",
    " sama ",
    " then ",
    " dan ",
    " and ",
    " & ",
    ", ",
];

#[derive(Debug, PartialEq)]
enum CompoundPlan {
    /// Semua langkah dikenal lokal (2+ langkah).
    All(Vec<Intent>),
    /// Sebagian langkah dikenal lokal, sisanya diserahkan ke AI bila tersedia.
    Mixed {
        local: Vec<Intent>,
        remainder: String,
    },
    /// Ada bagian tidak dikenal dan tidak ada langkah lokal yang aman dijalankan terpisah.
    Unknown,
}

fn is_conceptual_lead(text: &str) -> bool {
    let low = text.trim().to_lowercase();
    [
        "apa itu ",
        "jelaskan ",
        "jelasin ",
        "ceritakan ",
        "ceritain ",
        "siapa ",
        "kenapa ",
        "mengapa ",
        "what is ",
        "explain ",
        "who ",
        "why ",
    ]
    .iter()
    .any(|p| low.starts_with(p))
}

/// Jika langkah sebelumnya adalah `Intent::Open(_)` dan potongan berikutnya menyebut aplikasi/situs
/// yang dikenal (mis. "buka Chrome, Notepad, sama Spotify"), wariskan aksi bukanya.
fn inherit_open_target(part: &str) -> Option<Intent> {
    let norm = intent::normalize(part);
    if norm.is_empty() {
        return None;
    }
    if is_spotify_target(&norm)
        || lookup(ALIASES, &norm).is_some()
        || lookup(SITES, &norm).is_some()
    {
        return Some(Intent::Open(norm));
    }
    None
}

/// Analisis kalimat majemuk menjadi langkah lokal murni (`All`), campuran lokal + AI (`Mixed`),
/// atau `Unknown`. Kalimat satu langkah → `None`.
fn compound(text: &str, settings: &Settings) -> Option<CompoundPlan> {
    let mut parts = vec![format!(
        " {} ",
        text.to_lowercase().replace([',', ';'], ", ")
    )];
    for j in JOINERS {
        parts = parts
            .iter()
            .flat_map(|p| p.split(j).map(str::to_string).collect::<Vec<_>>())
            .collect();
    }
    // Potongan yang hanya kata pengisi/sapaan ("Oke, buka Chrome", "Tolong, …", "…, ya")
    // bukan langkah tersendiri: pengenalan suara sering menambahkan koma di sana.
    let parts: Vec<&str> = parts
        .iter()
        .map(|p| p.trim().trim_matches(['.', '!', '?']).trim())
        .filter(|p| !p.is_empty())
        .filter(|p| {
            !intent::normalize(p).is_empty() && intent::parse(p, &settings.commands) != Intent::Yes
        })
        .collect();
    if parts.len() < 2 {
        return None;
    }
    let mut local: Vec<Intent> = Vec::new();
    let mut unknown_parts: Vec<&str> = Vec::new();
    let mut prev_was_open = false;
    for part in &parts {
        let mut step = intent::parse(part, &settings.commands);
        if step == Intent::Unknown && prev_was_open {
            if let Some(inherited) = inherit_open_target(part) {
                step = inherited;
            }
        }
        if matches!(step, Intent::Unknown | Intent::Yes | Intent::No) {
            unknown_parts.push(part);
            prev_was_open = false;
        } else {
            prev_was_open = matches!(step, Intent::Open(_));
            local.push(step);
        }
    }
    if unknown_parts.is_empty() {
        return Some(CompoundPlan::All(local));
    }
    if local.is_empty() || is_conceptual_lead(text) || local.iter().any(Intent::is_risky) {
        return Some(CompoundPlan::Unknown);
    }
    Some(CompoundPlan::Mixed {
        local,
        remainder: unknown_parts.join(", "),
    })
}

/// Gabungkan "buka X" + "putar" jadi satu langkah yang tahu harus memutar di mana.
fn fuse(steps: Vec<Intent>) -> Vec<Intent> {
    let mut out: Vec<Intent> = Vec::new();
    for step in steps {
        let prev = match out.last() {
            Some(Intent::Open(t)) => Some(t.clone()),
            _ => None,
        };
        let fused = prev.as_deref().and_then(|t| match (&step, service(t)) {
            (Intent::PlayPause | Intent::PlaySpotify(_), Some(Service::Spotify)) => {
                Some(match step.clone() {
                    Intent::PlaySpotify(q) => Intent::PlaySpotify(q),
                    _ => Intent::PlaySpotify(None),
                })
            }
            // Tanpa judul, YouTube tetap dibuka lalu Jarvis menanyakan judulnya.
            (Intent::PlayYouTube(Some(q)), Some(Service::YouTube)) => {
                Some(Intent::PlayYouTube(Some(q.clone())))
            }
            _ => None,
        });
        match fused {
            Some(f) => *out.last_mut().unwrap() = f,
            None => out.push(step),
        }
    }
    out
}

enum Service {
    Spotify,
    YouTube,
}

fn service(target: &str) -> Option<Service> {
    let t = target.to_lowercase();
    if t.contains("spotify") || t.contains("spotifai") {
        Some(Service::Spotify)
    } else if t.contains("youtube") || t.contains("yutub") {
        Some(Service::YouTube)
    } else {
        None
    }
}

/// Jalankan beberapa langkah berurutan (perintah majemuk dan tool call AI).
/// Tidak ada jeda di sini: menunggu aplikasi siap dilakukan di latar belakang.
pub fn run_steps(steps: Vec<Intent>, settings: &Settings, alive: &dyn Fn() -> bool) -> Outcome {
    let l = Lang(settings.language == "en");
    if steps == [Intent::Unknown] {
        return run(Intent::Unknown, settings, alive);
    }
    let mut total = Outcome::default();
    let (mut said, mut actions) = (Vec::new(), Vec::new());
    let mut any_skip_remember = false;
    let mut opened: Option<String> = None;
    for intent in fuse(steps) {
        if !alive() {
            break;
        }
        let o = match (&intent, opened.take()) {
            // "buka VLC lalu play": tunggu aplikasinya siap lalu putar, tanpa menahan jawaban.
            (Intent::PlayPause, Some(app)) => {
                let name = app.split_whitespace().next().unwrap_or(&app).to_string();
                media::play_when_ready(&name, std::time::Duration::from_secs(8));
                Outcome::say(l.t("Lalu memutarnya.", "Then playing it.")).with_action("Putar")
            }
            _ => act(intent.clone(), settings, alive),
        };
        remember_done(&intent, &o, alive);
        if let Intent::Open(t) = &intent {
            opened = Some(t.clone());
        }
        if o.skip_remember {
            any_skip_remember = true;
        } else if !o.reply.trim().is_empty() {
            crate::assistant::remember_reply(&o.reply);
        }
        said.push(o.reply);
        actions.extend(o.action);
        total.after = total.after.or(o.after);
        if o.confirm.is_some() {
            // Aksi berisiko menunggu "ya": hentikan di sini.
            total.confirm = o.confirm;
            break;
        }
    }
    total.skip_remember = any_skip_remember;
    total.reply = said.join(" ");
    total.action = (!actions.is_empty()).then(|| actions.join(" · "));
    total
}

/// Jalankan satu niat (juga dipakai tool calling AI). Aksi berisiko dijawab dengan pertanyaan.
fn act(intent: Intent, settings: &Settings, alive: &dyn Fn() -> bool) -> Outcome {
    if intent.is_risky() {
        let key = match intent {
            Intent::Restart => "confirm_restart",
            Intent::Sleep => "confirm_sleep",
            Intent::ScreenOff => "confirm_screen_off",
            _ => "confirm_shutdown",
        };
        return Outcome {
            reply: reply(settings, key, &[]),
            confirm: Some(intent),
            ..Default::default()
        };
    }
    if let Intent::User(i) = intent {
        if let Some(cmd) = settings
            .commands
            .get(i)
            .filter(|c| c.kind == CommandKind::Shell)
        {
            let l = Lang(settings.language == "en");
            let phrase = cmd.phrase.trim();
            return Outcome {
                reply: if l.0 {
                    format!("Run shell command “{phrase}”? Say “yes” to continue.")
                } else {
                    format!("Jalankan perintah shell “{phrase}”? Ucapkan “ya” untuk lanjut.")
                },
                confirm: Some(Intent::User(i)),
                ..Default::default()
            };
        }
    }
    run(intent, settings, alive)
}

fn run(intent: Intent, settings: &Settings, alive: &dyn Fn() -> bool) -> Outcome {
    let l = &Lang(settings.language == "en");
    let say = |key: &str, slots: &[&str]| Outcome::say(reply(settings, key, slots));
    match intent {
        Intent::User(i) => run_user(settings, i, l),
        Intent::Open(target) => open(&target, l),
        Intent::Close(target) => match close::close(&target) {
            Ok(label) => Outcome::say(format!("{} {label}.", l.t("Menutup", "Closing")))
                .with_action(format!("Tutup · {label}")),
            Err(e) => Outcome::say(e),
        },
        Intent::Minimize(target) => match close::resize(target.as_deref(), false) {
            Ok(label) => Outcome::say(format!("{} {label}.", l.t("Mengecilkan", "Minimizing")))
                .with_action(format!("Kecilkan · {label}")),
            Err(e) => Outcome::say(e),
        },
        Intent::Maximize(target) => match close::resize(target.as_deref(), true) {
            Ok(label) => Outcome::say(format!("{} {label}.", l.t("Membesarkan", "Maximizing")))
                .with_action(format!("Besarkan · {label}")),
            Err(e) => Outcome::say(e),
        },
        Intent::ArrangeWindow { target, slot } => match close::arrange(target.as_deref(), slot) {
            Ok(label) => {
                let (msg, tag) = match slot {
                    WindowSlot::Left => (
                        format!("{} {label}.", l.t("Meletakkan di kiri:", "Snapping left:")),
                        format!("{} · {label}", l.t("Kiri", "Left")),
                    ),
                    WindowSlot::Right => (
                        format!("{} {label}.", l.t("Meletakkan di kanan:", "Snapping right:")),
                        format!("{} · {label}", l.t("Kanan", "Right")),
                    ),
                    WindowSlot::Center => (
                        format!("{} {label}.", l.t("Memusatkan", "Centering")),
                        format!("{} · {label}", l.t("Tengah", "Center")),
                    ),
                    WindowSlot::OtherMonitor => (
                        format!(
                            "{} {label}.",
                            l.t(
                                "Memindahkan ke monitor lain:",
                                "Moving to other monitor:",
                            )
                        ),
                        format!("{} · {label}", l.t("Layar lain", "Other monitor")),
                    ),
                };
                Outcome::say(msg).with_action(tag)
            }
            Err(e) => Outcome::say(e),
        },
        Intent::Search(q) => {
            let url = format!("https://www.google.com/search?q={}", url_encode(&q));
            match system::shell_open(&url) {
                Ok(()) => Outcome::say(format!("{} “{q}”.", l.t("Mencari", "Searching for")))
                    .with_action(format!("Google · {q}")),
                Err(e) => Outcome::say(e),
            }
        }
        Intent::Time => {
            let now = Local::now();
            let time = if l.0 {
                let (pm, h) = now.hour12();
                format!("{h}:{:02} {}", now.minute(), if pm { "PM" } else { "AM" })
            } else {
                format!("{:02}.{:02}", now.hour(), now.minute())
            };
            say("time", &[&time])
        }
        Intent::Date => say("date", &[&date_text(l.0)]),
        Intent::VolumeUp(amount) => {
            let amount = amount.clamp(1, 100);
            system::press(Key::VolumeUp, volume_taps(amount));
            let reply = if amount == intent::DEFAULT_VOLUME_STEP {
                say("volume_up", &[])
            } else {
                say("volume_up_by", &[&amount.to_string()])
            };
            reply.with_action(format!("Volume +{amount}"))
        }
        Intent::VolumeDown(amount) => {
            let amount = amount.clamp(1, 100);
            system::press(Key::VolumeDown, volume_taps(amount));
            let reply = if amount == intent::DEFAULT_VOLUME_STEP {
                say("volume_down", &[])
            } else {
                say("volume_down_by", &[&amount.to_string()])
            };
            reply.with_action(format!("Volume −{amount}"))
        }
        Intent::VolumeSet(target) => match system::set_volume(target) {
            Ok(level) => {
                let msg = if l.0 {
                    format!("Volume set to {level} percent.")
                } else {
                    format!("Volume diatur ke {level} persen.")
                };
                Outcome::say(msg).with_action(format!("Volume · {level}%"))
            }
            Err(e) => Outcome::say(e),
        },
        Intent::Mute => {
            system::press(Key::Mute, 1);
            say("mute", &[])
        }
        Intent::PlayPause => {
            system::press(Key::PlayPause, 1);
            say("play_pause", &[]).with_action("Putar / jeda")
        }
        Intent::PlaySpotify(q) => play_spotify(q, l, alive),
        Intent::PlayYouTube(q) => play_youtube(q, l, alive),
        Intent::PlayLocal(q) => play_local(q, settings, l),
        Intent::Remember(fact) => {
            if !settings.memory_enabled {
                return Outcome::say(l.t(
                    "Memori sedang dimatikan di Pengaturan > Model AI.",
                    "Memory is turned off in Settings > AI model.",
                ));
            }
            match crate::memory::remember(&fact) {
                Some(saved) => Outcome::say(format!("{} {saved}.", l.t("Baik, saya ingat:", "Got it, I'll remember:")))
                    .with_action(l.t("Memori", "Memory")),
                None => Outcome::say(l.t("Apa yang perlu saya ingat?", "What should I remember?")),
            }
        }
        Intent::Recall => say("recall", &[&crate::memory::recall_text(l.0)]).with_action(l.t("Memori", "Memory")),
        Intent::Forget => {
            crate::memory::clear();
            Outcome::say(l.t("Semua ingatan tentangmu sudah saya hapus.", "I've forgotten everything about you."))
                .with_action(l.t("Memori", "Memory"))
        }
        Intent::Briefing => say("briefing", &[&crate::briefing::build(settings)]).with_action("Briefing"),
        Intent::Weather(city) => {
            say("weather", &[&crate::briefing::weather_only(city.as_deref(), settings)])
                .with_action(l.t("Cuaca", "Weather"))
        }
        Intent::Schedule => say("schedule", &[&crate::briefing::schedule_only(settings)])
            .with_action(l.t("Jadwal", "Schedule")),
        Intent::Battery => match system::battery_status() {
            Some(st) => say("battery", &[&system::format_battery(st, l.0)])
                .with_action(l.t("Baterai", "Battery")),
            None => Outcome::say(l.t(
                "Status baterai tidak tersedia.",
                "Battery status is unavailable.",
            ))
            .with_action(l.t("Baterai", "Battery")),
        },
        Intent::ReadNotifications { summary } => {
            say("read_notifications", &[&crate::notifications::format_recent(summary, l.0)])
                .with_action(l.t("Notifikasi", "Notifications"))
        }
        Intent::CopyLastReply => match crate::assistant::last_reply() {
            Some(text) => match crate::context::set_clipboard_text(&text) {
                Ok(()) => say("copy_reply", &[]).with_action("Salin").no_remember(),
                Err(e) => Outcome::say(e).no_remember(),
            },
            None => Outcome::say(l.t(
                "Belum ada jawaban terakhir yang bisa disalin.",
                "There is no previous reply to copy yet.",
            ))
            .no_remember(),
        },
        Intent::CopyText(text) => match crate::context::set_clipboard_text(&text) {
            Ok(()) => say("copy_reply", &[]).with_action("Salin").no_remember(),
            Err(e) => Outcome::say(e).no_remember(),
        },
        Intent::SetAlarmAt {
            hour,
            minute,
            label,
        } => set_alarm(
            crate::alarm::AlarmSpec::At {
                hour,
                minute,
                label,
            },
            l,
        ),
        Intent::SetAlarmIn { seconds, label } => {
            set_alarm(crate::alarm::AlarmSpec::In { seconds, label }, l)
        }
        Intent::ListAlarms => list_alarms(l),
        Intent::CancelAlarm(filter) => cancel_alarms(filter.as_deref(), l),
        Intent::StopAlarmRing => stop_alarm_ring(l),
        Intent::Type(text) if text.trim().is_empty() => {
            Outcome::say(l.t("Mau saya ketik apa?", "What should I type?"))
        }
        Intent::Type(text) => match system::type_text(&text) {
            Ok(()) => Outcome::say(l.t("Sudah saya ketik.", "Typed."))
                .with_action(format!("Ketik · {}", text.chars().take(40).collect::<String>())),
            Err(e) => Outcome::say(e),
        },
        Intent::SendMessage { text, recipient } => {
            prepare_send_message(&text, recipient.as_deref(), settings, l)
        }
        Intent::SendMessageConfirmed {
            text,
            hwnd,
            app,
            identity,
            recipient,
        } => match chat_ui::send_to_window(hwnd, &app, &identity, &text) {
            Ok(()) => {
                let msg = match recipient.as_deref() {
                    Some(name) if l.0 => format!("Message sent to {name} on {app}."),
                    Some(name) => format!("Pesan terkirim ke {name} di {app}."),
                    None if l.0 => format!("Message sent to {app}."),
                    None => format!("Pesan terkirim ke {app}."),
                };
                let label = match recipient.as_deref() {
                    Some(name) => format!("{app} · {name}"),
                    None => format!("{app} · {}", l.t("Terkirim", "Sent")),
                };
                Outcome::say(msg).with_action(label)
            }
            Err(e) => Outcome::say(e),
        },
        Intent::Calculate(expr) => match calc::evaluate(&expr, l.0) {
            Some(res) => Outcome::say(res.reply).with_action(res.action),
            None => Outcome {
                unknown: true,
                ..Outcome::say(l.t("Tidak bisa menghitung itu.", "Could not calculate that."))
            },
        },
        Intent::BrightnessUp(step) => match system::adjust_brightness(i16::from(step)) {
            Ok(level) => Outcome::say(if l.0 {
                format!("Brightness increased to {level} percent.")
            } else {
                format!("Kecerahan layar dinaikkan ke {level} persen.")
            })
            .with_action(format!("{} · {level}%", l.t("Kecerahan", "Brightness"))),
            Err(e) => Outcome::say(e),
        },
        Intent::BrightnessDown(step) => match system::adjust_brightness(-i16::from(step)) {
            Ok(level) => Outcome::say(if l.0 {
                format!("Brightness lowered to {level} percent.")
            } else {
                format!("Kecerahan layar diturunkan ke {level} persen.")
            })
            .with_action(format!("{} · {level}%", l.t("Kecerahan", "Brightness"))),
            Err(e) => Outcome::say(e),
        },
        Intent::BrightnessSet(target) => match system::set_brightness(target) {
            Ok(level) => Outcome::say(if l.0 {
                format!("Brightness set to {level} percent.")
            } else {
                format!("Kecerahan layar diatur ke {level} persen.")
            })
            .with_action(format!("{} · {level}%", l.t("Kecerahan", "Brightness"))),
            Err(e) => Outcome::say(e),
        },
        Intent::ReadClipboard => match crate::context::clipboard_text() {
            Some(text) => {
                let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
                let mut short: String = text.chars().take(400).collect();
                if short.chars().count() < text.chars().count() {
                    short.push_str(l.t(" … dan seterusnya.", " … and so on."));
                }
                say("read_clipboard", &[&short]).with_action("Clipboard")
            }
            None => Outcome::say(l.t("Clipboard kosong atau bukan teks.", "The clipboard is empty or not text.")),
        },
        Intent::ActiveWindow => match crate::context::active_window() {
            Some((title, exe)) if !title.trim().is_empty() => say("active_window", &[&format!("{title} ({exe})")]),
            _ => Outcome::say(l.t("Tidak ada jendela aplikasi yang aktif.", "No app window is active.")),
        },
        Intent::NextTrack => {
            system::press(Key::Next, 1);
            say("next_track", &[])
        }
        Intent::PrevTrack => {
            system::press(Key::Prev, 1);
            say("prev_track", &[])
        }
        Intent::ShowDesktop => {
            system::show_desktop();
            say("show_desktop", &[])
        }
        Intent::Screenshot => match system::screenshot() {
            Ok(()) => say("screenshot", &[]),
            Err(e) => Outcome::say(e),
        },
        Intent::ScreenOff => say("screen_off", &[]).then(Deferred::ScreenOff),
        Intent::Lock => say("lock", &[]).then(Deferred::Lock),
        Intent::Sleep => say("sleep", &[]).then(Deferred::Sleep),
        Intent::Shutdown => say("shutdown", &[]).then(Deferred::Shutdown),
        Intent::Restart => say("restart", &[]).then(Deferred::Restart),
        // Tanpa aksi yang menunggu, "ya"/"tidak" kemungkinan menjawab pertanyaan AI: serahkan ke AI.
        Intent::Yes | Intent::No => Outcome {
            unknown: true,
            ..Outcome::say(l.t("Tidak ada yang perlu dikonfirmasi.", "Nothing to confirm."))
        },
        Intent::Unknown => Outcome {
            unknown: true,
            ..Outcome::say(l.t(
                "Maaf, perintah itu belum saya kenal. Tambahkan di Pengaturan > Perintah, atau sambungkan AI di Pengaturan > Model AI.",
                "Sorry, I don't know that command yet. Add it in Settings > Commands, or connect an AI in Settings > AI model.",
            ))
        },
    }
}

fn prepare_send_message(
    text: &str,
    recipient: Option<&str>,
    settings: &Settings,
    l: &Lang,
) -> Outcome {
    let mut clean = chat_ui::sanitize_chat_text(text);
    let mut resolved_recipient: Option<String> = recipient
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    // Jika penerima belum terdeteksi dari kata "di WhatsApp", cocokkan dengan daftar kontak
    // tersimpan di Pengaturan (mis. "kirim pesan ada apa ke Alvin" atau "ke Alvin Ti halo").
    if resolved_recipient.is_none() {
        if let Some((extracted_msg, contact_name)) =
            chat_ui::resolve_contact_in_message(&clean, &settings.contacts)
        {
            clean = chat_ui::sanitize_chat_text(&extracted_msg);
            resolved_recipient = Some(contact_name);
        }
    }

    if clean.is_empty() {
        return Outcome::say(match resolved_recipient.as_deref() {
            Some(person) if l.0 => format!("What message should I send to {person}?"),
            Some(person) => format!("Pesan apa yang mau saya kirim ke {person}?"),
            None => l
                .t(
                    "Pesan apa yang mau saya kirim?",
                    "What message should I send?",
                )
                .to_string(),
        });
    }
    let (chat, target_name) = if let Some(person) = resolved_recipient.as_deref() {
        match chat_ui::open_whatsapp_contact(person, &settings.contacts) {
            Ok((c, resolved)) => (c, Some(resolved)),
            Err(e) => return Outcome::say(e),
        }
    } else {
        let Some(c) = chat_ui::active_chat_window() else {
            return Outcome::say(l.t(
                "Buka dulu ruang chat WhatsApp atau Discord di layar, atau sebutkan nama kontak WhatsApp-nya.",
                "Open a WhatsApp or Discord chat on screen first, or specify a WhatsApp contact name.",
            ));
        };
        if !c.has_open_composer() {
            return Outcome::say(if l.0 {
                format!(
                    "Open a chat conversation in {} first, or mention the WhatsApp contact name.",
                    c.app
                )
            } else {
                format!(
                    "Buka dulu salah satu ruang chat di {}, atau sebutkan nama kontak WhatsApp-nya.",
                    c.app
                )
            });
        }
        (c, None)
    };
    let prompt = match target_name.as_deref() {
        Some(name) if l.0 => {
            format!(
                "Send “{clean}” to {name} on {}? Say yes to send, or cancel.",
                chat.app
            )
        }
        Some(name) => {
            format!(
                "Kirim ke {name} di {}: “{clean}”. Jawab ya untuk kirim, atau batal.",
                chat.app
            )
        }
        None if l.0 => format!(
            "Send “{clean}” to {}? Say yes to send, or cancel.",
            chat.app
        ),
        None => format!(
            "Kirim pesan “{clean}” ke {}? Jawab ya untuk kirim, atau batal.",
            chat.app
        ),
    };
    let action_label = match target_name.as_deref() {
        Some(name) => format!("{} · {name}", l.t("Konfirmasi", "Confirm")),
        None => format!("{} · {}", l.t("Konfirmasi", "Confirm"), chat.app),
    };
    Outcome {
        reply: prompt,
        action: Some(action_label),
        confirm: Some(Intent::SendMessageConfirmed {
            text: clean,
            hwnd: chat.hwnd,
            app: chat.app.to_string(),
            identity: chat.identity,
            recipient: target_name,
        }),
        ..Default::default()
    }
}

fn play_spotify(query: Option<String>, l: &Lang, alive: &dyn Fn() -> bool) -> Outcome {
    if let Some(q) = query {
        return play_spotify_track(&q, l, alive);
    }
    if !media::has_session("spotify") {
        match system::open_spotify() {
            system::SpotifyLaunch::Opened => {}
            system::SpotifyLaunch::Failed(e) => return Outcome::say(e),
            system::SpotifyLaunch::NotInstalled => {
                return Outcome::say(l.t(
                    "Spotify belum terpasang di komputer ini.",
                    "Spotify isn't installed on this computer.",
                ));
            }
        }
    }
    // Menunggu Spotify siap terjadi di latar: jawaban langsung keluar.
    media::play_when_ready("spotify", std::time::Duration::from_secs(20));
    Outcome::say(l.t("Memutar musik di Spotify.", "Playing music on Spotify."))
        .with_action("Spotify · Putar")
}

/// "putar Hindia di Spotify": tanpa Web API (butuh Premium) dan tanpa Client ID.
/// Buka pencarian di aplikasi Spotify yang sudah login, lalu tekan Play hasil teratas.
fn play_spotify_track(q: &str, l: &Lang, alive: &dyn Fn() -> bool) -> Outcome {
    if !alive() {
        return Outcome::default();
    }
    let fail = if l.0 {
        format!("I couldn't play “{q}” automatically. Please pick it in Spotify.")
    } else {
        format!("“{q}” tidak bisa diputar otomatis. Silakan pilih lagunya di Spotify.")
    };
    match spotify_ui::play_search(q, fail) {
        // Belum pasti berputar: tombolnya ditekan di latar, gagalnya dikabari lewat on_failure.
        Ok(()) => Outcome::say(if l.0 {
            format!("Searching Spotify for “{q}” and playing the top result.")
        } else {
            format!("Mencari “{q}” di Spotify dan memutar hasil teratas.")
        })
        .with_action(format!("Spotify · {q}")),
        Err(e) => Outcome::say(e),
    }
}

/// Putar lagu dari folder Music lewat pemutar bawaan Windows (playlist .m3u8).
fn play_local(query: Option<String>, settings: &Settings, l: &Lang) -> Outcome {
    match music::prepare(&settings.music_dir, query.as_deref(), l.0) {
        Ok(found) => match system::shell_open(&found.playlist.to_string_lossy()) {
            Ok(()) => {
                let reply = match (&query, l.0) {
                    (Some(_), false) => format!("Memutar {}.", found.first),
                    (Some(_), true) => format!("Playing {}.", found.first),
                    (None, false) => {
                        format!("Memutar {} lagu acak dari folder musik.", found.count)
                    }
                    (None, true) => {
                        format!("Shuffling {} songs from your Music folder.", found.count)
                    }
                };
                Outcome::say(reply).with_action(format!("Musik lokal · {}", found.first))
            }
            Err(e) => Outcome::say(e),
        },
        Err(e) => Outcome::say(e),
    }
}

fn play_youtube(query: Option<String>, l: &Lang, alive: &dyn Fn() -> bool) -> Outcome {
    let Some(q) = query else {
        return Outcome::say(l.t(
            "Videonya apa? Bilang misalnya, putar lofi di YouTube.",
            "Which video? Say, for example, play lofi on YouTube.",
        ));
    };
    let found = media::youtube_first_video(&q);
    if !alive() {
        return Outcome::default();
    }
    if let Some(url) = found {
        if system::shell_open(&url).is_ok() {
            return Outcome::say(format!(
                "{} “{q}” {}.",
                l.t("Memutar", "Playing"),
                l.t("di YouTube", "on YouTube")
            ))
            .with_action(format!("YouTube · {q}"));
        }
    }
    let url = media::youtube_search_url(&q);
    if !alive() {
        return Outcome::default();
    }
    match system::shell_open(&url) {
        Ok(()) => Outcome::say(if l.0 {
            format!("Opening YouTube results for “{q}”.")
        } else {
            format!("Membuka hasil YouTube untuk “{q}”.")
        })
        .with_action(format!("YouTube · {q}")),
        Err(e) => Outcome::say(e),
    }
}

fn run_user(settings: &Settings, i: usize, l: &Lang) -> Outcome {
    let Some(cmd) = settings.commands.get(i) else {
        return Outcome::say(l.t("Perintah tidak ditemukan.", "Command not found."));
    };
    let result = match cmd.kind {
        CommandKind::App | CommandKind::Url => system::shell_open(cmd.target.trim()),
        CommandKind::Shell => system::run_shell(cmd.target.trim()),
    };
    match result {
        Ok(()) => Outcome::say(format!(
            "{} {}.",
            l.t("Menjalankan", "Running"),
            cmd.phrase.trim()
        ))
        .with_action(cmd.phrase.trim().to_string()),
        Err(e) => Outcome::say(e),
    }
}

/// Nama yang sering diucapkan → target `ShellExecute`.
const ALIASES: &[(&[&str], &str)] = &[
    (&["chrome", "google chrome", "krom"], "chrome"),
    (&["edge", "microsoft edge"], "msedge"),
    (&["firefox"], "firefox"),
    (&["notepad", "catatan", "notpad"], "notepad"),
    (&["kalkulator", "calculator"], "calc"),
    (
        &[
            "explorer",
            "file explorer",
            "penjelajah file",
            "file manager",
        ],
        "explorer",
    ),
    (
        &["pengaturan", "setting", "settings", "setelan"],
        "ms-settings:",
    ),
    (&["task manager", "pengelola tugas"], "taskmgr"),
    (&["cmd", "command prompt"], "cmd"),
    (&["powershell"], "powershell"),
    (&["paint"], "mspaint"),
    (&["word", "microsoft word"], "winword"),
    (&["excel", "microsoft excel"], "excel"),
    (&["powerpoint", "microsoft powerpoint"], "powerpnt"),
    (&["control panel", "panel kontrol"], "control"),
    (
        &[
            "unduhan",
            "downloads",
            "download",
            "folder unduhan",
            "folder download",
        ],
        "shell:Downloads",
    ),
    (
        &["dokumen", "documents", "folder dokumen"],
        "shell:Personal",
    ),
    (
        &["gambar", "pictures", "folder gambar"],
        "shell:My Pictures",
    ),
    (
        &["recycle bin", "tempat sampah", "sampah"],
        "shell:RecycleBinFolder",
    ),
];

/// Situs populer yang cukup disebut namanya.
const SITES: &[(&[&str], &str)] = &[
    (&["youtube", "yutub", "you tube"], "https://www.youtube.com"),
    (&["google"], "https://www.google.com"),
    (&["gmail", "email", "surel"], "https://mail.google.com"),
    (&["google maps", "maps", "peta"], "https://maps.google.com"),
    (
        &["google translate", "translate", "terjemahan"],
        "https://translate.google.com",
    ),
    (&["google drive", "gdrive"], "https://drive.google.com"),
    (&["google docs", "gdocs"], "https://docs.google.com"),
    (&["google meet", "gmeet"], "https://meet.google.com"),
    (&["google calendar"], "https://calendar.google.com"),
    (&["google sheets", "gsheets"], "https://sheets.google.com"),
    (&["google slides", "gslides"], "https://slides.google.com"),
    (&["github"], "https://github.com"),
    (
        &["whatsapp", "whatsapp web", "wa"],
        "https://web.whatsapp.com",
    ),
    (&["instagram", "ig"], "https://www.instagram.com"),
    (&["facebook", "fb"], "https://www.facebook.com"),
    (&["twitter", "x"], "https://x.com"),
    (&["tiktok", "tik tok"], "https://www.tiktok.com"),
    (&["netflix"], "https://www.netflix.com"),
    (&["chatgpt", "chat gpt"], "https://chatgpt.com"),
    (&["gemini"], "https://gemini.google.com"),
    (&["shopee"], "https://shopee.co.id"),
    (&["tokopedia"], "https://www.tokopedia.com"),
];

fn lookup<'a>(table: &'a [(&[&str], &str)], name: &str) -> Option<&'a str> {
    table
        .iter()
        .find(|(names, _)| names.contains(&name))
        .map(|(_, target)| *target)
}

fn title(name: &str) -> String {
    name.split(' ')
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn is_spotify_target(name: &str) -> bool {
    matches!(name, "spotify" | "spotifai" | "spotify music")
}

/// Browser yang bila sudah terbuka cukup difokuskan jendelanya (tidak membuka jendela/tab baru).
fn browser_exe(lower: &str) -> Option<(&'static str, &'static str)> {
    match lower {
        "chrome" | "google chrome" | "krom" => Some(("chrome.exe", "Google Chrome")),
        "edge" | "microsoft edge" | "msedge" => Some(("msedge.exe", "Microsoft Edge")),
        "firefox" | "mozilla firefox" => Some(("firefox.exe", "Firefox")),
        _ => None,
    }
}

fn open(name: &str, l: &Lang) -> Outcome {
    let opening = l.t("Membuka", "Opening");
    let ok =
        |label: &str| Outcome::say(format!("{opening} {label}.")).with_action(label.to_string());

    if name.starts_with("https://") || name.starts_with("http://") {
        return match system::shell_open(name) {
            Ok(()) => ok(name.split('/').nth(2).unwrap_or(name)),
            Err(e) => Outcome::say(e),
        };
    }
    let lower = name.trim().to_lowercase();
    if let Some((exe, label)) = browser_exe(&lower) {
        if close::focus_process(exe) {
            return ok(label);
        }
    }
    if is_spotify_target(&lower) {
        match system::open_spotify() {
            system::SpotifyLaunch::Opened => return ok("Spotify"),
            system::SpotifyLaunch::Failed(e) => return Outcome::say(e),
            system::SpotifyLaunch::NotInstalled => {
                if system::shell_open("https://open.spotify.com").is_ok() {
                    return ok("Spotify");
                }
            }
        }
    }
    if let Some(target) = lookup(ALIASES, &lower) {
        if system::shell_open(target).is_ok() {
            return ok(&title(&lower));
        }
    }
    if let Some(app) = system::find_start_app(&lower) {
        if system::open_start_app(&app).is_ok() {
            return ok(&app.name);
        }
    }
    if let Some(url) = lookup(SITES, &lower) {
        if system::shell_open(url).is_ok() {
            return ok(&title(&lower));
        }
    }
    if name.contains('.') && !name.contains(' ') {
        let url = format!("https://{name}");
        if system::shell_open(&url).is_ok() {
            return ok(name);
        }
    }
    Outcome::say(if l.0 {
        format!("I couldn't find “{name}”. Add it in Settings > Commands.")
    } else {
        format!("Saya tidak menemukan “{name}”. Tambahkan di Pengaturan > Perintah.")
    })
}

/// Satu tekanan tombol volume Windows mengubah ~2%; bulatkan ke atas minimal 1.
fn volume_taps(amount: u8) -> u32 {
    (amount.clamp(1, 100) as u32).div_ceil(2)
}

fn set_alarm(spec: crate::alarm::AlarmSpec, l: &Lang) -> Outcome {
    let now = Local::now();
    let Some(fire_at) = crate::alarm::resolve_fire_at(&spec, now) else {
        return Outcome::say(l.t(
            "Waktu alarm tidak valid. Contoh: pasang alarm jam 7 pagi atau 10 menit lagi.",
            "Invalid alarm time. Try: set an alarm for 7 AM or in 10 minutes.",
        ));
    };
    let label = match &spec {
        crate::alarm::AlarmSpec::At { label, .. } | crate::alarm::AlarmSpec::In { label, .. } => {
            label.clone()
        }
    };
    let saved = match crate::alarm::add(fire_at, label) {
        Ok(a) => a,
        Err(e) => return Outcome::say(e),
    };
    let clock = crate::alarm::format_clock(saved.fire_at, l.0);
    let suffix = if saved.label.is_empty() {
        String::new()
    } else {
        format!(" ({})", saved.label)
    };
    let reply = if l.0 {
        format!("Alarm set for {clock}{suffix}.")
    } else {
        format!("Alarm dipasang untuk jam {clock}{suffix}.")
    };
    Outcome::say(reply).with_action(format!("Alarm · {clock}"))
}

fn list_alarms(l: &Lang) -> Outcome {
    let alarms = crate::alarm::list();
    if alarms.is_empty() {
        return Outcome::say(l.t("Belum ada alarm yang aktif.", "No alarms are active."))
            .with_action("Alarm");
    }
    let items: Vec<String> = alarms
        .iter()
        .map(|a| {
            let clock = crate::alarm::format_clock(a.fire_at, l.0);
            if a.label.is_empty() {
                clock
            } else {
                format!("{clock} ({})", a.label)
            }
        })
        .collect();
    let reply = if l.0 {
        format!("Active alarms: {}.", items.join(", "))
    } else {
        format!("Alarm aktif: {}.", items.join(", "))
    };
    Outcome::say(reply).with_action("Alarm")
}

fn stop_alarm_ring(l: &Lang) -> Outcome {
    if crate::alarm::stop_or_ack_recent_ringing() {
        Outcome::say(l.t("Alarm dihentikan.", "Alarm stopped.")).with_action("Alarm")
    } else {
        Outcome::say(l.t(
            "Tidak ada alarm yang sedang berbunyi.",
            "No alarm is currently ringing.",
        ))
        .with_action("Alarm")
    }
}

fn cancel_alarms(filter: Option<&str>, l: &Lang) -> Outcome {
    let stopped = filter.is_none() && crate::alarm::stop_ringing();
    let n = match crate::alarm::cancel(filter) {
        Ok(n) => n,
        Err(e) => return Outcome::say(e),
    };
    if n == 0 {
        if stopped {
            return Outcome::say(l.t("Alarm dihentikan.", "Alarm stopped.")).with_action("Alarm");
        }
        return Outcome::say(l.t(
            "Tidak ada alarm yang cocok untuk dibatalkan.",
            "No matching alarm to cancel.",
        ))
        .with_action("Alarm");
    }
    let reply = if l.0 {
        if n == 1 {
            "Cancelled 1 alarm.".into()
        } else {
            format!("Cancelled {n} alarms.")
        }
    } else {
        format!("{n} alarm dibatalkan.")
    };
    Outcome::say(reply).with_action("Alarm")
}

pub(crate) fn date_text(en: bool) -> String {
    let now = Local::now();
    let wd = now.weekday().num_days_from_monday() as usize;
    let m = now.month0() as usize;
    if en {
        const D: [&str; 7] = [
            "Monday",
            "Tuesday",
            "Wednesday",
            "Thursday",
            "Friday",
            "Saturday",
            "Sunday",
        ];
        const M: [&str; 12] = [
            "January",
            "February",
            "March",
            "April",
            "May",
            "June",
            "July",
            "August",
            "September",
            "October",
            "November",
            "December",
        ];
        format!(
            "Today is {}, {} {}, {}.",
            D[wd],
            M[m],
            now.day(),
            now.year()
        )
    } else {
        const D: [&str; 7] = [
            "Senin", "Selasa", "Rabu", "Kamis", "Jumat", "Sabtu", "Minggu",
        ];
        const M: [&str; 12] = [
            "Januari",
            "Februari",
            "Maret",
            "April",
            "Mei",
            "Juni",
            "Juli",
            "Agustus",
            "September",
            "Oktober",
            "November",
            "Desember",
        ];
        format!("Hari ini {}, {} {} {}.", D[wd], now.day(), M[m], now.year())
    }
}

pub(crate) fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            b' ' => "+".into(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_sessions_skip_remaining_steps() {
        let calls = std::cell::Cell::new(0);
        let alive = || {
            calls.set(calls.get() + 1);
            calls.get() == 1
        };
        let expected = run_steps(vec![Intent::Time], &Settings::default(), &|| true);
        let actual = run_steps(
            vec![Intent::Time, Intent::Date],
            &Settings::default(),
            &alive,
        );
        assert_eq!(actual.action, expected.action);
        assert_eq!(calls.get(), 2);
    }

    #[test]
    fn encodes_query() {
        assert_eq!(url_encode("nasi goreng & es"), "nasi+goreng+%26+es");
        assert_eq!(url_encode("café"), "caf%C3%A9");
    }

    #[test]
    fn compound_commands() {
        let s = Settings::default();
        let all = |text: &str| match compound(text, &s) {
            Some(CompoundPlan::All(steps)) => Some(steps),
            _ => None,
        };
        assert_eq!(
            all("buka Spotify dan play music"),
            Some(vec![Intent::Open("spotify".into()), Intent::PlayPause])
        );
        assert_eq!(
            fuse(all("buka Spotify dan play music").unwrap()),
            vec![Intent::PlaySpotify(None)]
        );
        assert_eq!(
            fuse(all("open YouTube dan play video pertama").unwrap()),
            vec![Intent::Open("youtube".into()), Intent::PlayYouTube(None)]
        );
        assert_eq!(
            fuse(all("buka YouTube lalu putar video lofi").unwrap()),
            vec![Intent::PlayYouTube(Some("lofi".into()))]
        );
        assert_eq!(
            all("Buka Chrome, lalu naikkan volume."),
            Some(vec![Intent::Open("chrome".into()), Intent::VolumeUp(10)])
        );
        // 3+ langkah dengan kata sambung santai & pewarisan kata kerja "buka".
        assert_eq!(
            all("buka Chrome, Notepad, sama Spotify"),
            Some(vec![
                Intent::Open("chrome".into()),
                Intent::Open("notepad".into()),
                Intent::Open("spotify".into()),
            ])
        );
        assert_eq!(
            all("kecilkan volume 20 persen trus cek baterai sekalian buka YouTube"),
            Some(vec![
                Intent::VolumeDown(20),
                Intent::Battery,
                Intent::Open("youtube".into()),
            ])
        );
        assert_eq!(compound("buka Spotify", &s), None);
        // Koma dari pengenalan suara di sekitar kata pengisi bukan perintah majemuk.
        assert_eq!(compound("Oke, buka Chrome.", &s), None);
        assert_eq!(compound("Tolong, buka Chrome.", &s), None);
        assert_eq!(compound("Buka Chrome, ya.", &s), None);
        // Campuran langkah lokal + pertanyaan untuk AI.
        assert_eq!(
            compound("buka Spotify dan ceritakan lelucon", &s),
            Some(CompoundPlan::Mixed {
                local: vec![Intent::Open("spotify".into())],
                remainder: "ceritakan lelucon".into(),
            })
        );
        // Aksi berisiko bercampur bagian tak dikenal tidak dijalankan sebagian.
        assert_eq!(
            compound("matikan komputer lalu ceritakan lelucon", &s),
            Some(CompoundPlan::Unknown)
        );
        // Pertanyaan konseptual dengan kata "baterai"/"cuaca" tetap utuh ke AI.
        assert_eq!(
            compound("apa itu baterai dan panel surya", &s),
            Some(CompoundPlan::Unknown)
        );
        // Pencarian dengan "sama" tetap satu pencarian tunggal.
        assert_eq!(
            intent::parse("cari nasi goreng sama mie goreng", &s.commands),
            Intent::Search("nasi goreng sama mie goreng".into())
        );
    }

    #[test]
    fn maps_browsers_for_existing_window_focus() {
        let b = browser_exe;
        assert_eq!(b("chrome"), Some(("chrome.exe", "Google Chrome")));
        assert_eq!(b("google chrome"), Some(("chrome.exe", "Google Chrome")));
        assert_eq!(b("edge"), Some(("msedge.exe", "Microsoft Edge")));
        assert_eq!(b("firefox"), Some(("firefox.exe", "Firefox")));
        assert_eq!(b("youtube"), None);
        assert_eq!(b("notepad"), None);
    }

    #[test]
    fn risky_needs_yes() {
        let s = Settings::default();
        let ask = handle("matikan komputer", &s, None, &|| true);
        assert_eq!(ask.confirm, Some(Intent::Shutdown));
        assert!(ask.after.is_none());

        let no = handle("jangan", &s, Some(Intent::Shutdown), &|| true);
        assert!(no.after.is_none());

        let yes = handle("ya", &s, Some(Intent::Shutdown), &|| true);
        assert_eq!(yes.after, Some(Deferred::Shutdown));

        let mut custom = Settings::default();
        custom.commands.push(crate::settings::UserCommand {
            phrase: "bersihkan".into(),
            kind: crate::settings::CommandKind::Shell,
            target: "echo ok".into(),
        });
        let ask_shell = handle("bersihkan", &custom, None, &|| true);
        assert_eq!(ask_shell.confirm, Some(Intent::User(0)));
    }

    #[test]
    fn deferred_actions() {
        let s = Settings::default();
        assert_eq!(
            handle("kunci komputer", &s, None, &|| true).after,
            Some(Deferred::Lock)
        );
        assert_eq!(
            handle("matikan layar", &s, None, &|| true).confirm,
            Some(Intent::ScreenOff)
        );
        assert_eq!(
            handle("ya", &s, Some(Intent::ScreenOff), &|| true).after,
            Some(Deferred::ScreenOff)
        );
    }

    #[test]
    fn unmatched_sentences_are_guessed_locally() {
        let s = Settings::default();
        let o = handle("aduh berisik amat", &s, None, &|| true);
        assert!(!o.unknown);
        assert_eq!(o.action.as_deref(), Some("Volume −10"));
        assert!(o.guess.as_ref().is_some_and(|g| g.accepted));
        // "lagi dong" mengulang perintah terakhir tanpa AI.
        let again = handle("lagi dong", &s, None, &|| true);
        assert_eq!(again.action.as_deref(), Some("Volume −10"));
        // Pertanyaan bebas tetap ke AI; tebakannya dicatat tapi ditolak.
        let q = handle("apa ibukota mesir", &s, None, &|| true);
        assert!(q.unknown);
        assert!(q.guess.map_or(true, |g| !g.accepted));
        // Daya dari tebakan tetap minta "ya".
        let off = handle("udahan matiin laptopnya aja", &s, None, &|| true);
        assert!(off.after.is_none());
    }

    #[test]
    fn titles() {
        assert_eq!(title("google chrome"), "Google Chrome");
    }

    #[test]
    fn recognizes_spotify_targets() {
        assert!(is_spotify_target("spotify"));
        assert!(is_spotify_target("spotifai"));
        assert!(is_spotify_target("spotify music"));
        assert!(!is_spotify_target("chrome"));
    }

    #[test]
    fn keeps_brightness_when_whisper_splits_naikkan_as_naik_dan() {
        let s = Settings {
            language: "id".into(),
            ..Settings::default()
        };
        assert_eq!(
            intent::parse("Naik dan kecerahan 10", &s.commands),
            Intent::BrightnessUp(10)
        );
        // "kirim pesan ke Alvin" tanpa isi pesan -> minta isi pesan untuk Alvin, bukan suruh buka chat.
        let ask = handle("kirim pesan ke Alvin", &s, None, &|| true);
        assert!(ask.reply.contains("Alvin"));
        assert!(ask.reply.contains("Pesan apa"));
    }

    #[test]
    fn stop_alarm_ring_does_not_touch_scheduled_alarms() {
        let s = Settings {
            language: "id".into(),
            ..Settings::default()
        };
        let tok = crate::alarm::recent_stop_token();
        crate::alarm::clear_recently_stopped_if(tok);

        let single = handle("matikan alarmnya", &s, None, &|| true);
        assert!(!single.unknown);
        assert_eq!(single.action.as_deref(), Some("Alarm"));
        assert!(single.reply.contains("sedang berbunyi"));

        let combo = handle("matikan alarmnya dan cek alarm", &s, None, &|| true);
        assert!(!combo.unknown);
        assert!(combo.reply.contains("sedang berbunyi"));
    }

    #[test]
    fn compound_arrange_windows_parses_both_halves() {
        let s = Settings::default();
        assert_eq!(
            compound("Chrome kiri, Spotify kanan", &s),
            Some(CompoundPlan::All(vec![
                Intent::ArrangeWindow {
                    target: Some("chrome".into()),
                    slot: WindowSlot::Left,
                },
                Intent::ArrangeWindow {
                    target: Some("spotify".into()),
                    slot: WindowSlot::Right,
                },
            ]))
        );
    }
}
