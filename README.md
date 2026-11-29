<div align="center">

<img src="docs/assets/banner.svg" alt="Jarvis, asisten suara Windows di system tray" width="100%">

<p>
  <a href="https://github.com/ajimikoo/GogoJarvis/releases/latest"><img alt="Rilis terbaru" src="https://img.shields.io/github/v/release/ajimikoo/GogoJarvis?style=flat-square&label=rilis"></a>
  <a href="https://github.com/ajimikoo/GogoJarvis/releases"><img alt="Unduhan" src="https://img.shields.io/github/downloads/ajimikoo/GogoJarvis/total?style=flat-square&label=unduhan"></a>
  <a href="LICENSE"><img alt="Lisensi MIT" src="https://img.shields.io/github/license/ajimikoo/GogoJarvis?style=flat-square&label=lisensi"></a>
  <img alt="Windows 10 dan 11" src="https://img.shields.io/badge/Windows-10%20%7C%2011-0078d4?style=flat-square">
</p>

<a href="https://github.com/ajimikoo/GogoJarvis/releases/latest"><img alt="Unduh untuk Windows" src="docs/assets/download.svg" height="48"></a>

<br><br>

<img src="docs/assets/preview.svg" alt="Pulau Jarvis di tepi atas layar saat mendengarkan perintah" width="100%">

</div>

Jarvis adalah asisten suara open source untuk Windows. Aplikasinya berjalan di system tray dan aktif saat kamu bilang "Hey Jarvis" atau menekan <kbd>Ctrl</kbd> + <kbd>Space</kbd>. Perintah seperti membuka aplikasi, mengatur volume, atau memutar lagu dijalankan langsung tanpa AI. Untuk pertanyaan bebas, kamu bisa menyambungkan Gemini atau Groq dengan API key sendiri.

Dibuat dengan Rust dan Tauri 2, lisensi MIT.

## Fitur

- **Wake word lokal.** Deteksi "Hey Jarvis" berjalan di CPU dengan openWakeWord. Pengenalan suara baru aktif setelah wake word terdengar, jadi pemakaian CPU saat diam kecil.
- **Pengenalan suara.** Groq atau Gemini (cloud, pakai API key kamu), atau Whisper yang berjalan offline di PC.
- **Perintah Windows tanpa AI.** Buka dan tutup aplikasi atau tab, atur volume dan media, kunci layar, shutdown, cari di Google, screenshot, dan dikte teks ke aplikasi yang sedang aktif.
- **Musik.** Putar lagu di Spotify desktop (tanpa Premium), video YouTube, atau file di folder Music.
- **AI opsional.** Gemini atau Groq bisa menjawab pertanyaan dan menjalankan aksi Windows lewat tool calling. Tanpa AI, pertanyaan dijawab dari Wikipedia.
- **Suara balasan lokal.** Piper TTS dengan suara Indonesia dan Inggris.
- **Pulau di tepi atas layar.** Menampilkan apa yang kamu ucapkan dan balasan Jarvis. Saat diam, pulau menampilkan lagu yang sedang diputar.
- **Data tetap di PC.** Riwayat, memori, dan log disimpan lokal. Rinciannya ada di [PRIVACY.md](PRIVACY.md).

## Contoh perintah

Awali dengan "Hey Jarvis" atau tekan <kbd>Ctrl</kbd> + <kbd>Space</kbd>.

| Kategori | Contoh | Butuh AI? |
| --- | --- | :---: |
| Aplikasi dan jendela | *"buka Chrome"*, *"tutup tab YouTube"*, *"tampilkan desktop"* | Tidak |
| Musik dan media | *"putar Hindia di Spotify"*, *"lagu berikutnya"*, *"putar musik lokal"* | Tidak |
| Volume dan sistem | *"gedein volumenya"*, *"bisukan"*, *"kunci layar"*, *"restart laptop"* | Tidak |
| Info cepat | *"jam berapa"*, *"tanggal berapa sekarang"*, *"briefing pagi"* | Tidak |
| Dikte | *"ketik halo, rapat jam 3 ya?"* | Tidak |
| Clipboard dan layar | *"bacakan clipboard"*, *"jendela apa ini"* | Tidak |
| Memori | *"ingat bahwa band favoritku Hindia"*, *"apa yang kamu ingat tentang aku"* | Tidak |
| Pertanyaan | *"apa itu lubang hitam"* (Wikipedia kalau AI belum diatur) | Opsional |
| Perintah bebas | *"ringkas teks yang aku copy"*, *"tuliskan balasan sopan bahwa aku telat"* | Ya |
| Majemuk | *"buka Spotify dan play music"* | Tidak |

Aksi berisiko seperti shutdown, restart, dan matikan layar selalu meminta konfirmasi "ya" dulu. Perintah sendiri bisa ditambahkan di Pengaturan > Perintah & aplikasi.

## Instalasi

1. Unduh `Jarvis_x.y.z_x64-setup.exe` dari [Releases](https://github.com/ajimikoo/GogoJarvis/releases/latest), lalu jalankan. Installer tidak butuh hak admin.
2. Saat pertama jalan, Jarvis masuk ke tray dan mengunduh model wake word, Silero VAD, dan suara Piper (sekitar 85 MB, sekali saja).
3. (Opsional) Klik ikon tray, buka *Model AI*, tempel key [Gemini](https://aistudio.google.com/apikey) atau [Groq](https://console.groq.com/keys), lalu *Tes koneksi*. Key yang sama dipakai untuk pengenalan suara cloud.

Tanpa API key, Jarvis tetap bisa menjalankan perintah Windows dan menjawab lewat Wikipedia. Untuk mode offline penuh, ganti pengenalan suara ke *Lokal* dan unduh model Whisper.

> [!NOTE]
> Installer belum ditandatangani sertifikat code signing, jadi SmartScreen bisa memberi peringatan. Klik *More info* lalu *Run anyway*. Lihat [Code signing](#code-signing).

## Pengaturan

| Tab | Isinya |
| --- | --- |
| **Umum** | Jalankan saat Windows menyala, tutup ke tray, pintasan, pemutar mini di pulau, briefing pagi, pembaruan otomatis |
| **Prefix suara** | Wake word (Jarvis, Friday, Atlas, Nova, Wok) dan pengenalan suara: *Otomatis* (Groq, lalu Gemini, lalu lokal), *Groq*, *Gemini*, atau *Lokal* (Whisper Base ~60 MB / Small ~190 MB) |
| **Suara** | Suara Piper (`news_tts` Indonesia, `Alan` dan `Lessac` Inggris), kecepatan, volume, bunyi siap, persona per wake word |
| **Model AI** | Penyedia (Gemini bawaan `gemini-3.8-flash`, Groq bawaan `gpt-oss-120b`), API key di Windows Credential Manager, pilihan model, memori |
| **Perintah & aplikasi** | Tabel perintah buatan sendiri, folder musik, dan daftar ucapan yang sering tidak dikenali |
| **Riwayat** | 300 percakapan terakhir, tersimpan lokal |
| **Changelog** | Catatan perubahan tiap versi |

Jarvis mengecek rilis baru saat mulai dan setiap 6 jam. Kalau *Perbarui otomatis* aktif, versi baru dipasang saat Jarvis sedang diam.

## Privasi

Jarvis tidak punya akun, analitik, atau server sendiri.

- **Selalu lokal:** deteksi wake word, suara balasan Piper, riwayat, memori, dan log.
- **Ke cloud hanya kalau kamu atur:** potongan suara perintah dan teks percakapan ke Groq atau Gemini, memakai API key milikmu sendiri.
- **Clipboard dan jendela aktif** hanya dibaca kalau kamu memintanya.
- **Uninstall** menghapus entri autostart, dan centang *Delete the application data* menghapus semua data lokal.

Rincian lengkapnya ada di [PRIVACY.md](PRIVACY.md).

## Code signing

Installer Jarvis **belum** ditandatangani sertifikat code signing. Installer resmi hanya yang dibangun GitHub Actions dari branch `main` dan diunggah ke [Releases](https://github.com/ajimikoo/GogoJarvis/releases); build lokal tidak pernah dirilis.

## Build sendiri

<details>
<summary><b>Persiapan alat (sekali saja)</b></summary>

<br>

`whisper.cpp` ikut dikompilasi dari C++, jadi selain Rust dan Node.js dibutuhkan beberapa alat tambahan:

| Alat | Kegunaan | Pasang (winget) | Pasang (scoop) |
| --- | --- | --- | --- |
| Visual Studio Build Tools (workload C++) | Compiler dan linker MSVC | `winget install Microsoft.VisualStudio.2022.BuildTools --override "--wait --passive --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended"` | (tidak ada) |
| CMake | Membangun whisper.cpp | `winget install Kitware.CMake` | `scoop install cmake` |
| LLVM (libclang) | `bindgen` membaca header whisper.cpp | `winget install LLVM.LLVM` | `scoop install llvm` |
| Rust stable (toolchain MSVC) | Backend | `winget install Rustlang.Rustup` | `scoop install rustup-msvc` |
| Node.js 18+ | Tauri CLI | `winget install OpenJS.NodeJS.LTS` | `scoop install nodejs-lts` |

Setelah semua terpasang, jalankan skrip pengecekan. Skrip ini juga mengisi `LIBCLANG_PATH` otomatis jika LLVM ditemukan (termasuk LLVM dari scoop):

```powershell
npm run cek
```

Jika muncul error `Unable to find libclang`, jalankan `npm run cek`, tutup lalu buka ulang terminal, kemudian build kembali. WebView2 sudah tersedia bawaan di Windows 11.

</details>

```powershell
npm install
npm run dev      # mode pengembangan
npm run build    # installer NSIS + MSI di src-tauri/target/release/bundle
```

Untuk Whisper lokal dengan akselerasi GPU Vulkan (butuh [Vulkan SDK](https://vulkan.lunarg.com/)): `npm run tauri build -- --features gpu-vulkan`.

Installer resmi dibangun oleh GitHub Actions. Setiap push ke `main` menghasilkan rilis baru; build dari commit tertentu bisa diunduh di tab *Actions* sebagai artifact `jarvis-windows-...` (perlu login GitHub, berlaku 14 hari).

<details>
<summary><b>Untuk maintainer: kunci pembaruan otomatis</b></summary>

<br>

Agar CI bisa menandatangani paket pembaruan, pemilik repo membuat pasangan kunci sekali di folder repo:

```powershell
npx tauri signer generate -w "$HOME\.tauri\jarvis.key"
```

Lalu tambahkan tiga secret di *Settings > Secrets and variables > Actions*:

| Secret | Isi |
| --- | --- |
| `TAURI_SIGNING_PRIVATE_KEY` | Isi file `jarvis.key` |
| `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` | Kata sandi saat membuat kunci |
| `TAURI_UPDATER_PUBKEY` | Isi file `jarvis.key.pub` |

Simpan `jarvis.key` dengan aman. Jika hilang, instalasi lama tidak bisa memverifikasi pembaruan otomatis dan harus dipasang ulang manual. Tanpa ketiga secret ini, CI tetap membangun installer biasa tanpa fitur update otomatis.

</details>

<details>
<summary><b>Struktur kode</b></summary>

<br>

```text
src-tauri/
  src/lib.rs         # setup aplikasi, plugin, dan daftar command Tauri
  src/assistant.rs   # mesin status: idle -> listening -> thinking -> speaking
  src/overlay.rs     # model pulau: status asisten + lagu yang tampil
  src/island_view.rs # pulau native: Win32 + DirectComposition + Direct2D/DirectWrite
  src/island_anim.rs # animasi pulau dan pilihan tampilan (bisa dites di semua OS)
  src/island.rs      # lagu yang sedang diputar dari event Windows Media Session
  src/tray.rs        # ikon dan menu system tray
  src/windows.rs     # jendela pengaturan dan perilaku tutup ke tray
  src/hotkey.rs      # pintasan global (bawaan Ctrl+Space)
  src/settings.rs    # penyimpanan pengaturan di config.toml
  src/commands.rs    # command yang dipanggil UI lewat invoke
  src/ear/           # mikrofon, resample, openWakeWord, Silero VAD, STT Groq/Gemini/Whisper, unduh model
  src/hands/         # pengurai perintah, aksi Windows, tutup jendela, Spotify/YouTube, musik lokal
  src/voice.rs       # proses latar Piper TTS (streaming per kalimat) dan pemutar audio cpal
  src/brain.rs       # klien AI OpenAI-compatible (Gemini, Groq) + tool calling
  src/memory.rs      # memori fakta kecil (facts.json)
  src/wiki.rs        # cadangan jawaban dari Wikipedia
  src/briefing.rs    # briefing pagi: cuaca, jadwal iCal, berita
  src/context.rs     # clipboard dan jendela aktif (hanya kalau diminta)
  src/misses.rs      # catatan perintah yang tidak dikenali
  src/spotify.rs     # pencarian lagu Spotify
  src/history.rs     # riwayat percakapan lokal (history.jsonl)
  src/setup.rs       # unduh model otomatis saat pertama jalan
  src/updater.rs     # cek dan pasang pembaruan dari GitHub Releases
  src/crashlog.rs    # jarvis.log, panic hook, dan handler crash native Windows
  src/net.rs         # klien HTTP bersama
training/            # notebook Colab untuk melatih model wake word custom
worker/              # Cloudflare Worker opsional untuk pencarian Spotify
ui/
  settings/          # jendela pengaturan
  shared/tokens.css  # token desain Astryx
docs/assets/         # gambar untuk README
```

File data lokal:

- Pengaturan: `%APPDATA%\id.gogojarvis.app\config.toml`
- Model, riwayat (`history.jsonl`), memori (`facts.json`), dan log: `%LOCALAPPDATA%\id.gogojarvis.app\`

</details>

## Kredit

Jarvis memakai proyek open source berikut:

- [Tauri](https://tauri.app/) untuk aplikasi desktop dan installer
- [openWakeWord](https://github.com/dscripka/openWakeWord) untuk deteksi "Hey Jarvis", dijalankan dengan [tract](https://github.com/sonos/tract)
- [Silero VAD](https://github.com/snakers4/silero-vad) untuk deteksi suara
- [whisper.cpp](https://github.com/ggerganov/whisper.cpp) lewat [whisper-rs](https://github.com/tazz4843/whisper-rs) untuk pengenalan suara offline
- [Piper](https://github.com/rhasspy/piper) untuk suara balasan
- [Astryx](https://astryx.atmeta.com/) untuk token desain antarmuka
- [Open-Meteo](https://open-meteo.com/) untuk cuaca di briefing pagi

## Lisensi

[MIT](LICENSE) © 2026 GogoJarvis contributors
