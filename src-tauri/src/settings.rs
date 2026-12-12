//! Pengaturan Jarvis, disimpan sebagai TOML di `%APPDATA%\id.gogojarvis.app\config.toml`.

use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::PathBuf,
    sync::{Arc, Mutex, RwLock},
};
use tauri::{AppHandle, Manager};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum OverlayPosition {
    /// Pulau hitam di tepi atas layar (dynamic island), bisa jadi pemutar mini.
    Island,
    Top,
    Center,
    Bottom,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum IslandStyle {
    /// Menempel pada tepi atas layar dengan telinga cekung.
    #[default]
    Notch,
    /// Pil mengambang dengan keempat sudut membulat di tepi atas layar.
    Capsule,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum IslandPhysics {
    /// Pegas bergaya Apple dengan sedikit pantulan alami.
    #[default]
    Spring,
    /// Transisi eksponensial halus tanpa pantulan.
    Smooth,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum IslandMonitor {
    #[default]
    Primary,
    Secondary,
    FollowCursor,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum IslandVisibility {
    /// Selalu tampil di atas aplikasi normal/maximize (senyap saat siaga di layar penuh).
    #[default]
    Always,
    /// Ringkas menjadi garis tipis saat jendela di-maximize atau layar penuh.
    CollapseOnMaximize,
    /// Sembunyi saat ada aplikasi terbuka; muncul di desktop, saat dipanggil, atau saat ada notif/HUD.
    HideOnApp,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Acceleration {
    Auto,
    Cpu,
    Gpu,
}

/// Jenis target perintah buatan pengguna.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum CommandKind {
    /// Aplikasi, file, atau folder: dibuka seperti klik dua kali.
    App,
    /// Tautan web.
    Url,
    /// Perintah cmd yang dijalankan tanpa jendela.
    Shell,
}

/// Gaya bicara dan suara untuk satu wake word (Jarvis, Luna, …).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Persona {
    /// Kata panggilan, mis. "Jarvis" (dicocokkan dengan kata terakhir prefix).
    pub word: String,
    /// Kunci suara Piper; kosong = pakai pilihan suara umum.
    pub voice: String,
    /// Kecepatan bicara 50..=200 (persen).
    pub speed: u8,
    /// Gaya bicara yang ditambahkan ke instruksi AI.
    pub style: String,
}

impl Default for Persona {
    fn default() -> Self {
        Self {
            word: String::new(),
            voice: String::new(),
            speed: 100,
            style: String::new(),
        }
    }
}

pub fn default_personas() -> Vec<Persona> {
    let p = |word: &str, speed: u8, style: &str| Persona {
        word: word.into(),
        voice: String::new(),
        speed,
        style: style.into(),
    };
    vec![
        p(
            "Jarvis",
            100,
            "Tenang, sopan, sedikit formal seperti kepala pelayan, sesekali memanggil pengguna 'Bos'.",
        ),
        p(
            "Luna",
            105,
            "Ramah, lembut, dan membantu dengan bahasa santai tapi tetap ringkas.",
        ),
        p(
            "Alexa",
            100,
            "Sopan, jelas, dan to the point seperti asisten rumah yang efisien.",
        ),
    ]
}

/// Satu baris tabel perintah: ucapan → aksi.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct UserCommand {
    /// Ucapan setelah prefix, mis. "mode kerja" untuk "Jarvis, mode kerja".
    pub phrase: String,
    pub kind: CommandKind,
    /// Path aplikasi/folder, URL, atau baris perintah.
    pub target: String,
}

/// Nada dering alarm kustom yang ditambahkan pengguna.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CustomRingtone {
    pub id: String,
    pub name: String,
    pub path: String,
}

/// Alias kontak WhatsApp agar perintah suara langsung membuka nomor yang tepat.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ContactAlias {
    pub name: String,
    pub phone: String,
}

/// Normalisasi nomor telepon WhatsApp ke format digit internasional (mis. `0812-3456` → `628123456`).
pub fn normalize_whatsapp_phone(raw: &str) -> String {
    let digits: String = raw.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        return String::new();
    }
    if let Some(rest) = digits.strip_prefix("08") {
        format!("628{rest}")
    } else if let Some(rest) = digits.strip_prefix('0') {
        format!("62{rest}")
    } else {
        digits
    }
}

fn default_true() -> bool {
    true
}

/// Batas kamus kata/nama pengguna untuk pengenalan suara dan rapikan dikte (§3c).
pub const MAX_GLOSSARY_WORDS: usize = 100;
pub const MAX_GLOSSARY_CHARS: usize = 500;

/// Rapikan dan batasi daftar istilah/nama pengguna (`<= 100` entri, `<= 500` karakter gabung).
pub fn normalize_glossary(raw: &str) -> String {
    append_glossary_terms(Vec::new(), raw.split([',', ';', '\r', '\n'])).join(", ")
}

fn append_glossary_terms<'a>(
    mut out: Vec<String>,
    items: impl IntoIterator<Item = &'a str>,
) -> Vec<String> {
    let mut chars_used: usize =
        out.iter().map(|s| s.chars().count()).sum::<usize>() + out.len().saturating_sub(1) * 2;
    for raw in items {
        if out.len() >= MAX_GLOSSARY_WORDS {
            break;
        }
        let clean: String = raw
            .chars()
            .filter(|c| !c.is_control())
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if clean.is_empty() {
            continue;
        }
        let low = clean.to_lowercase();
        if out.iter().any(|existing| existing.to_lowercase() == low) {
            continue;
        }
        let sep = if out.is_empty() { 0 } else { 2 };
        let add_len = sep + clean.chars().count();
        if chars_used + add_len > MAX_GLOSSARY_CHARS {
            continue;
        }
        chars_used += add_len;
        out.push(clean);
    }
    out
}

/// Gabungan kamus manual dan nama kontak (jika diaktifkan), tetap tunduk pada batas §3c.
pub fn effective_glossary_terms(s: &Settings) -> Vec<String> {
    let terms = append_glossary_terms(Vec::new(), s.stt_glossary.split([',', ';', '\r', '\n']));
    if !s.stt_glossary_contacts {
        return terms;
    }
    append_glossary_terms(terms, s.contacts.iter().map(|c| c.name.as_str()))
}

/// Susun prompt STT dua bahasa sesuai §3c: mode `auto` hanya mengirim daftar istilah.
pub fn format_stt_prompt(s: &Settings) -> Option<String> {
    let terms = effective_glossary_terms(s);
    if terms.is_empty() {
        return None;
    }
    let list = terms.join(", ");
    Some(match s.language.as_str() {
        "id" => format!("Ejaan khusus: {list}"),
        "en" => format!("Custom spelling: {list}"),
        _ => list,
    })
}

/// Versi skema config.toml saat ini. Naikkan saat menambah migrasi di rom_toml.
pub const CONFIG_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Versi skema config.toml. Tanpa kunci ini config dianggap versi 0 (sebelum migrasi eksplisit).
    pub schema_version: u32,
    /// Aktifkan asisten suara Jarvis (wake word, shortcut bicara, dikte, suara).
    pub jarvis_enabled: bool,
    /// Sudah melewati jendela sambutan pertama kali (config lama dianggap sudah).
    #[serde(default = "default_true")]
    pub onboarding_done: bool,
    /// Aktifkan overlay Dynamic Island native di tepi atas layar.
    pub island_enabled: bool,
    /// Jalankan Jarvis saat Windows menyala (langsung ke tray).
    pub launch_at_startup: bool,
    /// Pintasan global untuk bicara, format plugin global-shortcut, mis. "Ctrl+Space".
    pub hotkey: String,
    /// Tidak dipakai lagi sejak overlay jadi pulau native di tepi atas layar; disimpan
    /// supaya config lama tetap terbaca.
    pub overlay_position: OverlayPosition,
    /// Pulau: bentuk fisik Dynamic Island ("notch" atau "capsule").
    pub island_style: IslandStyle,
    /// Pulau: jenis animasi ukuran ("spring" bergaya Apple atau "smooth").
    pub island_physics: IslandPhysics,
    /// Pulau: monitor target ("primary", "secondary", atau "follow_cursor").
    pub island_monitor: IslandMonitor,
    /// Pulau: tampilkan lagu yang sedang diputar (Spotify, YouTube, dll.) saat Jarvis diam.
    pub island_media: bool,
    /// Pulau: tampilkan lirik sinkron (opt-in via LRCLIB + cache lokal) saat memutar lagu.
    pub island_lyrics: bool,
    /// Pulau: tampilkan HUD volume singkat saat volume atau mute Windows berubah.
    pub island_volume_hud: bool,
    /// Pulau: tampilkan HUD perangkat keras (brightness, charger, baterai lemah, Bluetooth, Caps Lock).
    pub island_hardware_hud: bool,
    /// Pulau: tampilkan jam (HH:MM) di Dynamic Island saat siaga dan pemutar mini.
    pub island_clock: bool,
    /// Pulau: tampilkan ikon baterai melingkar (dengan petir saat cas) di Dynamic Island.
    pub island_battery: bool,
    /// Pulau: tampilkan indikator kamera/mikrofon langsung ketika aplikasi memakainya.
    pub island_privacy: bool,
    /// Pulau: sembunyikan Dynamic Island dari tangkapan layar dan perekam layar Windows.
    #[serde(default)]
    pub hide_from_capture: bool,
    pub meeting_mode_enabled: bool,
    /// Smart Call: tahan notifikasi & jeda musik otomatis saat panggilan berlangsung.
    #[serde(default = "default_true")]
    pub meeting_auto_dnd_pause: bool,
    /// Pulau: tampilkan halaman Pomodoro di Smart Stack dan izinkan sesinya.
    #[serde(default = "default_true")]
    pub pomodoro_enabled: bool,
    /// Pulau: tampilkan halaman Timer dan Stopwatch di Smart Stack.
    #[serde(default = "default_true")]
    pub island_timer: bool,
    /// Pulau: tampilkan sapaan Gogo saat aplikasi pertama dibuka.
    #[serde(default = "default_true")]
    pub island_greeting: bool,
    /// Pulau: aktifkan Drop Shelf seret-lepas file bergaya AirDrop.
    pub island_shelf: bool,
    /// Pulau: tampilkan halaman Hardware Monitor di Smart Stack.
    #[serde(default = "default_true")]
    pub island_hw_monitor: bool,
    /// Pulau: tampilkan pengingat jadwal rapat iCal yang akan datang di pulau.
    pub island_calendar: bool,
    /// Pomodoro: preset siklus fokus/istirahat ("15/3", "25/5", "50/10").
    pub pomodoro_preset: String,
    /// Pomodoro: tahan banner notifikasi di pulau selama sesi Fokus berlangsung.
    pub pomodoro_dnd: bool,
    /// Pomodoro: langsung lanjutkan fase istirahat/fokus berikutnya setelah chime.
    pub pomodoro_auto_next: bool,
    /// Pomodoro: putar chime lembut saat mulai dan pergantian fase Pomodoro.
    pub pomodoro_sound: bool,
    /// Pulau: tampilkan notifikasi Windows yang masuk di Dynamic Island.
    pub island_notifications: bool,
    /// Kehalusan animasi seluruh UI Dynamic Island (transisi, hover, kartu, maskot): 60 atau 30 fps.
    /// Saat siaga penuh tetap diam (0 fps) apa pun pilihannya.
    #[serde(alias = "island_fps")]
    pub mascot_fps: u8,
    /// Kurangi gerakan animasi aplikasi (Dynamic Island dan antarmuka WebView).
    /// Default mati agar animasi tetap aktif walau efek animasi Windows dimatikan.
    #[serde(default)]
    pub reduce_motion: bool,
    /// Maskot ekspresif: kedip acak, melirik kursor, goyang saat diklik, ikut jam, ngantuk.
    pub mascot_expressive: bool,
    /// Nama panggilan untuk sapaan maskot ("Siang, Kak!"); kosong = tanpa nama.
    pub nickname: String,
    /// Pulau: sembunyikan banner notifikasi bawaan Windows selama Jarvis berjalan.
    pub island_hide_windows_banner: bool,
    /// Pulau: kabari saat versi baru tersedia, sedang dipasang, dan selesai.
    pub island_update_notif: bool,
    /// Bacakan pesan chat yang masuk (WhatsApp, Discord, dll.) beserta nama pengirimnya.
    pub read_incoming_messages: bool,
    /// Nada dering alarm aktif: bawaan ("classic", "radar", "gentle", "digital", "morning")
    /// atau ID kustom ("custom:<id>").
    pub alarm_ringtone: String,
    /// Daftar file audio alarm yang ditambahkan sendiri oleh pengguna.
    pub alarm_custom_tones: Vec<CustomRingtone>,
    /// Daftar alias kontak + nomor WhatsApp untuk pengiriman pesan akurat.
    pub contacts: Vec<ContactAlias>,
    /// Dikte cepat: tahan pintasan di aplikasi mana pun untuk berbicara lalu tempel hasilnya.
    pub dictation_enabled: bool,
    /// Tombol yang ditahan untuk dikte cepat (mis. "RightCtrl", "Ctrl+Win", "RightAlt", "Pause", "F8").
    pub dictation_hotkey: String,
    /// Rapikan tanda baca & kapitalisasi hasil dikte dengan AI sebelum ditempel.
    pub dictation_cleanup: bool,
    /// Kamus istilah/nama pengguna untuk pengenalan suara dan rapikan dikte (§3c).
    #[serde(default)]
    pub stt_glossary: String,
    /// Otomatis ikutkan nama kontak ke kamus pengenalan suara.
    #[serde(default)]
    pub stt_glossary_contacts: bool,
    /// Sisakan garis yang bisa disorot saat jendela di-maximize atau masuk layar penuh.
    /// Dipertahankan untuk kompatibilitas konfigurasi lama; sumber utama kini `island_visibility`.
    pub island_fullscreen_line: bool,
    /// Perilaku visibilitas Dynamic Island saat membuka aplikasi.
    pub island_visibility: IslandVisibility,
    /// Kepekatan kaca 20..=90 (persen). Tidak dipakai lagi (gaya kaca sudah diganti pulau).
    pub glass_opacity: u8,
    /// Detik sebelum overlay hilang setelah Jarvis selesai bicara.
    pub hide_after_secs: u8,
    /// Prefix suara, mis. "Hey Jarvis" untuk "Hey Jarvis, buka Chrome", atau satu kata ("Alexa").
    pub prefix: String,
    /// BETA: pakai model Hey Jarvis v2 (LiveKit WakeWord) kalau prefix "Hey Jarvis".
    /// Default mati; model lama openWakeWord tetap dipakai.
    pub wake_v2: bool,
    /// ID mikrofon dari cpal; `None` = mikrofon default Windows.
    pub mic_device: Option<String>,
    /// Bahasa tampilan (Pengaturan, tray, pulau, pesan status): "en" atau "id". Bahasa
    /// STT, suara, dan AI tetap di `language`; ganti keduanya sekaligus lewat
    /// `set_primary_language`.
    pub ui_language: String,
    /// Tema Pengaturan: "system" (ikut Windows), "light", atau "dark".
    pub theme: String,
    /// Kode bahasa Whisper: "id", "en", atau "auto".
    pub language: String,
    /// Pengenalan suara: "auto" (Groq kalau ada key-nya, lalu Gemini, lalu Whisper lokal),
    /// "groq", "gemini", atau "local" (Whisper offline).
    pub stt: String,
    /// Model pengenalan suara lokal: "id" (khusus Indonesia, ~264 MB) atau "turbo" (Multibahasa, ~574 MB).
    pub whisper_model: String,
    pub acceleration: Acceleration,
    /// 1..=10, makin tinggi makin mudah mendeteksi suara.
    pub sensitivity: u8,
    /// Jarvis membalas dengan suara Piper (kalau suaranya sudah diunduh).
    pub voice_enabled: bool,
    /// Mesin suara: "auto" (suara Windows untuk Bahasa Indonesia, Piper untuk English),
    /// "windows", atau "piper".
    pub tts: String,
    /// Kunci suara Piper, mis. "voice-id" (lihat ear::models::VOICES). Juga menentukan
    /// bahasa suara Windows.
    pub voice: String,
    /// Kecepatan bicara 50..=200 (persen).
    pub voice_speed: u8,
    /// Volume suara 0..=100.
    pub voice_volume: u8,
    /// Bunyi "ting" pendek saat Jarvis mulai mendengar (wake word atau pintasan).
    pub chime_enabled: bool,
    /// Potong Jarvis dengan wake word saat dia sedang bicara (peredam gema membersihkan
    /// suara Jarvis sendiri dari mikrofon).
    pub voice_barge_in: bool,
    /// Tabel perintah buatan pengguna, dicek sebelum perintah bawaan.
    pub commands: Vec<UserCommand>,
    /// Penyedia AI: "none", "gemini", atau "groq" (OpenRouter dan Ollama sudah dihapus: pengaturan lama jadi "none"). API key ada di Credential Manager.
    pub ai_provider: String,
    /// Nama model; kosong = model bawaan penyedia.
    pub ai_model: String,
    /// Simpan percakapan di tab Riwayat.
    pub history_enabled: bool,
    /// Unduh dan pasang versi baru otomatis saat Jarvis sedang diam.
    pub auto_update: bool,
    /// Ingat fakta kecil tentang pengguna (nama, lagu favorit) di facts.json.
    pub memory_enabled: bool,
    /// Kalau AI tidak tersedia (tanpa API key, kuota habis, offline), jawab pertanyaan
    /// dengan ringkasan Wikipedia.
    pub offline_fallback: bool,
    /// Folder musik lokal; kosong = folder Music milik pengguna.
    pub music_dir: String,
    /// Bacakan briefing pagi sekali sehari (05.00–10.59) saat PC dipakai.
    pub briefing_auto: bool,
    /// Kota untuk cuaca briefing, mis. "Bandung". Kosong = tanpa cuaca.
    pub briefing_city: String,
    /// Alamat iCal (.ics) rahasia dari Google Calendar/Outlook untuk jadwal hari ini.
    pub briefing_calendar: String,
    /// Sertakan 3 judul berita teratas (Google News RSS).
    pub briefing_news: bool,
    /// Gaya bicara dan suara berbeda untuk tiap wake word.
    pub persona_enabled: bool,
    pub personas: Vec<Persona>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            schema_version: CONFIG_SCHEMA_VERSION,
            jarvis_enabled: false,
            onboarding_done: false,
            island_enabled: true,
            launch_at_startup: true,
            hotkey: "Ctrl+Space".into(),
            overlay_position: OverlayPosition::Island,
            island_style: IslandStyle::Capsule,
            island_physics: IslandPhysics::Spring,
            island_monitor: IslandMonitor::Primary,
            island_media: true,
            island_lyrics: false,
            island_volume_hud: true,
            island_hardware_hud: true,
            island_clock: true,
            island_battery: false,
            island_privacy: true,
            hide_from_capture: false,
            meeting_mode_enabled: true,
            meeting_auto_dnd_pause: true,
            pomodoro_enabled: true,
            island_timer: true,
            island_greeting: true,
            island_shelf: true,
            island_hw_monitor: true,
            island_calendar: true,
            pomodoro_preset: "25/5".into(),
            pomodoro_dnd: true,
            pomodoro_auto_next: true,
            pomodoro_sound: true,
            island_notifications: true,
            mascot_fps: 60,
            reduce_motion: false,
            mascot_expressive: true,
            nickname: String::new(),
            island_hide_windows_banner: true,
            island_update_notif: true,
            read_incoming_messages: false,
            alarm_ringtone: "classic".into(),
            alarm_custom_tones: Vec::new(),
            contacts: Vec::new(),
            dictation_enabled: true,
            dictation_hotkey: "RightCtrl".into(),
            dictation_cleanup: false,
            stt_glossary: String::new(),
            stt_glossary_contacts: false,
            island_fullscreen_line: true,
            island_visibility: IslandVisibility::CollapseOnMaximize,
            glass_opacity: 40,
            hide_after_secs: 4,
            prefix: "Hey Jarvis".into(),
            wake_v2: false,
            mic_device: None,
            ui_language: "en".into(),
            theme: "system".into(),
            language: "en".into(),
            stt: "auto".into(),
            whisper_model: "id".into(),
            acceleration: Acceleration::Auto,
            sensitivity: 6,
            voice_enabled: true,
            tts: "windows".into(),
            voice: "voice-en-us".into(),
            voice_speed: 100,
            voice_volume: 80,
            chime_enabled: true,
            voice_barge_in: true,
            commands: Vec::new(),
            ai_provider: "none".into(),
            ai_model: String::new(),
            history_enabled: true,
            auto_update: false,
            memory_enabled: true,
            offline_fallback: true,
            music_dir: String::new(),
            briefing_auto: false,
            briefing_city: String::new(),
            briefing_calendar: String::new(),
            briefing_news: true,
            persona_enabled: true,
            personas: default_personas(),
        }
    }
}

impl Settings {
    pub fn with_patch(
        &self,
        patch: serde_json::Map<String, serde_json::Value>,
    ) -> Result<Self, String> {
        let has_vis = patch.contains_key("island_visibility");
        let has_line = patch.contains_key("island_fullscreen_line");
        // Bahasa utama lewat patch: suara dan STT ikut, kecuali patch menyebutnya sendiri.
        let primary = patch
            .get("ui_language")
            .and_then(|v| v.as_str())
            .filter(|_| !patch.contains_key("language") && !patch.contains_key("voice"))
            .map(str::to_owned);
        let mut value = serde_json::to_value(self).map_err(|e| e.to_string())?;
        value
            .as_object_mut()
            .expect("Settings serializes as an object")
            .extend(patch);
        let mut next = serde_json::from_value::<Self>(value)
            .map(Self::sanitized)
            .map_err(|e| e.to_string())?;
        if let Some(lang) = primary {
            next.set_primary_language(&lang);
        }
        if has_vis && !has_line {
            next.island_fullscreen_line =
                next.island_visibility == IslandVisibility::CollapseOnMaximize;
        } else if has_line && !has_vis {
            next.island_visibility = if next.island_fullscreen_line {
                IslandVisibility::CollapseOnMaximize
            } else {
                IslandVisibility::Always
            };
        }
        Ok(next)
    }

    /// Baca konfigurasi TOML sekaligus migrasi opsi lama `island_fullscreen_line`.
    pub fn from_toml(raw: &str) -> Option<Self> {
        let table = toml::from_str::<toml::Table>(raw).ok();
        let has = |key: &str| table.as_ref().is_some_and(|t| t.contains_key(key));
        let has_vis = has("island_visibility");
        let mut parsed = toml::from_str::<Self>(raw).ok()?;
        // Migrasi lama hanya untuk config yang belum bertanda versi; config v1+ sudah lengkap.
        let legacy = !has("schema_version") || parsed.schema_version < 1;
        // Config sebelum v1.0 tidak punya `ui_language` dan memakai "id" bila `language` kosong.
        // Pengguna lama tetap melihat bahasa yang selama ini mereka pakai.
        if legacy && !has("language") {
            parsed.language = "id".into();
        }
        // Config lama tanpa `voice` memakai suara Indonesia; default baru (en-us) hanya untuk instalasi baru.
        if legacy && !has("voice") && parsed.language == "id" {
            parsed.voice = "voice-id".into();
        }
        if legacy && !has("jarvis_enabled") {
            parsed.jarvis_enabled = true;
        }
        if legacy && !has("ui_language") {
            parsed.ui_language = (if parsed.language == "id" { "id" } else { "en" }).into();
        }
        if legacy && !has_vis {
            parsed.island_visibility = if parsed.island_fullscreen_line {
                IslandVisibility::CollapseOnMaximize
            } else {
                IslandVisibility::Always
            };
        } else {
            parsed.island_fullscreen_line =
                parsed.island_visibility == IslandVisibility::CollapseOnMaximize;
        }
        Some(parsed.sanitized())
    }

    pub fn sanitized(mut self) -> Self {
        self.schema_version = self.schema_version.max(CONFIG_SCHEMA_VERSION);
        self.glass_opacity = self.glass_opacity.clamp(20, 90);
        self.hide_after_secs = self.hide_after_secs.clamp(1, 30);
        match self.mascot_fps {
            30 | 60 => {}
            15 => self.mascot_fps = 30,
            _ => self.mascot_fps = 60,
        }
        self.nickname = self.nickname.trim().chars().take(24).collect();
        if !matches!(self.pomodoro_preset.as_str(), "15/3" | "25/5" | "50/10") {
            self.pomodoro_preset = "25/5".into();
        }
        self.sensitivity = self.sensitivity.clamp(1, 10);
        if !matches!(self.language.as_str(), "id" | "en" | "auto") {
            self.language = Settings::default().language;
        }
        if !matches!(self.ui_language.as_str(), "en" | "id") {
            self.ui_language = Settings::default().ui_language;
        }
        if !matches!(self.theme.as_str(), "system" | "light" | "dark") {
            self.theme = Settings::default().theme;
        }
        // Versi lama: "cloud" = Groq saja; sekarang "auto" juga bisa memakai key Gemini.
        if !matches!(self.stt.as_str(), "auto" | "groq" | "gemini" | "local") {
            self.stt = "auto".into();
        }
        match self.whisper_model.as_str() {
            "id" | "turbo" => {}
            "small" => self.whisper_model = "turbo".into(),
            _ => self.whisper_model = "id".into(),
        }
        if self.prefix.trim().is_empty() {
            self.prefix = "Hey Jarvis".into();
        }
        self.voice_speed = self.voice_speed.clamp(50, 200);
        self.voice_volume = self.voice_volume.min(100);
        if !matches!(self.tts.as_str(), "auto" | "windows" | "piper") {
            self.tts = "windows".into();
        }
        if !self.voice.starts_with("voice-") {
            self.voice = Settings::default().voice;
        }
        if !matches!(self.ai_provider.as_str(), "none" | "gemini" | "groq") {
            self.ai_provider = "none".into();
        }
        self.ai_model = self.ai_model.trim().to_string();
        self.commands
            .retain(|c| !c.phrase.trim().is_empty() && !c.target.trim().is_empty());
        if self.hotkey.trim().is_empty() {
            self.hotkey = Settings::default().hotkey;
        }
        self.dictation_hotkey = crate::dictate::normalize_spec(&self.dictation_hotkey)
            .unwrap_or_else(|| Settings::default().dictation_hotkey);
        self.stt_glossary = normalize_glossary(&self.stt_glossary);
        self.music_dir = self.music_dir.trim().to_string();
        self.briefing_city = self.briefing_city.trim().to_string();
        self.briefing_calendar = self.briefing_calendar.trim().to_string();
        if !self.briefing_calendar.is_empty() && !self.briefing_calendar.starts_with("https://") {
            // webcal:// dari Google/Outlook sama saja dengan https://; tolak http:// tak terenkripsi.
            self.briefing_calendar = match self.briefing_calendar.strip_prefix("webcal://") {
                Some(rest) if !rest.is_empty() => format!("https://{rest}"),
                _ => String::new(),
            };
        }
        let existing = std::mem::take(&mut self.personas);
        // Pertahankan hanya persona wake word aktif sesuai urutan & casing default_personas(),
        // hapus entri usang/yatim maupun duplikat, sambil menjaga kustomisasi pengguna.
        let mut clean_personas = Vec::new();
        for mut preset in default_personas() {
            if let Some(mut custom) = existing
                .iter()
                .find(|p| p.word.trim().eq_ignore_ascii_case(&preset.word))
                .cloned()
            {
                custom.word = preset.word;
                custom.speed = custom.speed.clamp(50, 200);
                custom.style = custom.style.trim().chars().take(400).collect();
                custom.voice = custom.voice.trim().to_string();
                if !custom.voice.is_empty()
                    && !crate::ear::models::VOICES
                        .iter()
                        .any(|v| v.key == custom.voice)
                {
                    custom.voice.clear();
                }
                clean_personas.push(custom);
            } else {
                preset.speed = preset.speed.clamp(50, 200);
                clean_personas.push(preset);
            }
        }
        self.personas = clean_personas;
        let mut seen_tone_ids = std::collections::HashSet::new();
        self.alarm_custom_tones.retain_mut(|t| {
            t.id = t.id.trim().to_string();
            t.path = t.path.trim().to_string();
            if t.id.is_empty()
                || !is_allowed_ringtone_path(&t.path)
                || !seen_tone_ids.insert(t.id.clone())
            {
                return false;
            }
            t.name = t.name.trim().chars().take(80).collect();
            if t.name.is_empty() {
                t.name = "Nada kustom".into();
            }
            true
        });
        let valid_ringtone = matches!(
            self.alarm_ringtone.as_str(),
            "classic" | "radar" | "gentle" | "digital" | "morning"
        ) || self
            .alarm_ringtone
            .strip_prefix("custom:")
            .is_some_and(|id| self.alarm_custom_tones.iter().any(|t| t.id == id));
        if !valid_ringtone {
            self.alarm_ringtone = "classic".into();
        }
        for c in &mut self.contacts {
            c.name = c.name.trim().chars().take(64).collect();
            c.phone = normalize_whatsapp_phone(&c.phone);
        }
        self.contacts
            .retain(|c| !c.name.is_empty() && (8..=15).contains(&c.phone.len()));
        self
    }

    /// Ganti bahasa utama: tampilan, bahasa suara/AI, dan suara balasan sekaligus.
    /// STT "auto" tidak ditimpa (pilihan lanjutan di Mic & Dictation). Ke Indonesia, suara
    /// selalu `voice-id` (balasan Indonesia tidak cocok dengan suara Inggris). Ke Inggris,
    /// suara Inggris yang sudah dipilih (mis. `voice-en-gb`) dipertahankan; hanya `voice-id`
    /// yang diganti ke `voice-en-us`.
    pub fn set_primary_language(&mut self, lang: &str) {
        let lang = if lang == "id" { "id" } else { "en" };
        self.ui_language = lang.into();
        if self.language != "auto" {
            self.language = lang.into();
        }
        if lang == "id" {
            self.voice = "voice-id".into();
        } else if self.voice == "voice-id" {
            self.voice = "voice-en-us".into();
        }
    }

    /// Persona untuk prefix yang sedang dipakai ("Hey Jarvis" → persona "Jarvis").
    pub fn persona(&self) -> Option<&Persona> {
        if !self.persona_enabled {
            return None;
        }
        let word = self.prefix.split_whitespace().last()?;
        self.personas
            .iter()
            .find(|p| p.word.eq_ignore_ascii_case(word))
    }

    /// Pengaturan suara setelah persona diterapkan (suara dan kecepatan).
    pub fn with_persona_voice(mut self) -> Self {
        if let Some(p) = self.persona().cloned() {
            if !p.voice.is_empty() {
                self.voice = p.voice;
            }
            // Kecepatan persona relatif terhadap kecepatan umum (100% = sama).
            let speed = self.voice_speed as u32 * p.speed as u32 / 100;
            self.voice_speed = speed.clamp(50, 200) as u8;
        }
        self
    }
}

pub struct SettingsStore {
    path: PathBuf,
    current: RwLock<Arc<Settings>>,
    write_lock: Mutex<()>,
}

impl SettingsStore {
    pub fn load(app: &AppHandle) -> Self {
        let dir = app
            .path()
            .app_config_dir()
            .unwrap_or_else(|_| std::env::temp_dir().join("gogojarvis"));
        let path = dir.join("config.toml");
        let current = fs::read_to_string(&path)
            .ok()
            .and_then(|s| Settings::from_toml(&s))
            .unwrap_or_default()
            .sanitized();
        crate::memory::configure(current.memory_enabled);
        crate::i18n::set_ui_language(&current.ui_language);
        Self {
            path,
            current: RwLock::new(Arc::new(current)),
            write_lock: Mutex::new(()),
        }
    }

    pub fn get(&self) -> Settings {
        self.snapshot().as_ref().clone()
    }

    /// Salinan murah untuk jalur panas: hanya menaikkan reference count, tanpa clone field.
    pub fn snapshot(&self) -> Arc<Settings> {
        self.current
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    pub fn set(&self, settings: Settings) -> Result<Settings, String> {
        let _guard = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.write_sanitized(settings)
    }

    pub fn update(&self, mutate: impl FnOnce(&mut Settings)) -> Result<Settings, String> {
        let _guard = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut next = self.get();
        mutate(&mut next);
        self.write_sanitized(next)
    }

    /// Hold the write lock across reading, validation, persistence, and dependent side effects.
    pub fn edit<T>(
        &self,
        edit: impl FnOnce(&Settings, &dyn Fn(Settings) -> Result<Settings, String>) -> Result<T, String>,
    ) -> Result<T, String> {
        let _guard = self.write_lock.lock().unwrap_or_else(|e| e.into_inner());
        edit(&self.get(), &|next| self.write_sanitized(next))
    }

    fn write_sanitized(&self, settings: Settings) -> Result<Settings, String> {
        let settings = settings.sanitized();
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir).map_err(|e| {
                crate::i18n::trf("settings_dir_failed", &[("detail", &e.to_string())])
            })?;
        }
        let text = toml::to_string_pretty(&settings).map_err(|e| e.to_string())?;
        let tmp = self.path.with_extension("toml.tmp");
        let save_err = |e: std::io::Error| {
            crate::i18n::trf("settings_save_failed", &[("detail", &e.to_string())])
        };
        fs::write(&tmp, text).map_err(save_err)?;
        fs::rename(&tmp, &self.path).map_err(save_err)?;
        let mut current = self.current.write().unwrap_or_else(|e| e.into_inner());
        crate::memory::configure(settings.memory_enabled);
        crate::i18n::set_ui_language(&settings.ui_language);
        *current = Arc::new(settings.clone());
        Ok(settings)
    }
}

fn is_allowed_ringtone_path(raw: &str) -> bool {
    let p = std::path::Path::new(raw);
    if raw.is_empty()
        || raw.starts_with("\\\\")
        || !p.is_absolute()
        || p.components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return false;
    }
    let ext_ok = p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        matches!(
            e.to_ascii_lowercase().as_str(),
            "wav" | "mp3" | "m4a" | "wma"
        )
    });
    if !ext_ok {
        return false;
    }
    let root = crate::commands::ringtones_dir();
    if let (Ok(file), Ok(dir)) = (std::fs::canonicalize(p), std::fs::canonicalize(&root)) {
        file.starts_with(dir)
    } else {
        p.starts_with(&root)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_patches_keep_prior_changes() {
        let settings = Settings::default()
            .with_patch(
                serde_json::from_value(serde_json::json!({"voice_enabled": false})).unwrap(),
            )
            .unwrap()
            .with_patch(
                serde_json::from_value(serde_json::json!({"history_enabled": false})).unwrap(),
            )
            .unwrap();
        assert!(!settings.voice_enabled);
        assert!(!settings.history_enabled);
    }

    #[test]
    fn fullscreen_line_defaults_on_and_preserves_explicit_choice() {
        let old: Settings = toml::from_str("island_media = false").unwrap();
        assert!(old.island_fullscreen_line);
        let disabled: Settings = toml::from_str("island_fullscreen_line = false").unwrap();
        assert!(!disabled.island_fullscreen_line);
    }

    #[test]
    fn normalizes_whatsapp_phone_and_defaults_new_options() {
        assert_eq!(normalize_whatsapp_phone("0812-3456-7890"), "6281234567890");
        assert_eq!(
            normalize_whatsapp_phone("+62 857 1234 5678"),
            "6285712345678"
        );
        assert_eq!(normalize_whatsapp_phone("abc"), "");
        let def = Settings::default();
        assert!(!def.jarvis_enabled);
        assert!(def.island_enabled);
        assert!(def.island_clock);
        assert!(!def.island_battery);
        assert!(def.island_privacy);
        assert!(!def.hide_from_capture);
        assert!(!def.reduce_motion);
        assert!(def.island_hardware_hud);
        assert!(def.island_shelf);
        assert!(def.island_hw_monitor);
        assert!(def.island_calendar);
        assert_eq!(def.pomodoro_preset, "25/5");
        assert!(def.pomodoro_dnd);
        assert!(def.pomodoro_auto_next);
        assert!(def.pomodoro_sound);
        assert_eq!(def.island_physics, IslandPhysics::Spring);
        assert_eq!(def.island_monitor, IslandMonitor::Primary);
        assert!(!def.read_incoming_messages);
        assert!(def.island_update_notif);
        assert_eq!(def.alarm_ringtone, "classic");
        assert_eq!(def.island_style, IslandStyle::Capsule);
        assert!(def.dictation_enabled);
        assert_eq!(def.dictation_hotkey, "RightCtrl");
        assert!(!def.dictation_cleanup);
        assert!(def.stt_glossary.is_empty());
        assert!(!def.stt_glossary_contacts);
    }

    #[test]
    fn stt_glossary_normalizes_caps_and_bilingual_prompt() {
        let mut s = Settings::default();
        s.stt_glossary = "  Budi ,  gogojarvis\nbudi,   Rust   ".into();
        s.stt_glossary_contacts = true;
        s.contacts.push(ContactAlias {
            name: "Alvin".into(),
            phone: "62812345".into(),
        });
        s.language = "id".into();
        let clean = s.clone().sanitized();
        assert_eq!(clean.stt_glossary, "Budi, gogojarvis, Rust");
        assert_eq!(
            format_stt_prompt(&clean).as_deref(),
            Some("Ejaan khusus: Budi, gogojarvis, Rust, Alvin")
        );

        let mut en_s = clean.clone();
        en_s.language = "en".into();
        en_s.stt_glossary_contacts = false;
        assert_eq!(
            format_stt_prompt(&en_s).as_deref(),
            Some("Custom spelling: Budi, gogojarvis, Rust")
        );

        let mut auto_s = en_s.clone();
        auto_s.language = "auto".into();
        assert_eq!(
            format_stt_prompt(&auto_s).as_deref(),
            Some("Budi, gogojarvis, Rust")
        );

        let many: Vec<String> = (1..=140).map(|i| format!("w{i}")).collect();
        let capped = normalize_glossary(&many.join(", "));
        assert!(capped.chars().count() <= MAX_GLOSSARY_CHARS);
        assert!(capped.split(", ").count() <= MAX_GLOSSARY_WORDS);
    }

    #[test]
    fn island_style_and_dictation_hotkey_sanitize_properly() {
        let parsed: Settings =
            toml::from_str("island_style = \"capsule\"\ndictation_hotkey = \"ctrl + win\"")
                .unwrap();
        let clean = parsed.sanitized();
        assert_eq!(clean.island_style, IslandStyle::Capsule);
        assert_eq!(clean.dictation_hotkey, "Ctrl+Win");

        let fallback = toml::from_str::<Settings>("dictation_hotkey = \"invalid-xyz\"")
            .unwrap()
            .sanitized();
        assert_eq!(fallback.dictation_hotkey, "RightCtrl");
    }

    #[test]
    fn island_visibility_migrates_legacy_fullscreen_line_and_syncs_patch() {
        let legacy_off = Settings::from_toml("island_fullscreen_line = false").unwrap();
        assert_eq!(legacy_off.island_visibility, IslandVisibility::Always);
        assert!(!legacy_off.island_fullscreen_line);

        let legacy_on = Settings::from_toml("island_media = true").unwrap();
        assert_eq!(
            legacy_on.island_visibility,
            IslandVisibility::CollapseOnMaximize
        );
        assert!(legacy_on.island_fullscreen_line);

        let hide = Settings::from_toml("island_visibility = \"hide_on_app\"").unwrap();
        assert_eq!(hide.island_visibility, IslandVisibility::HideOnApp);
        assert!(!hide.island_fullscreen_line);

        let patched = Settings::default()
            .with_patch(
                serde_json::from_value(serde_json::json!({"island_visibility": "hide_on_app"}))
                    .unwrap(),
            )
            .unwrap();
        assert_eq!(patched.island_visibility, IslandVisibility::HideOnApp);
        assert!(!patched.island_fullscreen_line);
    }

    #[test]
    fn personas_drop_legacy_dedupe_order_and_validate_voice() {
        let legacy = Settings {
            personas: vec![
                Persona {
                    word: "Friday".into(),
                    voice: "voice-en-us".into(),
                    speed: 110,
                    style: "Ceria".into(),
                },
                Persona {
                    word: "Nova".into(),
                    voice: String::new(),
                    speed: 115,
                    style: "Lugas".into(),
                },
                Persona {
                    word: "Atlas".into(),
                    voice: String::new(),
                    speed: 100,
                    style: "Tegas".into(),
                },
                Persona {
                    word: "Wok".into(),
                    voice: String::new(),
                    speed: 110,
                    style: "Santai".into(),
                },
                Persona {
                    word: "Hey Mycroft".into(),
                    voice: String::new(),
                    speed: 100,
                    style: "Analitis".into(),
                },
                Persona {
                    word: "Rhasspy".into(),
                    voice: String::new(),
                    speed: 100,
                    style: "Praktis".into(),
                },
                Persona {
                    word: "  alexa ".into(),
                    voice: "voice-tidak-ada".into(),
                    speed: 120,
                    style: "  Singkat dan ramah  ".into(),
                },
                Persona {
                    word: "jarvis".into(),
                    voice: "voice-en-gb".into(),
                    speed: 95,
                    style: "Formal elegan".into(),
                },
                Persona {
                    word: "JARVIS".into(),
                    voice: "voice-id".into(),
                    speed: 150,
                    style: "Duplikat harus diabaikan".into(),
                },
                Persona {
                    word: "Luna".into(),
                    voice: "voice-id".into(),
                    speed: 250,
                    style: "Lembut".into(),
                },
            ],
            ..Settings::default()
        };

        let clean = legacy.sanitized();
        let words: Vec<&str> = clean.personas.iter().map(|p| p.word.as_str()).collect();
        assert_eq!(words, vec!["Jarvis", "Luna", "Alexa"]);

        assert_eq!(clean.personas[0].voice, "voice-en-gb");
        assert_eq!(clean.personas[0].speed, 95);
        assert_eq!(clean.personas[0].style, "Formal elegan");

        assert_eq!(clean.personas[1].voice, "voice-id");
        assert_eq!(clean.personas[1].speed, 200);
        assert_eq!(clean.personas[1].style, "Lembut");

        assert_eq!(clean.personas[2].voice, "");
        assert_eq!(clean.personas[2].speed, 120);
        assert_eq!(clean.personas[2].style, "Singkat dan ramah");

        let reset = clean
            .with_patch(serde_json::from_value(serde_json::json!({"personas": []})).unwrap())
            .unwrap();
        assert_eq!(reset.personas, default_personas());
    }

    #[test]
    fn sanitizes_calendar_scheme_and_ringtone_paths() {
        let valid_tone = crate::commands::ringtones_dir()
            .join("t123.wav")
            .to_string_lossy()
            .into_owned();
        let s = Settings {
            briefing_calendar: "http://example.com/cal.ics".into(),
            alarm_custom_tones: vec![
                CustomRingtone {
                    id: "bad_outside".into(),
                    name: "Outside".into(),
                    path: r"C:\Windows\Media\chimes.wav".into(),
                },
                CustomRingtone {
                    id: "bad_unc".into(),
                    name: "UNC".into(),
                    path: r"\\evil\share\tone.wav".into(),
                },
                CustomRingtone {
                    id: "good".into(),
                    name: "Good".into(),
                    path: valid_tone.clone(),
                },
            ],
            alarm_ringtone: "custom:bad_outside".into(),
            ..Settings::default()
        }
        .sanitized();
        assert!(s.briefing_calendar.is_empty());
        assert_eq!(s.alarm_custom_tones.len(), 1);
        assert_eq!(s.alarm_custom_tones[0].id, "good");
        assert_eq!(s.alarm_custom_tones[0].path, valid_tone);
        assert_eq!(s.alarm_ringtone, "classic");

        let webcal = Settings {
            briefing_calendar: "webcal://example.com/cal.ics".into(),
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(webcal.briefing_calendar, "https://example.com/cal.ics");
    }

    #[test]
    fn fresh_install_starts_in_english_with_system_theme() {
        let s = Settings::default();
        assert_eq!(
            (
                s.ui_language.as_str(),
                s.language.as_str(),
                s.voice.as_str(),
                s.theme.as_str()
            ),
            ("en", "en", "voice-en-us", "system")
        );
    }

    #[test]
    fn old_config_keeps_its_language_when_ui_language_is_missing() {
        let indonesian = Settings::from_toml("language = \"id\"\nvoice = \"voice-id\"").unwrap();
        assert_eq!(
            (
                indonesian.ui_language.as_str(),
                indonesian.language.as_str()
            ),
            ("id", "id")
        );
        let english = Settings::from_toml("language = \"en\"\nvoice = \"voice-en-gb\"").unwrap();
        assert_eq!(
            (english.ui_language.as_str(), english.voice.as_str()),
            ("en", "voice-en-gb")
        );
        // `language = "id"` tanpa `voice` (config lama) tetap memakai suara Indonesia.
        let no_voice = Settings::from_toml("language = \"id\"").unwrap();
        assert_eq!(no_voice.voice, "voice-id");
        let auto = Settings::from_toml("language = \"auto\"").unwrap();
        assert_eq!(
            (auto.ui_language.as_str(), auto.language.as_str()),
            ("en", "auto")
        );
        // Config lama tanpa `language` sama sekali dulu berarti Indonesia.
        let bare = Settings::from_toml("island_media = false").unwrap();
        assert_eq!(
            (
                bare.ui_language.as_str(),
                bare.language.as_str(),
                bare.voice.as_str()
            ),
            ("id", "id", "voice-id")
        );
        // Pilihan eksplisit yang sudah tersimpan tidak ditimpa migrasi.
        let saved = Settings::from_toml("ui_language = \"en\"\nlanguage = \"id\"").unwrap();
        assert_eq!(
            (saved.ui_language.as_str(), saved.language.as_str()),
            ("en", "id")
        );
    }

    #[test]
    fn primary_language_moves_ui_speech_and_voice_together() {
        let mut s = Settings::default();
        s.set_primary_language("id");
        assert_eq!(
            (
                s.ui_language.as_str(),
                s.language.as_str(),
                s.voice.as_str()
            ),
            ("id", "id", "voice-id")
        );
        s.set_primary_language("en");
        assert_eq!(
            (
                s.ui_language.as_str(),
                s.language.as_str(),
                s.voice.as_str()
            ),
            ("en", "en", "voice-en-us")
        );
        // Suara Inggris pilihan sendiri dan STT "auto" tidak ikut ditimpa.
        s.voice = "voice-en-gb".into();
        s.language = "auto".into();
        s.set_primary_language("id");
        assert_eq!(
            (s.language.as_str(), s.voice.as_str()),
            ("auto", "voice-id")
        );
        s.voice = "voice-en-gb".into();
        s.set_primary_language("en");
        assert_eq!(s.voice, "voice-en-gb");
        s.set_primary_language("fr");
        assert_eq!(s.ui_language, "en");
    }

    #[test]
    fn language_patch_syncs_speech_unless_the_patch_sets_it() {
        let patch = |value: serde_json::Value| value.as_object().unwrap().clone();
        let id = Settings::default()
            .with_patch(patch(serde_json::json!({"ui_language": "id"})))
            .unwrap();
        assert_eq!(
            (id.language.as_str(), id.voice.as_str()),
            ("id", "voice-id")
        );
        let own = Settings::default()
            .with_patch(patch(
                serde_json::json!({"ui_language": "id", "language": "auto"}),
            ))
            .unwrap();
        assert_eq!(
            (own.ui_language.as_str(), own.language.as_str()),
            ("id", "auto")
        );
    }

    #[test]
    fn theme_and_ui_language_reject_unknown_values() {
        let s = Settings {
            theme: "sepia".into(),
            ui_language: "fr".into(),
            ..Settings::default()
        }
        .sanitized();
        assert_eq!((s.theme.as_str(), s.ui_language.as_str()), ("system", "en"));
        for theme in ["system", "light", "dark"] {
            let s = Settings {
                theme: theme.into(),
                ..Settings::default()
            }
            .sanitized();
            assert_eq!(s.theme, theme);
        }
    }

    #[test]
    fn tts_defaults_to_windows_and_keeps_legacy_auto() {
        assert_eq!(Settings::default().tts, "windows");
        let unknown = Settings {
            tts: "bogus".into(),
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(unknown.tts, "windows");
        let legacy = Settings {
            tts: "auto".into(),
            ..Settings::default()
        }
        .sanitized();
        assert_eq!(legacy.tts, "auto");
    }

    #[test]
    fn onboarding_done_defaults_false_for_fresh_and_true_for_legacy_toml() {
        assert!(!Settings::default().onboarding_done);
        assert!(!Settings::default().jarvis_enabled);
        assert!(!Settings::default().auto_update);
        assert_eq!(Settings::default().whisper_model, "id");
        let legacy = Settings::from_toml("whisper_model = \"small\"").unwrap();
        assert!(legacy.jarvis_enabled);
        assert_eq!(legacy.whisper_model, "turbo");
        let legacy_base = Settings::from_toml("whisper_model = \"base\"").unwrap();
        assert_eq!(legacy_base.whisper_model, "id");
        let parsed = Settings::from_toml("jarvis_enabled = true").unwrap();
        assert!(parsed.onboarding_done);
        assert!(parsed.pomodoro_enabled);
        assert!(parsed.island_timer);
        assert!(parsed.island_greeting);
        assert!(parsed.meeting_auto_dnd_pause);
    }

    #[test]
    fn schema_version_migrasi_hanya_untuk_config_lama() {
        // Tanpa kunci versi: migrasi lama berjalan, lalu naik ke versi saat ini.
        let legacy = Settings::from_toml("language = \"id\"").unwrap();
        assert_eq!(legacy.voice, "voice-id");
        assert_eq!(legacy.schema_version, CONFIG_SCHEMA_VERSION);
        // Config bertanda v1 tidak dimigrasi ulang: jarvis_enabled yang hilang memakai default.
        let current = Settings::from_toml("schema_version = 1").unwrap();
        assert!(!current.jarvis_enabled);
        assert_eq!(current.schema_version, 1);
        // Versi dari build yang lebih baru tidak diturunkan.
        let newer = Settings::from_toml("schema_version = 99").unwrap();
        assert_eq!(newer.schema_version, 99);
        // Instalasi baru langsung memakai versi saat ini dan tersimpan di TOML.
        let text = toml::to_string_pretty(&Settings::default()).unwrap();
        assert!(text.contains("schema_version = 1"));
    }
}
