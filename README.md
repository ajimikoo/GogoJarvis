<div align="center">

<img src="docs/assets/banner.png" alt="GogoJarvis, asisten suara Windows di system tray" width="100%">

<p>
  <a href="https://github.com/ajimikoo/GogoJarvis/releases/latest"><img alt="Rilis terbaru" src="https://img.shields.io/github/v/release/ajimikoo/GogoJarvis?style=flat-square&color=2563eb&labelColor=111317&label=rilis"></a>
  <a href="https://github.com/ajimikoo/GogoJarvis/releases"><img alt="Unduhan" src="https://img.shields.io/endpoint?url=https://gist.githubusercontent.com/ajimikoo/37edce0e3f04df2294130ff28432df2f/raw/downloads.json&style=flat-square&color=2563eb&labelColor=111317&label=unduhan"></a>
  <a href="https://github.com/ajimikoo/GogoJarvis/actions/workflows/ci.yml"><img alt="Status build CI" src="https://img.shields.io/github/actions/workflow/status/ajimikoo/GogoJarvis/ci.yml?branch=main&style=flat-square&labelColor=111317&label=build"></a>
  <a href="LICENSE"><img alt="Lisensi MIT" src="https://img.shields.io/github/license/ajimikoo/GogoJarvis?style=flat-square&color=1d4ed8&labelColor=111317&label=lisensi"></a>
  <img alt="Windows 10/11" src="https://img.shields.io/badge/Windows-10%20%7C%2011-1e293b?style=flat-square&labelColor=111317&logo=windows&logoColor=60a5fa">
  <img alt="Rust + Tauri 2" src="https://img.shields.io/badge/Rust-Tauri%202-1e293b?style=flat-square&labelColor=111317&logo=tauri&logoColor=60a5fa">
</p>

**Bilang "Hey Jarvis", ucapkan perintah, selesai.**<br>
GogoJarvis diam di system tray, membuka aplikasi, mengatur musik, mengetik untukmu, dan menjawab pertanyaan,<br>
lalu membalas dengan suara lewat pulau kecil di tepi atas layar.

<a href="https://github.com/ajimikoo/GogoJarvis/releases/latest"><img alt="Unduh untuk Windows" src="https://img.shields.io/badge/Unduh_untuk_Windows-0078d4?style=for-the-badge&logo=data:image/svg%2Bxml;base64,PHN2ZyB4bWxucz0iaHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmciIHZpZXdCb3g9IjAgMCAyNCAyNCI%2BPHBhdGggZmlsbD0id2hpdGUiIGQ9Ik0wIDBoMTEuNHYxMS40SDB6TTEyLjYgMEgyNHYxMS40SDEyLjZ6TTAgMTIuNmgxMS40VjI0SDB6TTEyLjYgMTIuNkgyNFYyNEgxMi42eiIvPjwvc3ZnPg%3D%3D"></a>

<sub>Gratis · Open source · Tanpa akun · Tanpa admin</sub>

<img src="docs/assets/preview-1-jawab.png" alt="Dynamic Island GogoJarvis: kartu jawaban muncul di tepi atas layar" width="100%">

<img src="docs/assets/preview-2-dengar.png" alt="Pulau saat siap, mendengarkan, dan menunggu jawaban" width="100%">

<img src="docs/assets/preview-3-musik.png" alt="Musik ringkas dan pemutar di pulau" width="100%">

<img src="docs/assets/preview-4-info.png" alt="Notifikasi, volume, dan timer di pulau" width="100%">

<img src="docs/assets/preview-5-gaya.png" alt="Gaya Notch dan Capsule, serta garis tipis saat layar penuh" width="100%">

</div>

<br>

## Kenapa GogoJarvis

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
Balasan diucapkan di PC kamu tanpa internet: suara Windows (Microsoft Andika) untuk Bahasa Indonesia, Piper untuk English. Jawaban AI mulai terdengar kalimat per kalimat.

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
| Info cepat | *"jam berapa"*, *"cuaca hari ini gimana"*, *"cek baterai"*, *"briefing pagi"* | Tidak |
| Timer dan alarm | *"setel timer 10 menit"*, *"pasang alarm jam 7 pagi"* | Tidak |
| Dikte | *"ketik halo, rapat jam 3 ya?"* | Tidak |
| Clipboard dan layar | *"bacakan clipboard"*, *"jendela apa ini"* | Tidak |
| Memori | *"ingat bahwa band favoritku Hindia"*, *"apa yang kamu ingat tentang aku"* | Tidak |
| Pertanyaan | *"apa itu lubang hitam"* (Wikipedia kalau AI belum diatur) | Opsional |
| Perintah bebas | *"ringkas teks yang aku copy"*, *"tuliskan balasan sopan bahwa aku telat"* | Ya |
| Majemuk | *"buka Spotify dan play music"* | Tidak |

Aksi berisiko seperti shutdown, restart, dan matikan layar selalu meminta konfirmasi "ya" dulu. Kamu juga bisa menambah perintah sendiri di Pengaturan.

## Mulai dalam 3 langkah

1. **Unduh dan pasang.** Ambil `GogoJarvis_x.y.z_x64-setup.exe` dari [Releases](https://github.com/ajimikoo/GogoJarvis/releases/latest). Installer berjalan di level pengguna, tidak butuh hak admin.
2. **Biarkan GogoJarvis menyiapkan diri.** Saat pertama jalan, GogoJarvis langsung ke tray dan mengunduh model wake word dan Silero VAD. Suara Piper (sekitar 85 MB, sekali saja) hanya diunduh kalau suara Windows untuk bahasamu belum terpasang.
3. **Isi satu API key (opsional).** Klik kanan ikon tray, pilih *Pengaturan*, buka *AI & Chat*, tempel key [Gemini](https://aistudio.google.com/apikey) atau [Groq](https://console.groq.com/keys), lalu *Tes koneksi*. Key yang sama dipakai untuk pengenalan suara cloud.

Tanpa API key pun GogoJarvis tetap bisa menjalankan perintah Windows dan menjawab lewat Wikipedia. Untuk mode offline penuh, ganti pengenalan suara ke *Lokal* dan unduh model Whisper.

> [!NOTE]
> Installer belum ditandatangani sertifikat code signing, jadi SmartScreen bisa memberi peringatan. Klik *More info* lalu *Run anyway*. Lihat [Code signing](#code-signing).

## Pengaturan

| Kategori | Tab | Isinya |
| --- | --- | --- |
| Jarvis | **General** | Jalankan saat Windows menyala, pintasan bicara, pembaruan otomatis, folder log, dan morning briefing |
| Jarvis | **Mic & Dictation** | Wake word (Hey Jarvis, Hey Luna, Alexa, Hey Jarvis v2 BETA), pengenalan suara (*Otomatis*, *Groq*, *Gemini*, *Lokal* Whisper), mikrofon, sensitivitas, serta dikte cepat |
| Jarvis | **TTS & Persona** | Mesin suara (*Otomatis*, *Windows*, *Piper*), pilihan suara, kecepatan, volume, bunyi siap, barge-in, dan persona per wake word |
| Jarvis | **AI & Chat** | Penyedia (Gemini, Groq), API key di Windows Credential Manager, pilihan model, dan memori percakapan |
| Jarvis | **Commands & Kontak** | Tabel perintah buatan sendiri, alias kontak WhatsApp, folder musik, dan daftar ucapan yang sering tidak dikenali |
| Jarvis | **Timer & Alarm** | Timer/alarm aktif serta pilihan atau file nada dering kustom |
| Dynamic Island | **Style & Widget** | Bentuk (*Notch* / *Capsule*), visibilitas saat buka app, kehalusan animasi (60/30/15 fps), pemutar mini, lirik (LRCLIB), HUD volume, jam & baterai |
| Dynamic Island | **Gogo & Notif** | Maskot ekspresif, nama panggilan sapaan, notifikasi Windows di Dynamic Island, dan notif pembaruan |
| Info & Log | **History** | 300 percakapan terakhir, tersimpan lokal |
| Info & Log | **Changelog** | Catatan perubahan tiap versi |

GogoJarvis mengecek rilis baru saat mulai dan setiap 3 jam. Kalau *Perbarui otomatis* aktif, versi baru dipasang saat GogoJarvis sedang diam.

## Privasi

GogoJarvis tidak punya akun, analitik, atau server sendiri.

- **Selalu lokal:** deteksi wake word, suara balasan (Windows atau Piper), riwayat, memori, dan log.
- **Ke cloud hanya kalau kamu atur:** potongan suara perintah dan teks percakapan ke Groq atau Gemini, memakai API key milikmu sendiri.
- **Layanan pihak ketiga lain** hanya dihubungi saat fiturnya dipakai: Wikipedia (pertanyaan tanpa AI), Open-Meteo (cuaca), dan LRCLIB (lirik, mati secara bawaan).
- **Clipboard dan jendela aktif** hanya dibaca kalau kamu memintanya.
- **Uninstall** menghapus entri autostart, dan centang *Delete the application data* menghapus semua data lokal.

Rincian lengkapnya ada di [PRIVACY.md](PRIVACY.md).

## Code signing

Installer GogoJarvis **belum** ditandatangani sertifikat code signing. Installer resmi hanya yang dibangun GitHub Actions dari branch `main` dan diunggah ke [Releases](https://github.com/ajimikoo/GogoJarvis/releases); build lokal tidak pernah dirilis.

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
npm run build    # installer NSIS di src-tauri/target/release/bundle
```

Untuk Whisper lokal dengan akselerasi GPU Vulkan (butuh [Vulkan SDK](https://vulkan.lunarg.com/)): `npm run tauri build -- --features gpu-vulkan`.

Installer resmi dibangun oleh GitHub Actions. Setiap merge ke `main` yang memicu build mendapat nomor versi otomatis. Build ulang commit yang sama memakai nomor yang sama. Installer bisa diunduh di tab *Actions* sebagai artifact `jarvis-windows-...` (perlu login GitHub, berlaku 14 hari).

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
  src/notifications.rs # notifikasi Windows sebagai banner di pulau
  src/app_icon.rs    # ikon aplikasi untuk banner notifikasi
  src/hud.rs         # HUD volume singkat di pulau
  src/lyrics.rs      # lirik sinkron opsional dari LRCLIB
  src/tray.rs        # ikon dan menu system tray
  src/windows.rs     # jendela pengaturan yang dapat dibuka dari tray
  src/hotkey.rs      # pintasan global (bawaan Ctrl+Space)
  src/settings.rs    # penyimpanan pengaturan di config.toml
  src/commands.rs    # command yang dipanggil UI lewat invoke
  src/ear/           # mikrofon, resample, openWakeWord, Silero VAD, STT Groq/Gemini/Whisper, unduh model
  src/hands/         # pengurai perintah, aksi Windows, tutup jendela, Spotify/YouTube, musik lokal
  src/voice.rs       # suara Windows atau Piper TTS (streaming per kalimat) dan pemutar audio cpal
  src/winvoice.rs    # suara bawaan Windows (OneCore), mis. Microsoft Andika
  src/brain.rs       # klien AI OpenAI-compatible (Gemini, Groq) + tool calling
  src/memory.rs      # memori fakta kecil (facts.json)
  src/wiki.rs        # cadangan jawaban dari Wikipedia
  src/briefing.rs    # briefing pagi: cuaca, jadwal iCal, berita
  src/alarm.rs       # timer dan alarm lokal (alarms.json)
  src/context.rs     # clipboard dan jendela aktif (hanya kalau diminta)
  src/misses.rs      # catatan perintah yang tidak dikenali
  src/guesses.rs     # catatan tebakan pengenal perintah lokal
  src/mic_mute.rs    # ingat status bisu mikrofon
  src/history.rs     # riwayat percakapan lokal (history.jsonl)
  src/setup.rs       # unduh model otomatis saat pertama jalan
  src/updater.rs     # cek dan pasang pembaruan dari GitHub Releases
  src/crashlog.rs    # jarvis.log, panic hook, dan handler crash native Windows
  src/net.rs         # klien HTTP bersama
  data/skills/       # contoh kalimat untuk pengenal perintah lokal
ui/
  settings/          # jendela pengaturan
  shared/tokens.css  # token desain Astryx
docs/assets/         # gambar untuk README
```

File data lokal:

- Pengaturan: `%APPDATA%\id.gogojarvis.app\config.toml`
- Model, riwayat (`history.jsonl`), memori (`facts.json`), dan log: `%LOCALAPPDATA%\id.gogojarvis.app\`

</details>

## Kontribusi

Laporan bug, ide perintah suara baru, dan pull request sangat diterima.

- **Lapor bug atau usul fitur:** buka [issue baru](https://github.com/ajimikoo/GogoJarvis/issues/new/choose) dan pilih templatnya.
- **Kirim kode:** baca [CONTRIBUTING.md](CONTRIBUTING.md) dulu. Isinya cara menyiapkan build, perintah yang perlu dijalankan sebelum membuka PR, dan aturan changelog serta nomor versi.
- **Celah keamanan:** jangan lewat issue publik. Laporkan secara privat sesuai [SECURITY.md](SECURITY.md).

Semua kontributor diharapkan mengikuti [Kode Etik](CODE_OF_CONDUCT.md). Catatan aksesibilitas ada di [ACCESSIBILITY.md](ACCESSIBILITY.md).

## Terima kasih

GogoJarvis berdiri di atas proyek-proyek open source ini:

- [Tauri](https://tauri.app/) untuk aplikasi desktop dan installer
- [openWakeWord](https://github.com/dscripka/openWakeWord) untuk deteksi "Hey Jarvis", dijalankan dengan [tract](https://github.com/sonos/tract)
- [Silero VAD](https://github.com/snakers4/silero-vad) untuk deteksi suara
- [whisper.cpp](https://github.com/ggerganov/whisper.cpp) lewat [whisper-rs](https://github.com/tazz4843/whisper-rs) untuk pengenalan suara offline
- [Piper](https://github.com/rhasspy/piper) untuk suara balasan
- [Astryx](https://astryx.atmeta.com/) untuk token desain antarmuka
- [Open-Meteo](https://open-meteo.com/) untuk cuaca di briefing pagi
- [LRCLIB](https://lrclib.net/) untuk lirik sinkron di pulau

## Lisensi

[MIT](LICENSE) © 2026 GogoJarvis contributors
