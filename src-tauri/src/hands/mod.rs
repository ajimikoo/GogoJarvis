//! "Tangan" Jarvis: memahami perintah lalu menjalankannya di Windows.
//!
//! Urutan: tabel perintah pengguna → perintah bawaan (buka, cari, volume, layar, …).
//! Perintah yang tidak dikenali akan dijawab AI di tahap 4.

pub mod close;
pub mod intent;
pub mod system;

use chrono::{Datelike, Local, Timelike};

use crate::settings::{CommandKind, Settings};
use intent::Intent;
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

/// Jalankan perintah. `pending` = aksi berisiko yang sedang menunggu "ya".
pub fn handle(text: &str, settings: &Settings, pending: Option<Intent>) -> Outcome {
    let l = Lang(settings.language == "en");
    let intent = intent::parse(text, &settings.commands);
    log::info!("niat: “{text}” → {intent:?}");

    // Perintah majemuk: "buka Spotify dan putar musik" → dua langkah. Kalau ada langkah
    // yang tidak dikenal, seluruh kalimat diserahkan ke AI (bukan digabung jadi nama app).
    if pending.is_none() && !matches!(intent, Intent::User(_)) {
        if let Some(steps) = compound(text, settings) {
            return run_steps(steps, settings);
        }
    }

    if let Some(waiting) = pending {
        match intent {
            Intent::Yes => return run(waiting, settings, &l),
            Intent::No => return Outcome::say(l.t("Baik, dibatalkan.", "Okay, cancelled.")),
            _ => {}
        }
    }
    act(intent, settings)
}

/// Kata penyambung antar langkah.
const JOINERS: &[&str] = &[
    " dan ",
    " lalu ",
    " terus ",
    " kemudian ",
    " habis itu ",
    " setelah itu ",
    " and ",
    " then ",
    ", ",
];

/// `Some` hanya kalau kalimat terdiri dari 2+ langkah yang semuanya dikenal.
/// `Some(vec![])`-nya tidak pernah terjadi; kalimat satu langkah → `None`.
fn compound(text: &str, settings: &Settings) -> Option<Vec<Intent>> {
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
    let steps: Vec<Intent> = parts
        .iter()
        .map(|p| intent::parse(p, &settings.commands))
        .collect();
    if steps
        .iter()
        .any(|i| matches!(i, Intent::Unknown | Intent::Yes | Intent::No))
    {
        // Ada bagian yang tidak dikenal: tandai lewat `parse` utuh = Unknown agar ke AI.
        return Some(vec![Intent::Unknown]);
    }
    log::info!("langkah: {steps:?}");
    Some(steps)
}

fn run_steps(steps: Vec<Intent>, settings: &Settings) -> Outcome {
    let l = Lang(settings.language == "en");
    if steps == [Intent::Unknown] {
        return run(Intent::Unknown, settings, &l);
    }
    let mut total = Outcome::default();
    let (mut said, mut actions) = (Vec::new(), Vec::new());
    let mut opened = false;
    for intent in steps {
        // Beri waktu aplikasi yang baru dibuka sebelum tombol media dikirim.
        let media = matches!(
            intent,
            Intent::PlayPause | Intent::NextTrack | Intent::PrevTrack
        );
        if opened && media {
            std::thread::sleep(std::time::Duration::from_millis(3000));
        }
        opened = matches!(intent, Intent::Open(_));
        let o = act(intent, settings);
        said.push(o.reply);
        actions.extend(o.action);
        total.after = total.after.or(o.after);
        if o.confirm.is_some() {
            // Aksi berisiko menunggu "ya": hentikan di sini.
            total.confirm = o.confirm;
            break;
        }
    }
    total.reply = said.join(" ");
    total.action = (!actions.is_empty()).then(|| actions.join(" · "));
    total
}

/// Jalankan satu niat (juga dipakai tool calling AI). Aksi berisiko dijawab dengan pertanyaan.
pub fn act(intent: Intent, settings: &Settings) -> Outcome {
    let l = Lang(settings.language == "en");
    if intent.is_risky() {
        let question = match intent {
            Intent::Restart => l.t(
                "Yakin ingin me-restart komputer? Ucapkan “ya” untuk lanjut.",
                "Restart the computer? Say “yes” to continue.",
            ),
            Intent::Sleep => l.t(
                "Yakin ingin menidurkan komputer? Ucapkan “ya” untuk lanjut.",
                "Put the computer to sleep? Say “yes” to continue.",
            ),
            Intent::ScreenOff => l.t(
                "Matikan layar? Ucapkan “ya” untuk lanjut.",
                "Turn the screen off? Say “yes” to continue.",
            ),
            _ => l.t(
                "Yakin ingin mematikan komputer? Ucapkan “ya” untuk lanjut.",
                "Shut down the computer? Say “yes” to continue.",
            ),
        };
        return Outcome {
            reply: question.into(),
            confirm: Some(intent),
            ..Default::default()
        };
    }
    run(intent, settings, &l)
}

fn run(intent: Intent, settings: &Settings, l: &Lang) -> Outcome {
    match intent {
        Intent::User(i) => run_user(settings, i, l),
        Intent::Open(target) => open(&target, l),
        Intent::Close(target) => match close::close(&target) {
            Ok(label) => Outcome::say(format!("{} {label}.", l.t("Menutup", "Closing")))
                .with_action(format!("Tutup · {label}")),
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
            if l.0 {
                let (pm, h) = now.hour12();
                Outcome::say(format!("It's {h}:{:02} {}.", now.minute(), if pm { "PM" } else { "AM" }))
            } else {
                Outcome::say(format!("Sekarang jam {:02}.{:02}.", now.hour(), now.minute()))
            }
        }
        Intent::Date => Outcome::say(date_text(l.0)),
        Intent::VolumeUp => {
            system::press(Key::VolumeUp, 5);
            Outcome::say(l.t("Volume dinaikkan.", "Volume up.")).with_action("Volume +10")
        }
        Intent::VolumeDown => {
            system::press(Key::VolumeDown, 5);
            Outcome::say(l.t("Volume diturunkan.", "Volume down.")).with_action("Volume −10")
        }
        Intent::Mute => {
            system::press(Key::Mute, 1);
            Outcome::say(l.t("Suara dibisukan atau dinyalakan lagi.", "Mute toggled."))
        }
        Intent::PlayPause => {
            system::press(Key::PlayPause, 1);
            Outcome::say(l.t("Baik.", "Done.")).with_action("Putar / jeda")
        }
        Intent::NextTrack => {
            system::press(Key::Next, 1);
            Outcome::say(l.t("Lagu berikutnya.", "Next track."))
        }
        Intent::PrevTrack => {
            system::press(Key::Prev, 1);
            Outcome::say(l.t("Lagu sebelumnya.", "Previous track."))
        }
        Intent::ShowDesktop => {
            system::show_desktop();
            Outcome::say(l.t("Ini desktopnya.", "Here's the desktop."))
        }
        Intent::Screenshot => match system::screenshot() {
            Ok(()) => Outcome::say(l.t("Silakan pilih area layar.", "Select an area of the screen.")),
            Err(e) => Outcome::say(e),
        },
        Intent::ScreenOff => {
            Outcome::say(l.t("Mematikan layar.", "Turning the screen off.")).then(Deferred::ScreenOff)
        }
        Intent::Lock => Outcome::say(l.t("Mengunci komputer.", "Locking the computer.")).then(Deferred::Lock),
        Intent::Sleep => Outcome::say(l.t("Menidurkan komputer.", "Putting the computer to sleep.")).then(Deferred::Sleep),
        Intent::Shutdown => {
            Outcome::say(l.t("Mematikan komputer. Sampai jumpa.", "Shutting down. Goodbye.")).then(Deferred::Shutdown)
        }
        Intent::Restart => Outcome::say(l.t("Me-restart komputer.", "Restarting.")).then(Deferred::Restart),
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
    if let Some(target) = lookup(ALIASES, name) {
        if system::shell_open(target).is_ok() {
            return ok(&title(name));
        }
    }
    if let Some(app) = system::find_start_app(name) {
        if system::open_start_app(&app).is_ok() {
            return ok(&app.name);
        }
    }
    if let Some(url) = lookup(SITES, name) {
        if system::shell_open(url).is_ok() {
            return ok(&title(name));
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

fn date_text(en: bool) -> String {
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

fn url_encode(s: &str) -> String {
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
    fn encodes_query() {
        assert_eq!(url_encode("nasi goreng & es"), "nasi+goreng+%26+es");
        assert_eq!(url_encode("café"), "caf%C3%A9");
    }

    #[test]
    fn compound_commands() {
        let s = Settings::default();
        assert_eq!(
            compound("buka Spotify dan play music", &s),
            Some(vec![Intent::Open("spotify".into()), Intent::PlayPause])
        );
        assert_eq!(
            compound("Buka Chrome, lalu naikkan volume.", &s),
            Some(vec![Intent::Open("chrome".into()), Intent::VolumeUp])
        );
        assert_eq!(compound("buka Spotify", &s), None);
        // Koma dari pengenalan suara di sekitar kata pengisi bukan perintah majemuk.
        assert_eq!(compound("Oke, buka Chrome.", &s), None);
        assert_eq!(compound("Tolong, buka Chrome.", &s), None);
        assert_eq!(compound("Buka Chrome, ya.", &s), None);
        // Bagian yang tidak dikenal: seluruh kalimat ke AI, bukan jadi nama aplikasi.
        assert_eq!(
            compound("buka Spotify dan ceritakan lelucon", &s),
            Some(vec![Intent::Unknown])
        );
    }

    #[test]
    fn risky_needs_yes() {
        let s = Settings::default();
        let ask = handle("matikan komputer", &s, None);
        assert_eq!(ask.confirm, Some(Intent::Shutdown));
        assert!(ask.after.is_none());

        let no = handle("jangan", &s, Some(Intent::Shutdown));
        assert!(no.after.is_none());

        let yes = handle("ya", &s, Some(Intent::Shutdown));
        assert_eq!(yes.after, Some(Deferred::Shutdown));
    }

    #[test]
    fn deferred_actions() {
        let s = Settings::default();
        assert_eq!(
            handle("kunci komputer", &s, None).after,
            Some(Deferred::Lock)
        );
        assert_eq!(
            handle("matikan layar", &s, None).confirm,
            Some(Intent::ScreenOff)
        );
        assert_eq!(
            handle("ya", &s, Some(Intent::ScreenOff)).after,
            Some(Deferred::ScreenOff)
        );
    }

    #[test]
    fn titles() {
        assert_eq!(title("google chrome"), "Google Chrome");
    }
}
