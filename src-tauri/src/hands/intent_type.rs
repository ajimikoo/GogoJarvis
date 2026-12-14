//! Tipe niat (`Intent`) dan slot jendela (`WindowSlot`) yang dihasilkan parser perintah.
//! Diekstrak dari `intent.rs` agar definisi tipe ringkas dan mudah dipakai modul lain.

/// Posisi jendela untuk perintah susun-aturnya (`ArrangeWindow`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowSlot {
    Left,
    Right,
    Center,
    OtherMonitor,
}

/// Niat perintah yang dihasilkan dari teks ucapan pengguna.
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
