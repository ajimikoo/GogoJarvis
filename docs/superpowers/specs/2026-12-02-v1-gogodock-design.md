# Desain Proyek 3 v1.0 GogoJarvis: GogoDock (Apple-Style Floating Dock untuk Windows)

Tanggal: 2026-12-02
Baseline kode: `origin/main` (`569261b`) + Proyek 1 (Cozy UX & Smart Call) + Proyek 2 (Bilingual Live EN/ID)
Status: Siap review akhir & builder check sebelum masuk tahap `writing-plans`

## 1. Intent & Alasan

GogoJarvis sudah memiliki **Jarvis Voice Assistant** dan **Dynamic Island** di tepi atas layar. Kehadiran **GogoDock** di tepi bawah menyatukan ketiganya menjadi satu ekosistem Windows yang bersih, tenang, dan terinspirasi Apple:
- Menggantikan taskbar bawaan Windows yang padat dengan dock mengambang yang bersih, sudut membulat lembut (*rounded squircle*, bukan ujung setengah lingkaran ekstrem), dan jarak mengambang tipis dari tepi bawah layar.
- Memberikan kontrol visual khas Apple: **efek kaca/blur asli (Liquid Glass / Acrylic)** yang benar-benar mem-blur desktop dan jendela di belakangnya, ditambah pengatur **Opacity** dan intensitas **Blur**.
- **Bawaan nonaktif (`dock_enabled = false`)** agar pengguna yang masih nyaman dengan taskbar Windows tidak kaget saat pertama kali instal, namun hadir sebagai **pilar utama ke-3 di tab Overview** (bersama *Jarvis* dan *Dynamic Island*), sementara *Smart Call* ditempatkan rapi sebagai sub-fitur di *Dynamic Island > Style & Widgets*.

## 2. Goals, Non-Goals, dan Anti-Goals

### Goals
- **Pengganti Taskbar yang Aman:** saat `dock_enabled = true`, GogoDock menyembunyikan taskbar bawaan Windows (`Shell_TrayWnd` dan `Shell_SecondaryTrayWnd`) secara otomatis, lalu mengembalikannya otomatis ketika `dock_enabled = false`, saat GogoJarvis keluar normal, saat panic (`crashlog.rs`), maupun lewat pengecekan penanda pemulihan saat boot berikutnya jika aplikasi pernah dimatikan paksa.
- **Visual Mengambang & Kaca Asli:** sudut membulat lembut (±18-22 px mengikuti tinggi dock), mengambang ±10-12 px di atas tepi bawah layar, mendukung **Gaya Kaca** (*Liquid Glass* dengan kilau tepi kaca halus, *Acrylic*, dan *Solid*), slider **Opacity** (`25%` sampai `95%`, default `68%`), slider **Intensitas Blur**, **Ukuran Ikon** (*Compact / Medium / Large*), dan **Pembesaran saat Hover (*Magnification*)** bergaya macOS.
- **Isi Gaya macOS Murni:** tombol **Start / Search** opsional di kiri, daftar **Aplikasi Tersemat (Pinned)** yang bisa diurutkan, garis pemisah tipis, **Aplikasi yang Sedang Berjalan (Running)** dengan titik indikator kecil di bawah ikon, garis pemisah tipis, dan **Recycle Bin** di ujung kanan.
- **Smart Auto-Hide sebagai Bawaan:** tampil mengambang saat di desktop, otomatis meluncur turun sembunyi ketika ada jendela di-maximize/fullscreen atau menutupi area dock, dan meluncur naik mulus saat kursor menyentuh tepi bawah layar. Di Settings tersedia 3 mode: *Always show*, *Smart auto-hide* (default), dan *Always auto-hide*.
- **Native Ringan & Bilingual:** ditulis native Win32 + Direct2D/DirectComposition + DWM (bukan WebView always-on), memanfaatkan `app_icon.rs` yang sudah ada, mendukung *Kurangi animasi* Windows (`SPI_GETCLIENTAREAANIMATION`), serta seluruh UI Settings, tooltip, dan menu klik-kanan terintegrasi dengan kamus EN/ID Proyek 2.

### Non-Goals
- Tidak menampilkan jam, indikator Wi-Fi/baterai, atau mini system tray di dalam GogoDock (informasi tersebut sudah menjadi tugas Dynamic Island di tepi atas).
- Tidak menggantikan Windows Start Menu itu sendiri (tombol Start di GogoDock cukup memicu Start Menu bawaan Windows).
- Tidak memodifikasi file sistem Windows secara permanen atau menyuntikkan DLL ke `explorer.exe`.
- Tidak mengubah GogoDock menjadi aktif default pada fresh install (`dock_enabled` tetap `false`).

### Anti-Goals (Gagal meski teknis jalan)
- Meninggalkan taskbar Windows tetap tersembunyi permanen setelah GogoDock dimatikan atau GogoJarvis ditutup/crash.
- Menggunakan WebView2 always-on yang memakan 60-120 MB RAM terus-menerus dan gagal mem-blur desktop Windows di belakangnya.
- Melakukan polling `EnumWindows` tiap frame saat diam (harus event-driven via `SetWinEventHook` + timer ringan hanya saat jendela baru/fokus berubah).
- Memunculkan dua bar bertumpuk di bawah layar saat GogoDock aktif.
- Membuat klik-kanan atau hover dock terasa patah-patah atau mencuri fokus ketikan dari jendela aktif saat hanya di-hover.

## 3. Batasan Teknis (Constraints)

- **Platform:** Windows 10 (1903+) dan Windows 11, Rust + Tauri 2.
- **Render & Efek Kaca:** Win32 layered/DirectComposition + Direct2D/DirectWrite + `SetWindowCompositionAttribute` (`ACCENT_ENABLE_ACRYLICBLURBEHIND` / fallback `ACCENT_ENABLE_BLURBEHIND` atau `Solid` saat *Transparency effects* Windows mati).
- **Zero-Focus Steal:** jendela GogoDock memakai `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST` agar hover/tampil tidak mencuri fokus dari aplikasi yang sedang dipakai pengguna.
- **Performa:** target ±2-5 MB RAM saat aktif, 0% CPU saat idle, 60-120 fps saat animasi hover magnification atau slide auto-hide.
- **Aksesibilitas & Reduce Motion:** patuh `SPI_GETCLIENTAREAANIMATION` (saat animasi Windows dimatikan, slide & magnification langsung snap halus tanpa gerak berlebih) dan kontras WCAG AA pada tooltip serta menu konteks.
- **Bahasa:** Default English (`en`) + live switch ke Bahasa Indonesia (`id`) sesuai Proyek 2; dilarang memakai em dash (`—`).

## 4. Pendekatan yang Dipilih (Approaches)

Tiga pendekatan dievaluasi bersama pemilik proyek:
1. **Pendekatan 1: Native Win32 + Direct2D/DirectComposition + Efek Kaca DWM (Dipilih)**
   - Arsitektur sejenis dengan `island_view.rs`, menghasilkan blur kaca asli terhadap desktop/jendela di belakang dock, RAM ±2-5 MB, animasi magnification dan auto-hide 60-120 fps, serta ikon native tajam dari `app_icon.rs`.
   - *Trade-off:* Kode render Rust/Win32 lebih teliti dibanding HTML/CSS, namun satu-satunya cara menghadirkan blur desktop asli dan performa sekelas Dynamic Island.
2. **Pendekatan 2: Jendela Tauri WebView2 Transparan Always-On**
   - *Trade-off:* `backdrop-filter: blur()` tidak bisa mem-blur desktop Windows di belakang jendela WebView, serta memakan 60-120 MB RAM terus-menerus.
3. **Pendekatan 3: Native Minimalis Tanpa Magnification & Drag-Reorder**
   - *Trade-off:* Lebih cepat dikerjakan, tetapi kehilangan rasa taktil khas Apple Mac Dock.

**Alasan pilihan:** Pemilik proyek memilih **Pendekatan 1 (Native)** agar GogoDock selaras secara visual, efek kaca, dan efisiensi memori dengan Dynamic Island.

## 5. Rincian Desain

### 5.1 Arsitektur Modul (`src-tauri/src/dock/`)

Memecah GogoDock menjadi modul kecil yang bersih (tidak menumpuk ke `island_view.rs`):
- `dock/mod.rs`: lifecycle start/stop thread dock saat `dock_enabled` berubah, state bersama, dan jembatan ke `commands.rs` / `settings.rs`.
- `dock/taskbar.rs`: menyembunyikan dan memulihkan taskbar bawaan Windows secara aman.
- `dock/apps.rs`: pelacakan *Pinned apps*, *Running apps* (`SetWinEventHook`), ikon via `app_icon.rs`, status *Recycle Bin* (`SHQueryRecycleBinW`), dan aksi klik / klik-kanan.
- `dock/visibility.rs`: logika *Smart Auto-Hide*, deteksi overlap jendela & fullscreen pada monitor target, deteksi tepi bawah kursor, serta dukungan multi-monitor.
- `dock/view.rs`: jendela native Win32 + Direct2D + efek kaca DWM, layout *rounded squircle*, fisika pegas slide, kurva kosinus *hover magnification*, tooltip nama aplikasi, dan menu klik-kanan native.

### 5.2 Sembunyikan & Pulihkan Taskbar Windows secara Aman (`dock/taskbar.rs`)

- **Saat `dock_enabled` berubah `false -> true`:**
  1. Tulis file penanda kecil `%APPDATA%/GogoJarvis/dock-taskbar-hidden` berisi status awal taskbar.
  2. Temukan `Shell_TrayWnd` (monitor utama) dan semua `Shell_SecondaryTrayWnd` (monitor sekunder) lalu sembunyikan dengan `ShowWindow(hwnd, SW_HIDE)`.
  3. Dengarkan pesan terdaftar `RegisterWindowMessageW("TaskbarCreated")`: jika `explorer.exe` restart saat GogoDock aktif, sembunyikan ulang taskbar secara otomatis.
- **Saat `dock_enabled` berubah `true -> false`, atau aplikasi keluar normal (`RunEvent::Exit`), atau panic (`crashlog.rs`):**
  1. Panggil `ShowWindow(hwnd, SW_SHOW)` untuk `Shell_TrayWnd` dan semua `Shell_SecondaryTrayWnd`.
  2. Hapus file penanda `dock-taskbar-hidden`.
- **Pemulihan pasca mati lampu / `taskkill /F`:**
  - Di awal startup `lib.rs`, jika file penanda `dock-taskbar-hidden` masih ada tetapi `settings.dock_enabled == false`, segera panggil `dock::taskbar::restore_all()` lalu hapus penanda.

### 5.3 Isi & Interaksi GogoDock (`dock/apps.rs`)

Urutan dari kiri ke kanan di dalam bar mengambang:
1. **Start / Search (opsional, default ON):** ikon bersih di ujung kiri; klik mengirim tombol `Win` (`SendInput` VK_LWIN) untuk membuka Start Menu Windows.
2. **Aplikasi Tersemat (*Pinned Apps*):**
   - Disimpan di `settings.dock_pinned: Vec<DockPinnedApp>` (`path`, `name`, `aumid` opsional).
   - Saat pertama kali GogoDock diaktifkan dan `dock_pinned` masih kosong, impor otomatis pin taskbar Windows dari `%APPDATA%\Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar\*.lnk` (maksimal 8-10 ikon awal agar tetap clean; fallback File Explorer + browser default jika folder kosong).
   - Mendukung *drag-and-drop* di dalam dock untuk mengubah urutan pin.
   - Jika aplikasi yang tersemat sedang berjalan, tampilkan **titik indikator** di bawah ikonnya (tidak diduplikasi ke bagian Running).
3. **Garis Pemisah Tipis (1 px vertikal transparan).**
4. **Aplikasi yang Sedang Berjalan (*Running Apps*):**
   - Dilacak secara event-driven lewat `SetWinEventHook` (`EVENT_OBJECT_CREATE`, `EVENT_OBJECT_DESTROY`, `EVENT_SYSTEM_FOREGROUND`, `EVENT_OBJECT_NAMECHANGE`, `EVENT_SYSTEM_MINIMIZESTART/END`) + filter jendela valid (`IsWindowVisible`, bukan `WS_EX_TOOLWINDOW`, bukan `DWMWA_CLOAKED`, bukan jendela milik GogoJarvis overlay).
   - Dikelompokkan per executable/aplikasi. Titik Cobalt terang menandakan jendela yang sedang fokus; titik redup menandakan aplikasi terbuka di latar belakang.
   - **Klik kiri:** fokuskan jendela (atau minimize jika sedang fokus); jika belum jalan (untuk Pinned), jalankan aplikasi + animasi pantulan halus ikon.
   - **Klik kanan:** menu konteks native terjemahan EN/ID (*Open / New Window*, *Pin to GogoDock* / *Unpin from GogoDock*, *Close window*).
5. **Garis Pemisah Tipis + Recycle Bin (opsional, default ON):**
   - Cek isi lewat `SHQueryRecycleBinW` saat hover / fokus berubah (ikon kosong vs berisi).
   - Klik kiri membuka `shell:RecycleBinFolder`; klik kanan menawarkan *Open Recycle Bin* dan *Empty Recycle Bin* (`SHEmptyRecycleBinW` dengan dialog konfirmasi standar Windows).

### 5.4 Visual Kaca, Sudut Membulat, & Hover Magnification (`dock/view.rs`)

- **Bentuk & Posisi:**
  - Sudut membulat lembut (*rounded squircle* radius ±`18-22 px`, bukan kapsul setengah lingkaran penuh), tinggi dinamis mengikuti `dock_icon_size` (`Compact 40px` / `Medium 48px` / `Large 56px`) + padding vertikal `10 px`, lebar dinamis mengikuti jumlah ikon + animasi lebar mulus.
  - Mengambang `10-12 px` di atas tepi bawah monitor target.
- **Efek Kaca & Blur:**
  - `dock_glass_style`: `"liquid"` (default: Acrylic blur asli + garis kilau tepi kaca 1 px + gradasi highlight atas halus ala Apple Liquid Glass), `"acrylic"` (frosted glass bersih tanpa kilau tepi), `"solid"` (latar solid bersih tanpa blur; juga menjadi fallback otomatis bila Transparency Effects Windows mati).
  - `dock_opacity`: `25..=95` (default `68`), mengatur alpha tint kaca terhadap tema (*Light / Dark / Follow Windows*).
  - `dock_blur`: `0..=100` (default `70`), mengatur intensitas kabur/tint backdrop.
- **Hover Magnification:**
  - `dock_magnification: bool` (default `true`): ketika kursor bergerak melintasi ikon, ikon di bawah kursor membesar halus hingga `1.38x` dan 2 ikon tetangganya membesar proporsional mengikuti kurva kosinus (seperti macOS Dock). Di atas ikon yang di-hover muncul kapsul tooltip nama aplikasi.
  - Jika `SPI_GETCLIENTAREAANIMATION == 0` (*Kurangi animasi*), magnification & slide langsung ke target tanpa gerak memantul.

### 5.5 Visibilitas & Smart Auto-Hide (`dock/visibility.rs`)

- `dock_visibility`: `"smart"` (*Smart auto-hide*, default), `"always"` (*Always show*), `"autohide"` (*Always auto-hide*).
- **Mode `smart`:**
  - Dock tampil mengambang saat desktop aktif atau tidak ada jendela non-minimized pada monitor dock yang area bawahnya menabrak zona dock (`dock_rect`).
  - Saat ada aplikasi di-maximize, fullscreen (video/game), atau jendela diseret menutupi bagian bawah, dock meluncur turun mulus keluar layar.
  - Saat kursor menyentuh tepi bawah layar (zona `3 px` selebar dock) selama ±`100 ms`, dock meluncur naik mulus dan tetap terbuka selama kursor berada di atas dock atau menu klik-kanan terbuka.
- **Mode `always`:** dock selalu tampil; mendaftarkan margin bawah (atau tetap topmost) tanpa menumpuk taskbar Windows.
- **Multi-monitor (`dock_monitor`):** `"primary"` (default), `"secondary"`, atau `"cursor"` (mengikuti monitor tempat kursor berada).
- **Ketahanan Display, DPI, & Sleep/Wake (`dock/view.rs` & `dock/taskbar.rs`):** tangani `WM_DISPLAYCHANGE`, `WM_DPICHANGED`, dan `WM_POWERBROADCAST` (`PBT_APMRESUMEAUTOMATIC` / `PBT_APMRESUMESUSPEND`):
  - Jika monitor target (`"secondary"`) dicabut saat aktif atau selama sleep, otomatis fallback mulus ke monitor utama agar dock tidak pernah berada di luar layar.
  - Reset resource Direct2D/DirectComposition saat DPI berubah, sinkronkan ulang batas `dock_rect`, dan pastikan status hide `Shell_TrayWnd` / `Shell_SecondaryTrayWnd` tetap terjaga pasca resume.

### 5.6 Integrasi Overview & Tab Settings GogoDock (`settings.rs` & `ui/settings/`)

- **Tab Overview (perapian hierarki v1.0):**
  - Kini berisi murni **3 pilar utama GogoJarvis**:
    1. **Jarvis Voice Assistant** (default ON, mic bisu)
    2. **Dynamic Island** (default ON)
    3. **GogoDock (`BETA`)** (default OFF; dilengkapi child-row menjorok cepat *Glass style* saat aktif dan tombol `Configure / Atur` ke tab GogoDock)
  - **Smart Call** dan **Hardware Monitor** tidak berada di Overview, melainkan tetap di **Dynamic Island > Style & Widgets**.
- **Tab Baru di Sidebar: `GogoDock` (`BETA`):** berada di bawah *Gogo & Notif* dengan ikon squircle biru langit `22x22` dan badge kecil `BETA`:
  - Ketika `dock_enabled == false`, tampilkan banner status tenang (*GogoDock is currently off*) dengan tombol cepat *Enable* (pola seragam dengan Dynamic Island).
  - **Grup 1: Appearance & Glass:** *Glass style* (`Liquid Glass | Acrylic | Solid`), *Opacity* (`25% - 95%`), *Blur strength* (`0% - 100%`), *Icon size* (`Compact | Medium | Large`), *Hover magnification* (switch).
  - **Grup 2: Behavior & Display:** *Visibility* (`Always show | Smart auto-hide | Always auto-hide`), *Display monitor* (`Primary | Display 2 | Follow Cursor`).
  - **Grup 3: Dock Items:** *Show Start button* (switch), *Show Recycle Bin* (switch), tombol *Import Windows Taskbar pins*.
- **Field baru di `Settings` (`settings.rs`):**
  - `dock_enabled: bool` (`false`)
  - `dock_glass_style: String` (`"liquid"`)
  - `dock_opacity: u8` (`68`)
  - `dock_blur: u8` (`70`)
  - `dock_icon_size: String` (`"medium"`)
  - `dock_magnification: bool` (`true`)
  - `dock_visibility: String` (`"smart"`)
  - `dock_monitor: String` (`"primary"`)
  - `dock_show_start: bool` (`true`)
  - `dock_show_trash: bool` (`true`)
  - `dock_pinned: Vec<DockPinnedApp>` (`Vec::new()`)

## 6. Yang Diserahkan ke Builder

- **Fokus verifikasi:**
  - Uji toggle `dock_enabled` ON -> OFF -> ON berulang kali dan pastikan `Shell_TrayWnd` selalu kembali muncul seketika saat OFF atau saat proses ditutup.
  - Uji simulasi crash/restart `explorer.exe` (`TaskbarCreated`), uji cabut monitor ke-2 / perubahan DPI (`WM_DISPLAYCHANGE` / `WM_DPICHANGED`), uji Sleep -> Wake (`WM_POWERBROADCAST`), serta uji recovery penanda `dock-taskbar-hidden` saat startup pasca `taskkill /F` dengan `dock_enabled = false`.
  - Uji *Smart Auto-Hide* dengan jendela biasa, jendela maximized (browser/VS Code), dan video fullscreen; pastikan kursor di tepi bawah selalu memunculkan dock dengan mulus.
  - Uji live perubahan `dock_glass_style`, `dock_opacity`, `dock_blur`, `dock_icon_size`, `dock_magnification`, dan live switch bahasa EN <-> ID (Proyek 2) pada tab Settings, tooltip, serta menu klik-kanan GogoDock.
  - Uji `cargo fmt --check`, `cargo clippy --release --all-targets -- -D warnings`, `cargo test --release`.
