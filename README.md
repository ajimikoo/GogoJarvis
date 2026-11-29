<div align="center">

<img src="docs/assets/banner.svg" alt="Jarvis, asisten suara Windows di system tray" width="100%">

<p>
  <a href="https://github.com/ajimikoo/GogoJarvis/releases/latest"><img alt="Rilis terbaru" src="https://img.shields.io/github/v/release/ajimikoo/GogoJarvis?style=flat-square&color=19e6ff&labelColor=0b0f16&label=rilis"></a>
  <a href="https://github.com/ajimikoo/GogoJarvis/releases"><img alt="Unduhan" src="https://img.shields.io/github/downloads/ajimikoo/GogoJarvis/total?style=flat-square&color=19e6ff&labelColor=0b0f16&label=unduhan"></a>
  <a href="LICENSE"><img alt="Lisensi MIT" src="https://img.shields.io/github/license/ajimikoo/GogoJarvis?style=flat-square&color=ff3d6e&labelColor=0b0f16&label=lisensi"></a>
  <img alt="Windows 10/11" src="https://img.shields.io/badge/Windows-10%20%7C%2011-eef2f6?style=flat-square&labelColor=0b0f16&logo=windows&logoColor=eef2f6">
  <img alt="Rust + Tauri 2" src="https://img.shields.io/badge/Rust-Tauri%202-eef2f6?style=flat-square&labelColor=0b0f16&logo=tauri&logoColor=19e6ff">
</p>

**Bilang "Hey Jarvis", ucapkan perintah, selesai.**<br>
Jarvis diam di system tray, membuka aplikasi, mengatur musik, mengetik untukmu, dan menjawab pertanyaan,<br>
lalu membalas dengan suara lewat pulau kecil di tepi atas layar.

<a href="https://github.com/ajimikoo/GogoJarvis/releases/latest"><img alt="Unduh untuk Windows" src="https://img.shields.io/badge/Unduh_untuk_Windows-19e6ff?style=for-the-badge&logo=windows&logoColor=07080c"></a>

<sub>Gratis · Open source · Tanpa akun · Tanpa admin</sub>

<br><br>

<img src="docs/assets/preview.svg" alt="Pulau Jarvis di tepi atas layar saat mendengarkan perintah" width="100%">

</div>

<br>

## Kenapa Jarvis

<table>
<tr>
<td width="33%" valign="top">

### 🎙️ Ringan saat diam
Yang menyala terus hanya deteksi wake word kecil di CPU. Pengenalan suara baru jalan setelah kamu memanggil, jadi PC tetap enteng.

</td>
<td width="33%" valign="top">

### ⚡ Cepat tanpa AI
Buka aplikasi, atur volume, kunci layar, putar Spotify, dan puluhan perintah lain dijalankan langsung tanpa menunggu internet.

</td>
<td width="33%" valign="top">

### 🧠 Pintar kalau perlu
Sambungkan Gemini atau Groq dengan API key sendiri untuk pertanyaan bebas. AI bisa langsung menjalankan aksi di Windows.

</td>
</tr>
<tr>
<td valign="top">

### 🔊 Suara lokal
Balasan diucapkan Piper TTS di PC kamu, dengan suara Indonesia dan Inggris. Jawaban AI mulai terdengar kalimat per kalimat.

</td>
<td valign="top">

### 🔒 Privasi dulu
Wake word, suara balasan, riwayat, dan memori semuanya lokal. Mau offline penuh? Pilih Whisper lokal. [Detail privasi](PRIVACY.md)

</td>
<td valign="top">

### 🏝️ Pulau di tepi layar
Pulau hitam menyatu dengan tepi atas layar, digambar native dengan Direct2D. Saat diam, ia jadi pemutar mini untuk lagu yang sedang diputar.

</td>
</tr>
</table>

## Coba ucapkan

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

Aksi berisiko seperti shutdown, restart, dan matikan layar selalu meminta konfirmasi "ya" dulu. Kamu juga bisa menambah perintah sendiri di Pengaturan.

## Mulai dalam 3 langkah

1. **Unduh dan pasang.** Ambil `Jarvis_x.y.z_x64-setup.exe` dari [Releases](https://github.com/ajimikoo/GogoJarvis/releases/latest). Installer berjalan di level pengguna, tidak butuh hak admin.
2. **Biarkan Jarvis menyiapkan diri.** Saat pertama jalan, Jarvis langsung ke tray dan mengunduh model wake word, Silero VAD, dan suara Piper (sekitar 85 MB, sekali saja).
3. **Isi satu API key (opsional).** Klik ikon tray, buka *Model AI*, tempel key [Gemini](https://aistudio.google.com/apikey) atau [Groq](https://console.groq.com/keys), lalu *Tes koneksi*. Key yang sama dipakai untuk pengenalan suara cloud.

Tanpa API key pun Jarvis tetap bisa menjalankan perintah Windows dan menjawab lewat Wikipedia. Untuk mode offline penuh, ganti pengenalan suara ke *Lokal* dan unduh model Whisper.

> [!NOTE]
> Installer belum ditandatangani sertifikat code signing, jadi SmartScreen bisa memberi peringatan. Klik *More info* lalu *Run anyway*. Lihat [Code signing policy](#code-signing-policy).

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

## Code signing policy

> Ringkasan: installer Windows rencananya akan ditandatangani lewat program gratis SignPath Foundation. Saat ini installer **belum** ditandatangani.

Windows installers of Jarvis are planned to be signed through the free code signing program of the [SignPath Foundation](https://signpath.org/). Until that is approved and set up, releases are **not yet signed**. Once it is active:

- Free code signing will be provided by [SignPath.io](https://about.signpath.io/), certificate by [SignPath Foundation](https://signpath.org/).
- Only installers built by GitHub Actions from this repository's `main` branch (the *Release* step in [`ci.yml`](.github/workflows/ci.yml)) will be submitted for signing. Locally built binaries are never signed.
- Every signing request will be approved manually by an approver listed below.

### Team roles

| Role | Members |
| --- | --- |
| Committers and reviewers | [ajimikoo](https://github.com/ajimikoo) |
| Approvers | [ajimikoo](https://github.com/ajimikoo) |

Contributions from people outside this list arrive as pull requests and are reviewed by a committer before they are merged.

### Privacy

This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it. Speech and text are sent to Groq or Google Gemini only after the user enters their own API key for that service; everything else stays on the user's computer. See [PRIVACY.md](PRIVACY.md) for the full list.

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

## Terima kasih

Jarvis berdiri di atas proyek-proyek open source ini:

- [Tauri](https://tauri.app/) untuk aplikasi desktop dan installer
- [openWakeWord](https://github.com/dscripka/openWakeWord) untuk deteksi "Hey Jarvis", dijalankan dengan [tract](https://github.com/sonos/tract)
- [Silero VAD](https://github.com/snakers4/silero-vad) untuk deteksi suara
- [whisper.cpp](https://github.com/ggerganov/whisper.cpp) lewat [whisper-rs](https://github.com/tazz4843/whisper-rs) untuk pengenalan suara offline
- [Piper](https://github.com/rhasspy/piper) untuk suara balasan
- [Astryx](https://astryx.atmeta.com/) untuk token desain antarmuka
- [Open-Meteo](https://open-meteo.com/) untuk cuaca di briefing pagi

## Lisensi

[MIT](LICENSE) © 2026 ajimikoo
