# Jarvis (GogoJarvis)

Asisten suara lokal untuk Windows. Jarvis berjalan di system tray, dipanggil dengan prefix suara
satu kata (misalnya "Jarvis, buka Chrome"), membalas dengan suara, dan menampilkan percakapan di
pulau kaca transparan di tengah layar.

Dibangun dengan **Tauri 2 + Rust**; UI memakai token desain [Astryx](https://astryx.atmeta.com/).

## Status

| Tahap | Isi | Status |
| --- | --- | --- |
| 1. Kerangka | Tray, autostart, tutup ke tray, satu instance, overlay pulau kaca, pintasan Ctrl+Space, pengaturan dasar | Selesai |
| 2. Telinga | Mikrofon, deteksi suara, Groq STT cloud & Whisper lokal, prefix suara | Selesai |
| 2b. Wake word ringan | openWakeWord di Rust (tract), Whisper/STT hanya setelah prefix terdengar | Selesai ("Hey Jarvis" siap pakai; kata lain bisa dilatih di [training/](training/README.md)) |
| 3. Tangan dan suara | Tabel perintah, buka/tutup aplikasi/URL/sistem, putar Spotify/YouTube, suara Piper | Selesai |
| 4. Otak | AI lewat Gemini, Groq, OpenRouter, atau Ollama lokal; tool calling | Selesai |
| 5. Rapikan | Riwayat, changelog, log crash, auto-update, unduh model otomatis, installer CI | Selesai |

## Unduh dan jalankan (tanpa build)

Installer Windows dibuat otomatis oleh GitHub Actions:

- **Versi terbaru dari main:** [Releases > Latest](https://github.com/ajimikoo/GogoJarvis/releases/latest).
  Unduh `Jarvis_x.y.z_x64-setup.exe`, lalu jalankan. Installer tidak butuh hak admin.
- **Dari commit tertentu di main:** buka tab *Actions*, pilih run CI, lalu unduh artifact
  `jarvis-windows-…` di bagian bawah halaman (perlu login GitHub, berlaku 14 hari).

### Pembaruan otomatis

Mulai v0.6.0 Jarvis mengecek rilis baru saat mulai dan setiap 6 jam (tab *Umum* > *Pembaruan*).
Kalau "Perbarui otomatis" aktif, versi baru dipasang sendiri saat Jarvis sedang diam.
Versi 0.5.x belum punya fitur ini, jadi pasang v0.6.0 secara manual sekali.

Supaya CI bisa menandatangani update, pemilik repo perlu membuat kunci sekali
(di PC sendiri, folder repo ini):

```powershell
npx tauri signer generate -w "$HOME\.tauri\jarvis.key"
```

Lalu tambahkan tiga secret di *Settings > Secrets and variables > Actions*:

| Secret | Isi |
| --- | --- |
| `TAURI_SIGNING_PRIVATE_KEY` | isi file `jarvis.key` |
| `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | kata sandi yang diketik saat membuat kunci |
| `TAURI_UPDATER_PUBKEY` | isi file `jarvis.key.pub` |

Simpan `jarvis.key` baik-baik: kalau hilang, Jarvis yang sudah terpasang tidak bisa
update otomatis lagi dan harus dipasang ulang manual. Tanpa secret, CI tetap membuat
installer, hanya saja tanpa pembaruan otomatis.

Installer belum ditandatangani, jadi Windows SmartScreen bisa menampilkan peringatan:
klik *More info* > *Run anyway*.

## Build sendiri

### Persiapan build (sekali saja)

whisper.cpp ikut dikompilasi dari kode C++, jadi selain Rust dan Node.js perlu tiga alat lagi:

| Alat | Untuk apa | Pasang (winget) | Pasang (scoop) |
| --- | --- | --- | --- |
| Visual Studio Build Tools, workload C++ | compiler dan linker MSVC | `winget install Microsoft.VisualStudio.2022.BuildTools --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"` | (tidak ada) |
| CMake | membangun whisper.cpp | `winget install Kitware.CMake` | `scoop install cmake` |
| LLVM (libclang) | bindgen membaca header whisper.cpp | `winget install LLVM.LLVM` | `scoop install llvm` |
| Rust stable, toolchain **MSVC** | backend | `winget install Rustlang.Rustup` | `scoop install rustup-msvc` |
| Node.js 18+ | Tauri CLI | `winget install OpenJS.NodeJS.LTS` | `scoop install nodejs-lts` |

Setelah memasang, jalankan pengecekan. Skrip ini juga mengisi `LIBCLANG_PATH` otomatis kalau
LLVM ketemu (termasuk LLVM dari scoop, yang tidak ditemukan bindgen dengan sendirinya):

```powershell
npm run cek
```

Kalau muncul `Unable to find libclang`, berarti `LIBCLANG_PATH` belum terisi: jalankan
`npm run cek`, tutup terminal, buka lagi, lalu build ulang. WebView2 sudah ada di Windows 11.

Build dengan dukungan GPU (Vulkan, butuh [Vulkan SDK](https://vulkan.lunarg.com/)):
`npm run tauri build -- --features gpu-vulkan`.

```powershell
npm install
npm run dev      # mode pengembangan
npm run build    # installer NSIS + MSI di src-tauri/target/release/bundle
```

Setelah jalan: Jarvis langsung aktif di system tray tanpa membuka jendela Pengaturan (klik ikon
Jarvis di tray untuk membuka Pengaturan). Ucapkan "Hey Jarvis, buka Chrome" atau tekan
**Ctrl+Space** lalu ucapkan perintahnya. Untuk suara balasan, buka Pengaturan > Suara lalu klik
"Unduh suara" (mesin Piper dan satu suara, sekitar 85 MB). Daftar perintah bawaan dan tabel
perintah buatan sendiri ada di Pengaturan > Perintah & aplikasi.

Untuk pertanyaan bebas ("Hey Jarvis, ibu kota Jepang apa?") atau perintah di luar tabel, pilih
penyedia AI di Pengaturan > Model AI (Gemini, Groq, OpenRouter, atau **Ollama** lokal tanpa API
key), lalu klik "Tes koneksi". API key disimpan aman di Windows Credential Manager.

## Struktur

```
src-tauri/
  src/lib.rs         # setup aplikasi, plugin, perintah
  src/assistant.rs   # mesin status: idle → listening → thinking → speaking
  src/overlay.rs     # jendela pulau kaca: transparan, tembus klik, acrylic
  src/tray.rs        # ikon + menu tray
  src/windows.rs     # jendela pengaturan, tutup ke tray
  src/hotkey.rs      # pintasan global
  src/settings.rs    # config.toml
  src/commands.rs    # perintah untuk UI
  src/ear/           # mikrofon, resample, VAD, wake word, Whisper, prefix, unduh model
  src/hands/         # pengurai perintah + aksi Windows (buka aplikasi, volume, layar, daya)
  src/voice.rs       # Piper (proses latar belakang) + pemutar audio
  src/brain.rs       # AI lewat API (format OpenAI) + tool calling ke hands/
training/            # notebook Colab untuk melatih model wake word satu kata
ui/
  overlay/           # pulau kaca
  settings/          # jendela pengaturan
  shared/tokens.css  # token Astryx
```

Pengaturan disimpan di `%APPDATA%\id.gogojarvis.app\config.toml`.
