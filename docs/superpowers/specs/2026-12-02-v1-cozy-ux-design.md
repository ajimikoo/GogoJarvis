# Desain Proyek 1 v1.0 GogoJarvis: First-Install Interaktif, Smart Call, & Polesan Akhir

Tanggal: 2026-12-02
Baseline kode: `origin/main` (`8c7e8f6`)
Status: Bagian Proyek 1 siap (dilanjutkan dengan Proyek 2: Bilingual Live dan Proyek 3: GogoDock untuk v1.0)

## 1. Intent & Alasan

Pada baseline `569261b`, fondasi fitur **GogoJarvis** sudah sangat lengkap: identitas **Gogo-Sprout Cobalt (`#2563eb` / `#60a5fa`)**, Dynamic Island native Direct2D bergaya Apple (Spring Physics, Smart Stack 4 halaman, Pomodoro, Split Live Activity, Drop Shelf, indikator privasi, Hardware HUD, *Visibilitas saat buka aplikasi*), serta Pengaturan yang sudah memiliki pencarian instan, kategori sidebar, `child-row` bersyarat, dan tab `Utama`.

Untuk peluncuran **v1.0**, target utamanya adalah membuat aplikasi terasa **nyaman, tenang, cozy, dan matang** sejak momen pertama pengguna menginstal:
- Pengguna baru disambut popup mengambang interaktif bersama maskot **Gogo** tanpa langsung dilempar ke system tray diam-diam atau jendela setelan penuh.
- Jendela Pengaturan disekat lebih lega, mendukung pilihan tema eksplisit (`Ikuti Windows / Terang / Gelap`), memberi kejelasan saat dipakai tanpa API key, serta bebas celah aksesibilitas dan UI polish.
- Menambahkan satu fitur harian bernilai tinggi (**Smart Call** untuk Zoom/Google Meet/Teams dengan tombol 1-klik bisukan mikrofon sistem langsung di Dynamic Island), sementara fitur "internet terputus" sengaja tidak dimasukkan agar pulau tetap tenang.

## 2. Goals, Non-Goals, dan Anti-Goals

### Goals
- **Popup Welcome First-Install (`ui/welcome/`):** muncul sekali di tengah layar pada instalasi baru (`onboarding_done = false`), memakai fisika pegas 60 fps + ekspresi murni Gogo tanpa border dan tanpa gelembung teks, hanya memuat 2 sekat inti (**Asisten Suara Jarvis** beserta anak-opsi *Mikrofon Jarvis aktif* default bisu, dan **Dynamic Island** + pemilih *Notch / Capsule*) serta 3 tombol (*Nanti*, *Pengaturan*, *Selesai*), lalu `destroy()` saat ditutup.
- **Polesan Pengaturan (`ui/settings/` & `ui/shared/tokens.css`):** mempertahankan 100% setelan dan tab yang ada di `569261b`, memecah tab **Overview / Utama** menjadi 3 sekat pilar utama (*Asisten Suara Jarvis*, *Dynamic Island*, dan *GogoDock* default OFF dari Proyek 3; sementara *Smart Call* ditempatkan rapi di *Dynamic Island > Style & Widget*), menambah **Tema Pengaturan** (`Ikuti Windows / Terang / Gelap`, default `system`) dan tombol *Tampilkan lagi* untuk sambutan Gogo, menambah kartu hangat tanpa API key di *AI & Chat*, menambah ikon sidebar bersih, navigasi panah keyboard tablist, `<label for>`, state tombol `:hover`/`:active`/`not-allowed`, dan menghapus duplikat baris di *Perintah bawaan*.
- **Default v1.0:** `theme = "system"` (*Ikuti Windows*), `island_clock = true` & `island_battery = false` (*Maskot + Jam*), mikrofon Jarvis tetap default bisu (`mic-muted`), dan **Smart Call** aktif default.
- **Smart Call:** mendeteksi panggilan aktif (Zoom, Teams, atau tab browser Google Meet/Zoom/Teams saat kamera/mikrofon aktif), menampilkan nama aplikasi panggilan dan tombol **1-klik Bisukan Mic Sistem** langsung di Dynamic Island (tetap mengikuti setelan visibilitas seperti `CollapseOnMaximize` dan terbuka saat di-hover), menahan popup notifikasi pulau + menjeda musik otomatis saat panggilan dimulai, dan otomatis mengaktifkan mikrofon sistem kembali saat panggilan berakhir bila dibisukan oleh Smart Call.
- **Dynamic Island Polish, Hardware Monitor, & Verifikasi v1.0:** font `Segoe UI Variable Text` (fallback `Segoe UI`), dukungan `SPI_GETCLIENTAREAANIMATION` (*kurangi animasi* Windows), widget **Hardware Monitor** di Smart Stack (Header Wi-Fi + Grid 2x2 CPU/RAM/GPU/Network Up-Down tanpa Disk, zero-polling saat kartu tertutup), bereskan `cargo test --lib` (`STATUS_ENTRYPOINT_NOT_FOUND`), lulus CI check, perbarui `ACCESSIBILITY.md`, checksum SHA-256 di `.github/workflows/ci.yml`, dan persiapan aset/versi rilis `1.0.0`.

### Non-Goals
- Tidak menambahkan fitur "kabar internet putus/kembali" (dibatalkan agar Dynamic Island tidak berisik).
- Tidak menghapus atau mengurangi setelan yang sudah ada pada `569261b` (`island_visibility`, `island_physics`, `island_monitor`, `island_shelf`, `island_privacy`, `island_calendar`, `pomodoro_*`, dll.).
- Tidak memecah atau menulis ulang arsitektur besar di `island_view.rs`, `intent.rs`, `notifications.rs`, atau audio/AI pipeline.
- Tidak mengubah desain menu popup tray native (`tray.rs`) selain memastikan sinkronisasi penuh dengan sakelar di *Utama* dan *Welcome*.
- **Tidak memasukkan kontrol, tombol uji coba, maupun data statis khusus mockup ke kode produksi (`src-tauri/` dan `ui/`):** misalnya tombol lompat `0:03` pada Pomodoro, bar simulator atas (*Replay Gogo Intro*, *Motion*, *Simulate "Hey Jarvis"*, *Simulate Call*, *Hardware Monitor*, *Pomodoro*, *GogoDock*, *Dark Mode*), contoh SSID/statistik statis (`GogoHome 5G`, angka CPU/RAM/GPU/NET contoh, notifikasi WhatsApp/Spotify palsu), dan `wallpaper.svg`.

### Anti-Goals (Gagal meski teknis jalan)
- Membiarkan WebView popup welcome tetap hidup di memori setelah ditutup.
- Mengganggu pengguna lama yang sudah punya `config.toml` dengan popup welcome.
- Memakai border hitam atau gelembung kalimat teks pada maskot Gogo di popup welcome.
- Menggunakan tombol *Bisukan Mic* di Smart Call yang hanya membisukan Jarvis (harus membisukan endpoint mikrofon default Windows yang dipakai Zoom/Meet/Teams).
- Memperkenalkan polling berat saat tidak ada aplikasi/browser yang memakai kamera atau mikrofon.

## 3. Batasan Teknis (Constraints)

- **Platform:** Windows 10 & Windows 11, Rust + Tauri 2.
- **Frontend:** Vanilla HTML/CSS/JS tanpa framework tambahan, CSP ketat (`default-src 'self'; style-src 'self' 'unsafe-inline'; script-src 'self'`). Semua window baru (`welcome`) harus didaftarkan di `src-tauri/capabilities/default.json`.
- **Dynamic Island:** Win32 + DirectComposition + Direct2D/DirectWrite native di `island_view.rs`, tanpa polling aktif ketika diam.
- **Tema & Kontras:** Wajib lulus WCAG AA (4.5:1 teks normal, 3:1 teks besar) di kedua mode terang dan gelap, baik saat otomatis mengikuti OS maupun saat dipaksa lewat `data-theme="light"` / `data-theme="dark"`.
- **Copywriting:** Bahasa Indonesia alami dan ramah, dilarang memakai karakter em dash (`—`).
- **Aksesibilitas:** Navigasi keyboard penuh, fokus visual jelas, `prefers-reduced-motion` (WebView) dan `SPI_GETCLIENTAREAANIMATION` (Dynamic Island).

## 4. Pendekatan yang Dipilih (Approaches)

Tiga pendekatan dievaluasi bersama pemilik proyek:
1. **Pendekatan 1: First-Install Interaktif + Polesan Pengaturan & Smart Call di atas Baseline `569261b` (Dipilih)**
   - Membangun `ui/welcome/` sebagai jendela Tauri transparan/ringan yang di-destroy setelah ditutup, merapikan `ui/settings/` tanpa kehilangan satu pun setelan `569261b`, menambahkan modul **Smart Call** di atas event `privacy.rs` + Core Audio capture mute + DND pulau, serta memverifikasi backend & paket rilis `1.0.0`.
   - *Trade-off:* Cakupan tepat sasaran untuk v1.0 yang matang secara UI/UX dan fungsional, tanpa risiko regresi dari rewrite besar.
2. **Pendekatan 2: Hanya UI Welcome & Pengaturan Tanpa Smart Call**
   - Melewatkan fitur Smart Call ke v1.1.
   - *Trade-off:* Lebih cepat selesai, namun nilai pembeda harian untuk pengguna yang sering rapat online belum hadir di v1.0.
3. **Pendekatan 3: Rewrite Total (Refactor File Rust Besar + Native Direct2D Welcome + Tray Overhaul)**
   - Menulis ulang popup welcome dengan Direct2D atau membongkar struktur internal modul Rust besar.
   - *Trade-off:* Risiko bug tinggi dan biaya perawatan mahal padahal WebView `destroy()` sudah 0 MB saat ditutup.

**Alasan pilihan:** Pendekatan 1 menjaga kestabilan mesin inti `569261b` sekaligus menghadirkan seluruh elemen yang disetujui di mockup interaktif [v1_cozy_mockup.html](file:///C:/Users/ajimiko/.gemini/antigravity/brain/8a0eff08-4cfd-4a35-9351-7c473fdc5941/v1_cozy_mockup.html).

## 5. Rincian Desain

### 5.1 Popup Welcome First-Install (`ui/welcome/` + `windows.rs`, `settings.rs`, `lib.rs`)

- **Pengaturan & Deteksi First-Run (`settings.rs`):**
  - Tambah `pub onboarding_done: bool` pada `Settings`.
  - Default struct `Settings::default()` (dipakai saat `config.toml` belum ada / fresh install) bernilai `onboarding_done: false`.
  - Pada deserialisasi TOML yang sudah ada (`from_toml` / `#[serde(default = "default_true")]` pada field `onboarding_done`), file konfigurasi lama yang belum memiliki kunci ini terbaca sebagai `true` agar pengguna lama tidak diganggu.
  - Saat startup di `lib.rs` (bukan argumen `--tray`): jika `!current.onboarding_done`, panggil `windows::show_welcome(&handle)` (dengan jeda singkat bila perlu setelah overlay siap agar intro visual dari Dynamic Island terlihat mulus).
- **Siklus Hidup Jendela (`windows.rs`, `tray.rs`, `tauri.conf.json`, `capabilities/default.json`):**
  - Daftarkan window `welcome` di `tauri.conf.json` (`create: false`, `decorations: false`, `transparent: true`, `resizable: false`, `center: true`, `alwaysOnTop: true`, `visible: false`, ukuran ±`520x580` agar muat maskot Gogo + kartu mengambang dengan bayangan tanpa terpotong).
  - Tambahkan `"welcome"` ke `src-tauri/capabilities/default.json`.
  - Saat ditutup lewat tombol *Nanti*, *Selesai*, *Pengaturan*, tombol `Escape`, atau event tutup jendela (`on_window_event`), simpan `onboarding_done: true` lalu panggil `win.destroy()` agar RAM kembali 0.
  - Tombol *Tampilkan lagi* di tab *General* Pengaturan memanggil command Tauri `open_welcome` untuk membuka kembali jendela `welcome`.
- **Visual & Interaksi (`ui/welcome/`):**
  - Mengikuti persis rancangan yang sudah disetujui pada [v1_cozy_mockup.html](file:///C:/Users/ajimiko/.gemini/antigravity/brain/8a0eff08-4cfd-4a35-9351-7c473fdc5941/v1_cozy_mockup.html):
    - Maskot **Gogo Cobalt** tanpa border hitam dan tanpa gelembung teks, pangkal daun diperpanjang di belakang badan agar tidak putus saat tidur/bergerak.
    - Fisika pegas 60 fps (`requestAnimationFrame`): intro meluncur dari arah atas (seolah keluar dari Dynamic Island), mendarat dengan *squash-and-stretch*, lalu kartu mengambang di bawahnya mekar halus. Menghormati `prefers-reduced-motion` (langsung tampil tenang tanpa gerak berlebih, kecuali saat dipicu manual).
    - Kedip acak tiap 2,2–4,2 detik (termasuk peluang kedip ganda).
    - Interaksi murni via ekspresi: klik berulang (siklus `happy ^ ^` -> `wink • ^` -> `shy > <`), elus kursor (`pet`), tarik elastis (`wide O O` lalu memantul), menatap ke atas saat sakelar Dynamic Island / Notch-Capsule diubah, menyimak saat *Coba "Hey Jarvis"* ditekan, dan ekspresi mulut terbungkam halus (postur tetap tegak tenang tanpa pose jatuh dan tanpa `z z`) saat Jarvis dimatikan.
  - Isi kartu hanya 2 sekat + pil bahasa ringkas + footer gaya Apple Sheet:
    1. **Asisten Suara Jarvis:** ikon squircle Cobalt `30x30`, switch `jarvis_enabled`, child-row menjorok (`Mikrofon Jarvis aktif` default bisu + tautan biru sebaris `Try "Hey Jarvis"` / `Coba "Hey Jarvis"` untuk demo `talk_now`).
    2. **Dynamic Island:** ikon squircle netral `30x30`, switch `island_enabled`, child-row menjorok pemilih cepat **Shape / Bentuk** (*Notch / Capsule*, tersembunyi saat `island_enabled = false`) memakai kontrol segmen netral bergaya Apple.
    3. **Pojok Bahasa & Footer:** pil segmen mini netral **`EN | ID`** ditempatkan di pojok kanan atas modal (tanpa menambah baris form di atas CTA), sehingga area bawah bersih hanya memuat tombol utama biru **`Done / Selesai`** beserta tautan **Later / Nanti** dan **Open Settings / Buka Pengaturan**. (Seluruh kontrol segmen memakai gaya netral terangkat agar warna biru utama tetap terfokus pada switch aktif & CTA `Done`.)

### 5.2 Perombakan & Polesan Pengaturan (`ui/settings/`, `ui/shared/tokens.css`, `settings.rs`)

- **Default v1.0 di `settings.rs`:**
  - `theme: "system"` (`"system" | "light" | "dark"`, default `"system"` / *Ikuti Windows*).
  - `island_clock: true`, `island_battery: false` (*Maskot + Jam* saja).
  - `mic_mute`: tetap default `true` (bisu demi privasi).
  - `meeting_mode_enabled: true`, `meeting_auto_dnd_pause: true`.
- **Tema Eksplisit (`ui/shared/tokens.css` & `ui/settings/settings.css`):**
  - Tambahkan selector `html[data-theme="light"]` dan `html[data-theme="dark"]` di `tokens.css` (dan `#changelog` di `settings.css`) selain `@media (prefers-color-scheme: dark)` agar pilihan `Ikuti Windows / Terang / Gelap` langsung mengendalikan seluruh komponen termasuk custom select `.cselect` dan `#changelog`. Terapkan `data-theme` segera saat load dan saat `theme` berubah.
- **Tab Utama (`overview`):**
  - Hero terpusat gaya macOS System Settings (ikon aplikasi Gogo Cobalt `62x62`, judul **GogoJarvis**, dan subjudul ringkas), diikuti **3 kartu terpadu pilar utama** dengan baris anak menjorok bersih dan tombol **Configure / Atur**:
    1. **Asisten Suara (Jarvis):** ikon squircle Cobalt + `jarvis_enabled` + child-row menjorok `Mikrofon Jarvis aktif` (`jarvis_mic_active`) + child-row ringkas **Coba ucapkan / Try saying** berisi 3 contoh chip cepat (*"Jam berapa?"*, *"Timer 5 menit"*, *"Buka Chrome"* saat `jarvis_enabled = true`) + baris `Mic dan dikte` dengan tombol `Configure / Atur` ke `input`.
    2. **Dynamic Island:** ikon squircle netral + `island_enabled` + child-row menjorok pemilih cepat `Shape / Bentuk` (*Notch / Capsule*) + baris `Gaya dan widget` dengan tombol `Configure / Atur` ke `island_style_widgets`.
    3. **GogoDock (`BETA`):** ikon squircle biru langit + badge `BETA` + `dock_enabled` (default OFF; rincian di Proyek 3) + child-row menjorok *Gaya kaca* saat aktif + baris `Dock dan kaca` dengan tombol `Configure / Atur` ke tab `dock`.
  - *Catatan:* **Smart Call** dan **Hardware Monitor** adalah sub-fitur Dynamic Island dan berada di tab *Dynamic Island > Style & Widget* (bukan di Overview).
- **Tab General & Setup First-Run (`setup.rs` & `ui/settings/`):**
  - Tambah grup **Tampilan & Sambutan** di atas *App & Update*:
    - **Tema Pengaturan:** segmented control `Ikuti Windows | Terang | Gelap`.
    - **Sambutan Gogo:** tombol **Tampilkan lagi** (`open_welcome`).
  - **Setup model first-run yang manusiawi:** ganti nama teknis unduhan di `setup.rs` dan banner `#setup` menjadi bahasa pengguna awam (*Telinga Jarvis / pengenalan suara*, *Pendengar panggilan*, *Sensor bicara*, *Suara Jarvis*), gabungkan progres menjadi **1 bar progres terpadu** berfase (detail per model dapat dibuka opsional lewat *Lihat detail*), serta tampilkan tombol sejajar *Pakai perintah lokal dulu / Lewati* karena unduhan sudah berjalan di latar tanpa memblokir pemakaian.
- **Tab AI & Chat:**
  - Ketika `ai_provider === "none"`, tampilkan kartu informasi tenang (`.calm-banner`) yang menjelaskan perintah Windows, musik, timer, dikte cepat, dan cadangan Wikipedia tetap aktif lokal tanpa API key.
- **Tab Style & Widget & Pratinjau Live:**
  - Tambah grup **Smart Call** (selaras dengan widget lain dan Pomodoro):
    - `Smart Call otomatis` (`meeting_mode_enabled`).
    - `child-row`: `Tahan notifikasi & jeda musik saat panggilan` (`meeting_auto_dnd_pause`).
  - Ketika `island_enabled === false`, tampilkan banner status tenang di bagian atas tab *Style & Widget* dan *Gogo & Notif* dengan tombol cepat *Aktifkan*, sambil tetap menjaga seluruh baris setelan aman dan dapat ditemukan lewat pencarian.
  - **Pratinjau live Dynamic Island:** setiap perubahan tampilan/fisika/visibilitas (*Notch/Capsule*, *Spring/Smooth*, *Visibilitas*, *Isi pulau*, *Monitor*) langsung diterapkan ke Dynamic Island yang aktif di atas layar selagi Pengaturan terbuka.
  - **Pengingat multi-monitor sekali tampil:** jika Windows memiliki >= 2 monitor (`EnumDisplayMonitors`) dan `island_monitor` belum pernah diubah pengguna, tampilkan satu banner tenang di *Style & Widget* untuk memilih monitor pulau (`Utama / Layar 2 / Ikuti Kursor`).
  - **Deskripsi akibat yang jelas:** perjelas keterangan akibat pada pilihan `island_visibility` (*CollapseOnMaximize / Always / HideOnApp*), `wake_v2` (cantumkan ±8 MB unduhan & dapat dikembalikan ke Standar kapan saja), serta `history_enabled` (*Disimpan lokal di PC ini saja*).
- **Sidebar, Interaksi, & Aksesibilitas:**
  - Tata ulang sidebar gaya macOS System Settings: kotak pencarian di atas, diikuti kartu identitas aplikasi (`GogoJarvis` + versi + indikator status tray), lalu item tab dengan ikon squircle berwarna `22x22` (pill aktif biru penuh `#2563EB`, jarak antarkelompok tanpa label kategori huruf kapital yang ramai).
  - Gunakan indentasi bersih pada `.row.child-row` (tanpa garis tepi kiri biru yang mencolok).
  - Tambahkan `:hover` dan `:active` yang jelas pada `.btn` dan `.btn.primary`, serta `cursor: not-allowed` pada kontrol `:disabled`.
  - Tambahkan navigasi keyboard `ArrowUp`, `ArrowDown`, `Home`, `End` pada `role="tablist"` sidebar (mendukung skip item tersembunyi).
  - Pasangkan `<label for="...">` pada input teks/angka/waktu/slider di Pengaturan (tanpa memutus pencarian dan layout `.row`).
  - Hapus baris duplikat alarm/timer di daftar accordion *Perintah bawaan* (`commands`).

### 5.3 Smart Call (`privacy.rs`, `audio_out.rs`, `commands.rs`, `overlay.rs`, `island_anim.rs`, `island_view.rs`, `notifications.rs`)

- **Deteksi Sesi Panggilan (Zero Polling saat Diam & Independen dari `island_privacy`):**
  - Memanfaatkan pemantau event Registry `ConsentStore` yang sudah ada di `privacy.rs` (`RegNotifyChangeKeyValue`, ~0% CPU saat diam).
  - *Keputusan desain:* `privacy.rs` tetap memantau `ConsentStore` selama `s.island_enabled && (s.island_privacy || s.meeting_mode_enabled)`, sehingga **Smart Call tetap bekerja** meskipun indikator titik kamera/mic (`island_privacy`) dimatikan. Ketika `s.island_enabled = false`, Smart Call ikut nonaktif (dan di tab *Utama* diberi keterangan redup bahwa fitur ini membutuhkan Dynamic Island).
  - Ketika kamera atau mikrofon sedang aktif dipakai:
    - Aplikasi desktop **Zoom** (`zoom`) atau **Teams** (`msteams`/`teams`/`ms-teams`) langsung terdeteksi sebagai sesi panggilan aktif (`MeetingInfo { app: "Zoom" | "Teams" }`).
    - Jika aplikasi yang memakai kamera/mikrofon adalah browser (`chrome`, `msedge`, `firefox`, `brave`), periksa judul jendela yang terbuka (`EnumWindows` hanya saat browser sedang memakai cam/mic!) untuk mengenali panggilan web (`"Meet -"` / `"Google Meet"` -> `"Google Meet"`, `"Zoom"` -> `"Zoom"`, `"Microsoft Teams"` -> `"Teams"`).
  - Simpan status panggilan aktif + penanda apakah mikrofon sistem dibisukan oleh Smart Call (`muted_by_meeting: bool`) di `overlay::Model` (`meeting: Option<MeetingState>`, `meeting_enabled: bool`, `meeting_auto_dnd_pause: bool`, `sys_mic_muted: bool`).
- **Kontrol 1-Klik Bisukan Mikrofon Sistem & Pemulihan Otomatis (`eCapture`):**
  - Tambahkan fungsi di `audio_out.rs` untuk membaca/mengubah mute endpoint mikrofon default Windows (`IMMDeviceEnumerator::GetDefaultAudioEndpoint(eCapture, eCommunications)` fallback `eConsole` -> `IAudioEndpointVolume::GetMute` / `SetMute`).
  - Saat pengguna menekan tombol *Bisukan Mic* di Dynamic Island (`HitAction::MeetingToggleSysMic`), ubah mute endpoint `eCapture` dan catat `muted_by_meeting = true` jika tombol tersebut yang membisukannya (atau `false` jika di-unmute).
  - Saat panggilan berakhir (`meeting` berubah `Some -> None`), **otomatis aktifkan kembali mikrofon sistem (`SetMute(false)`) hanya jika `muted_by_meeting == true`** (tidak menyentuh mute bawaan OS/user sebelum panggilan).
- **Prioritas, Hover, & Visibilitas di Dynamic Island (`island_anim.rs` & `island_view.rs`):**
  - **Mengikuti setting visibilitas:** `Mode::Meeting` tetap tunduk pada `island_visibility` (`Always`, `CollapseOnMaximize`, `HideOnApp`). Saat aplikasi panggilan di-maximize dengan default `CollapseOnMaximize`, pulau mengecil menjadi garis 4 px dan mengembang mulus ke `Mode::Meeting` saat di-hover sehingga tidak menutupi tab bar aplikasi.
  - **Prioritas & Split-Bubble *(keputusan desain)*:** `Mode::Meeting` berada di bawah state aktif Jarvis (`Listening`/`Card`/`Speaking`), `UpdateCard`/`Notify`, dan mode yang sedang dibuka manual (`Player`/`Pomodoro`/`Timer`/`Hub`/`Shelf`), namun **mengungguli `Mode::Mini` dan `Mode::Idle` pasif** sehingga tombol *Bisukan Mic* langsung terlihat saat panggilan berlangsung (dan saat musik/timer/Pomodoro dibuka penuh, panggilan tampil di `SplitSecondary::Meeting` yang kliknya langsung memfokuskan `Mode::Meeting`). Hover di atas `Mode::Meeting` **menjaga kartu tetap di `Mode::Meeting`** (tidak melompat ke `Mode::Hub` agar tombol *Bisukan Mic* mudah diklik; Smart Stack tetap bisa dibuka lewat klik pada mata Gogo).
  - Di `Mode::Meeting`, pulau menampilkan mata Gogo + titik status (hijau saat mic aktif, merah saat mic sistem bisu) + nama aplikasi (`Google Meet` / `Zoom` / `Teams`) + tombol interaktif **1-klik `Bisukan Mic` / `Mic Sistem Bisu`**.
- **Tahan Notifikasi & Jeda Musik Otomatis (`meeting_auto_dnd_pause`):**
  - Saat transisi dari tidak ada panggilan -> panggilan baru dimulai dan `meeting_auto_dnd_pause == true`:
    - Tahan banner notifikasi non-darurat di Dynamic Island (`overlay::is_island_dnd_active()` menggabungkan Pomodoro DND dan Smart Call aktif).
    - Jika pemutar media Windows (SMTC) sedang berstatus `playing == true`, kirim satu kali perintah Pause via `island::pause_if_playing()` agar musik tidak bertabrakan dengan suara panggilan.

### 5.4 Navigasi Smart Stack (Opsi A), Hardware Monitor Widget, Polesan Dynamic Island, & Kesiapan Rilis v1.0

- **Navigasi Smart Stack Dynamic Island (Opsi A: *Icon Pill Bar* di `island_view.rs` `ext_header()`):**
  - Mengganti bar titik polos `< • • • • >` di tengah `ext_header()` dengan **Icon Pill Bar** ringkas berisi ikon mini geometris yang langsung dikenali tanpa teks panjang (**Hub/Media · Pomodoro · Timer/Stopwatch · Drop Shelf**, serta **Hardware Monitor** di indeks 5 saat `island_hw_monitor == true`), tetap menyatu di satu baris atas antara tanggal (kiri) dan baterai + jam (kanan) agar hemat ruang vertikal.
  - **Lebar & geometri konsisten (`416 DIP`) & tanpa tooltip OS:** naikkan lebar expanded terpadu (`HUB_WIDTH`, `POMODORO_EXPANDED_WIDTH`, `TIMER_EXPANDED_WIDTH` di `island_anim.rs`) menjadi `416.0` DIP agar seluruh halaman Smart Stack sejajar tanpa melebar-menyempit dan cukup lega untuk satu baris kontrol bilingual penuh. Pertahankan tinggi pil idle Capsule ramping `28 DIP` (`idle_dimensions`) dan radius kartu expanded mengikuti geometri `island_anim.rs` (`26 DIP` bawah di Notch, `max 22 DIP` di Capsule via `shape_corner_radius()` agar sudut atas tidak memotong header). Tombol Hub utama menjaga diameter `36 DIP` (`r = 18.0`, aksen `HubTalk` `#3B82F6` + ikon gelap `#000000`, `HubMic` `#30D158` + ikon gelap), Gogo bersih tanpa kotak latar saat diam, bebas glow neon, dan bebas tooltip popup bawaan OS.
  - **Kunci scroll mouse wheel di bar header:** scroll roda mouse di atas `stack_bar_rect` bar ikon membalik halaman Smart Stack; area isi di bawah tetap khusus untuk fungsi konten (scroll daftar Drop Shelf, adjust menit Pomodoro, volume/seek Media).
  - **Akses langsung tanpa pintu perantara:** sub-halaman *Timer & Stopwatch* serta *Drop Shelf* langsung menampilkan kontrol aktif atau isi rak (bukan halaman kosong berisikan tombol perantara ekstra).

- **Hardware Monitor (`hw_monitor.rs` + Smart Stack `island_view.rs`, `island_hw_monitor: bool = true`):**
  - Merupakan sub-fitur widget di dalam **Dynamic Island > Style & Widget** (bukan di Overview), dan hadir sebagai halaman ke-5 pada **Smart Stack** Dynamic Island (Opsi A).
  - **Zero-polling saat diam:** pembacaan metrik hanya aktif tiap 1 detik ketika halaman Hardware Monitor sedang terbuka/terlihat di layar.
  - **Tata letak Header + Grid 2x2 (simetris, tanpa Disk):**
    - **Baris Header:** judul **Hardware Monitor** di kiri + status **Wi-Fi** sebagai teks/ikon sekunder polos tanpa kapsul berwarna (ikon sinyal + SSID, atau fallback *Ethernet* / *Offline*) di kanan melalui `wlanapi.dll`.
    - **Grid 2x2 (baca-saja, progress bar netral bersih):**
      1. **CPU (%):** via `GetSystemTimes` (native Win32, tanpa hak Admin).
      2. **RAM (% & GB):** via `GlobalMemoryStatusEx` (native Win32, tanpa hak Admin).
      3. **GPU (%):** via Windows PDH `\GPU Engine(*)\Utilization Percentage` (tanpa hak Admin, fallback `-` bila driver tidak mengekspos counter).
      4. **Network (↓ Download & ↑ Upload):** via `GetIfTable2` (`iphlpapi.dll`), laju real-time KB/s atau MB/s (tanpa hak Admin).

- **Perombakan Tampilan Pomodoro di Dynamic Island (`island_view.rs` `pomodoro_body` & `pomodoro`):**
  - Mengganti tata letak lama yang padat dan terkesan seperti timer biasa menjadi kartu fokus Pomodoro khusus di `#000000` (`416 DIP` selaras Smart Stack, sudut bawah `26 DIP` Notch / maks `22 DIP` Capsule), **tetap memakai aturan hover alami Dynamic Island** (saat tidak ada kursor mengecil menjadi pil Mini `268x36px`, dan mengembang mulus ke kartu penuh saat di-hover tanpa tombol *Compact* terpisah):
    - **Header Bar (bebas kapsul glow/dot & tanpa tooltip hover OS):** tipografi teks polos nama fase + ronde (*Focus · Sesi X/4* atau *Istirahat · Sesi X/4*) di kiri tanpa kotak kapsul atau titik dekoratif, dan di kanan: tombol matte berlabel ringkas **`DND`** (ikon bulan + teks `DND` untuk toggle `pomodoro.dnd`), tombol ikon bulat **Chime** (ikon speaker mute/unmute tanpa teks untuk toggle `pomodoro.sound`), serta tombol tutup `×` ketika sesi berjalan aktif sebagai mode Pomodoro; saat aktif memakai permukaan putih solid `#FFFFFF` dengan ikon/teks gelap tanpa warna neon/ungu.
    - **Hero Section (Layout L1):** cincin progres `62px` di kiri yang membungkus maskot mini Gogo (Focus: mata Cobalt + ikat kepala merah; Break: mata rileks hijau + uap teh hangat; diklik bereaksi murni lewat ekspresi wajah, kilau partikel, & lompatan halus tanpa teks), diikuti area tengah-kanan merentang penuh (`flex: 1`) berisi baris atas (**countdown besar `32px Light` di kiri** + **perkiraan waktu selesai real-time `Selesai HH:MM` / `Ends HH:MM` di kanan**), **bar 4 segmen siklus Pomodoro merentang penuh** (`Sesi 1..4 -> Long Break`), dan baris info bawah (**ringkasan progres harian `N selesai · Xm` di kiri** + **fase berikutnya `Berikutnya Xm` di kanan**).
    - **Alur Selesai 1 Sesi & Suara Chime (`voice.rs` `pomodoro_chime`):** saat 1 sesi Fokus tuntas (`00:00`), memainkan chime `FocusDone` (`G5 -> C6`, atau `CycleDone` 4-nada `C5-E5-G5-C6` di sesi `4/4`), menambah counter harian (`done_today` & `focus_mins_today`), lalu berpindah otomatis ke **Short Break** / **Long Break** sesuai `pomodoro_auto_next` (langsung jalan atau berhenti menunggu tombol *Start Break*), dan memainkan chime `BreakDone` (`E5 -> G5`) saat istirahat usai.
    - **Bar Kontrol Bawah (dipisah garis halus `0.8px`, satu baris tanpa wrap teks):** saat siap/jeda menampilkan tombol aksi utama berwarna fase (*Mulai Fokus / Mulai Istirahat / Lanjut*) + pemilih cepat preset (`15/3 | 25/5 | 50/10`) + *Lewati* + *Reset*; saat berjalan menampilkan *Jeda*, tombol cepat `+5m`, *Lewati* fase, dan *Reset/Stop*. *(Catatan: tombol uji `0:03` di mockup HTML hanya untuk pratinjau cepat alur selesai/chime dan DILARANG masuk ke kode aplikasi produksi.)*
    - Saat tanpa mouse (Mini `268x36px`), pulau menampilkan Gogo mini ikat kepala/uap teh + cincin progres + fase & ronde + hitung mundur sehingga langsung dikenali sebagai Pomodoro bukan timer biasa.

- **Tipografi & Reduce Motion di `island_view.rs`:**
  - Cek ketersediaan font `Segoe UI Variable Text` melalui DirectWrite `GetSystemFontCollection` -> `FindFamilyName` saat inisialisasi DWrite; pakai `Segoe UI Variable Text` bila ada (Windows 11) dan fallback ke `Segoe UI` (Windows 10).
  - Baca `SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, ...)` di `island_view.rs` (perbarui saat `WM_SETTINGCHANGE`); ketika animasi Windows dimatikan, `Smooth` langsung mengunci `value = target` dan animasi non-esensial diredam.
- **Ketahanan Windows Nyata (`Sleep/Wake`, `Monitor/DPI`, `Audio Hot-Swap`):**
  - **`island_view.rs` `WM_POWERBROADCAST` (`PBT_APMRESUMEAUTOMATIC` / `PBT_APMRESUMESUSPEND`):** selain `check_battery_events()`, reset `last_frame` & `mascot_due`, panggil `position_on_target_monitor()` + `refresh_window_mode()` + `sync_cursor_watch()`, dan jadwalkan frame ulang segera agar posisi, monitor, dan surface DirectComposition/DXGI selalu pulih seketika setelah Windows bangun tidur (bila monitor eksternal dicabut saat sleep, `position_on_target_monitor()` langsung fallback ke monitor valid).
  - **`ear/mod.rs` Pasca-Sleep & Bluetooth Headset Swap:** saat wake dari sleep panjang memicu `MIC_SILENT_LIMIT`, stream mikrofon dibuka ulang dengan tenang dalam grace window singkat tanpa membanjiri UI dengan notif error palsu; status gagal baru dinaikkan jika reopen benar-benar gagal (misal tidak ada perangkat atau izin OS dicabut).
- **Quality Gate Lokal & CI:**
  - Baseline `8c7e8f6` sudah terverifikasi lulus `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` (`207 passed`), `node --check`, dan `node --test scripts/build-version.test.js`.
  - Sebelum tag `v1.0.0`, wajib jalankan ulang full suite: `cargo fmt --check`, `cargo clippy --release --all-targets -- -D warnings`, `cargo test --release` (serta `cargo test --lib`), `node --check` seluruh JS, dan `node --test scripts/build-version.test.js`.
- **Dokumen & Pipeline Rilis v1.0:**
  - Perbarui `ACCESSIBILITY.md` sesuai kemampuan aksesibilitas baru (navigasi panah tab, `<label>` slider/input, dukungan kurangi animasi di pulau).
  - Tambahkan pembuatan checksum SHA-256 (`SHA256SUMS.txt` atau per file `.sha256`) di `.github/workflows/ci.yml` pada langkah *Kumpulkan installer* agar ikut diunggah ke GitHub Releases.
  - Siapkan pembaruan versi `1.0.0` (`package.json`, `src-tauri/Cargo.toml`, `src-tauri/tauri.conf.json`, `CHANGELOG.md`) dan catatan untuk menyegarkan screenshot di `docs/assets/` setelah build v1.0 selesai.

### 5.5 Error Handling, Miss Recovery, & Kejelasan Gagal (`assistant.rs`, `island_view.rs`, `ui/settings/`)

- **Membedakan 3 jenis kegagalan secara jujur:**
  1. **Mikrofon hilang / izin Windows dicabut:** jika capture device tidak ditemukan atau ditolak OS saat listening aktif/mulai, tampilkan banner tenang di *Overview / Mic & Dictation* serta satu kali `Notify` spesifik di Dynamic Island (*"Mikrofon tidak ditemukan / izin mic mati"* + tombol cepat membuka **`ms-settings:privacy-microphone`** Privasi Mikrofon Windows) alih-alih diam seperti state *Idle* normal.
  2. **Suara tidak tertangkap utuh (VAD kosong):** tampilkan umpan balik singkat pada `Card` (*"Tidak terdengar, coba lebih dekat ke mikrofon"* / *"Didn't catch that, try speaking closer to the mic"*).
  3. **Terdengar tapi tidak dikenal (*Miss*):** pada kartu jawaban (`Card` / status hasil) tampilkan transkrip yang terdengar agar pengguna tahu bedanya salah-dengar vs salah-frasa, sertakan saran dugaan terdekat bila `hands/guess.rs` memiliki kandidat (*"Maksudmu ...?"*), serta sediakan aksi **Coba lagi** dan pintasan **`Jadikan perintah`** (*Make Command* membuka tab *Commands & Kontak* dengan frasa terisi otomatis).
- **Integrasi *Frequent Misses* (`ui/settings/` tab *Commands & Kontak*):**
  - Tambahkan tombol **1-klik `Jadikan perintah`** pada setiap baris *Frequent Misses* di Pengaturan yang langsung mengisi form penambahan `UserCommand` dari transkrip miss tersebut sehingga pengguna tidak perlu mengetik ulang.

### 5.6 Feature Freeze v1.0 & Smoke Test Lapangan Wajib

- **Feature Freeze v1.0:** ruang lingkup rilis `1.0.0` dikunci sepenuhnya pada 3 dokumen desain (`Cozy UX`, `Bilingual Live EN/ID`, dan `GogoDock BETA`). Tidak ada penambahan fitur baru di luar lingkup tersebut sampai build rilis `v1.0.0` terverifikasi dan terbit.
- **Checklist Smoke Test Nyata di Windows (wajib sebelum tag `v1.0.0`):**
  1. Instalasi bersih profil baru (tanpa `config.toml`): Welcome tampil sekali dalam bahasa English default, progres `setup.rs` jelas di latar belakang, chip *"Try saying"* / *Try "Hey Jarvis"* berjalan lancar.
  2. Upgrade dari `config.toml` versi lama (`language = "id"`): Welcome tidak muncul ulang dan bahasa Indonesia + seluruh setelan lama tetap terjaga.
  3. Matikan izin Mikrofon di Windows Privacy Settings lalu nyalakan mic Jarvis: error memunculkan tombol buka `ms-settings:privacy-microphone` tanpa crash.
  4. Uji Sleep / Hibernate -> Wake saat Jarvis + Dynamic Island aktif: pulau tetap di posisi monitor benar, audio/wake word pulih sendiri tanpa banner error palsu.
  5. Uji cabut monitor eksternal dan ubah DPI `100% <-> 125%`: Dynamic Island (dan GogoDock saat aktif) otomatis pindah/rescale ke monitor valid tanpa nyangkut offscreen.
  6. Uji cabut-colok headset Bluetooth saat musik/Smart Call aktif, serta uji `taskkill /F` saat GogoDock aktif lalu jalankan ulang: taskbar Windows selalu kembali normal.

## 6. Yang Diserahkan ke Builder

- Detail dimensi tepat window `welcome` (±`520x580`), animasi frame-rate throttling saat user pindah fokus dari welcome, dan bagaimana demo *Coba "Hey Jarvis"* dari welcome memicu state demo/nyata dengan mulus meski mikrofon baru di-unmute atau masih bisu.
- Detail implementasi deteksi judul jendela browser untuk Google Meet (`EnumWindows` + filter proses browser aktif di `privacy.rs` + pencocokan judul tab yang aman tanpa false positive).
- Penentuan apakah status mute Capture device dipantau via `IAudioEndpointVolumeCallback` pada device `eCapture` atau hanya disinkronkan saat event klik + poll ringan ketika `meeting.is_some()`.
- Desain ikon SVG berwarna dalam squircle `22x22` sidebar Pengaturan dan ikon `30x30` kartu *Utama* / *Welcome* yang konsisten dengan bahasa visual macOS System Settings dan Cobalt GogoJarvis.
- **Batasan Mockup vs Kode Produksi:** semua alat uji di mockup HTML (`Test 0:03` lompat selesai Pomodoro, tombol `+ Demo` Drop Shelf, bar simulator atas `.sim-bar`, contoh SSID/angka Hardware Monitor statis seperti `GogoHome 5G`, dummy notifikasi/musik, serta `wallpaper.svg`) adalah **mockup-only** untuk pratinjau desain dan tidak boleh masuk ke `src-tauri/` maupun `ui/`.
