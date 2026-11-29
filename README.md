# Jarvis (GogoJarvis)

Asisten suara untuk Windows yang diam di system tray. Panggil dengan "Hey Jarvis" atau pintasan `Ctrl+Space`, ucapkan perintah, lalu Jarvis menjalankannya, membalas dengan suara Piper, dan menampilkan percakapan di pulau kaca transparan di tengah layar.

Dibangun dengan Tauri 2 dan Rust; antarmukanya memakai token desain [Astryx](https://astryx.atmeta.com/). Gratis dan open source dengan lisensi [MIT](LICENSE).

## Apa yang bisa dilakukan

**Mendengar dengan ringan**

- Yang berjalan terus hanya deteksi wake word openWakeWord di CPU (`tract-onnx`, tanpa onnxruntime). Prefix bisa dipilih: Jarvis, Friday, Atlas, Nova, atau Wok. Bunyi "ting" pendek menandakan Jarvis siap mendengar.
- Setelah prefix terdengar atau `Ctrl+Space` ditekan, Silero VAD memotong ucapanmu dengan tepat (kipas, ketikan, dan musik tidak dianggap suara), lalu perintahnya dikenali. Tekan `Ctrl+Space` saat Jarvis bicara untuk memotongnya.
- Pengenalan suara bisa dipilih di Pengaturan > Prefix suara: **Otomatis** (bawaan: Groq kalau API key-nya ada, lalu Gemini, lalu lokal), **Groq**, **Gemini**, atau **Lokal** (Whisper offline, model Base sekitar 60 MB atau Small sekitar 190 MB).

**Perintah Windows tanpa AI**

- Buka dan tutup aplikasi menu Start, folder, situs, atau tab browser; atur volume dan media; cari di Google; cek jam dan tanggal; screenshot; matikan layar, kunci, tidur, restart, dan shutdown (aksi berisiko meminta konfirmasi "ya").
- Perintah majemuk seperti *"buka Spotify dan play music"*, plus tabel perintah buatan sendiri.
- Putar lagu di Spotify desktop tanpa Premium (dikirim lewat Windows Media Session, tanpa Web API kontrol akun), putar video YouTube langsung, atau putar musik dari folder Music.
- Dikte: *"ketik halo, rapat jam 3 ya?"* mengetik teks itu di aplikasi yang sedang aktif.
- Briefing pagi: cuaca (Open-Meteo), jadwal hari ini dari alamat iCal, dan tiga berita utama. Bisa dibacakan otomatis sekali tiap pagi.

**Otak AI opsional**

- Sambungkan **Gemini** (bawaan `gemini-3.8-flash`) atau **Groq** (bawaan `gpt-oss-120b`) dengan API key sendiri untuk pertanyaan bebas dan perintah di luar tabel, lengkap dengan tool calling ke aksi Windows. API key disimpan di Windows Credential Manager.
- Balasan AI diucapkan kalimat per kalimat selagi AI masih menulis, jadi cepat terdengar.
- Clipboard dan jendela aktif hanya dibaca kalau kamu minta, misalnya *"ringkas teks yang aku copy"* atau *"jendela apa ini"*.
- Memori kecil (maksimal 50 fakta, misalnya nama dan lagu favorit) yang tersimpan hanya di PC ini dan bisa dilihat atau dihapus di Pengaturan.
- Kalau AI belum diatur, kuotanya habis, atau sedang gagal, pertanyaan dijawab dengan ringkasan Wikipedia.

**Suara dan tampilan**

- Balasan suara lokal memakai Piper TTS tanpa internet, dengan suara Bahasa Indonesia (`news_tts`) dan Bahasa Inggris (`Alan`, `Lessac`). Tiap wake word bisa punya persona, suara, dan kecepatan sendiri.
- Langsung aktif di system tray saat dibuka (klik ikon tray untuk membuka Pengaturan). Overlay "pulau" menyatu dengan tepi atas layar dan melebar sesuai status (logo J-Wave bergerak saat mendengar, memproses, dan bicara). Digambar native dengan Direct2D tanpa webview, tembus klik, tidak mencuri fokus, dan berhenti menggambar saat diam.
- Pemutar mini: saat Jarvis diam, pulau menampilkan lagu yang sedang diputar (Spotify, YouTube, dan pemutar lain lewat Windows Media Session, digerakkan event tanpa polling), dengan tombol putar/jeda saat kursor di atasnya. Bisa dimatikan di Pengaturan. Percakapan tersimpan lokal di tab Riwayat (maksimal 300 percakapan terakhir).

## Unduh dan jalankan (tanpa build)

Installer Windows dibuat oleh GitHub Actions:

- Versi terbaru dari `main`: buka [Releases > Latest](https://github.com/ajimikoo/GogoJarvis/releases/latest), unduh `Jarvis_x.y.z_x64-setup.exe`, lalu jalankan. Installer berjalan di level pengguna dan tidak butuh hak admin.
- Dari commit tertentu di `main`: buka tab *Actions*, pilih run CI, lalu unduh artifact `jarvis-windows-...` di bagian bawah halaman (perlu login GitHub, berlaku 14 hari).

Installer belum ditandatangani sertifikat Windows, jadi SmartScreen bisa menampilkan peringatan. Klik *More info* lalu *Run anyway* untuk melanjutkan. Lihat [Code signing policy](#code-signing-policy).

### Pemakaian awal

Saat pertama kali dijalankan, Jarvis langsung aktif di system tray dan mengunduh komponen yang diperlukan (model wake word, Silero VAD, dan Piper). Klik ikon Jarvis di tray untuk membuka Pengaturan:

1. **Model AI:** isi API key Gemini ([ambil di sini](https://aistudio.google.com/apikey)) atau Groq ([ambil di sini](https://console.groq.com/keys)), lalu klik *Tes koneksi*. Satu key ini juga dipakai untuk pengenalan suara mode *Otomatis*.
2. **Prefix suara:** "Hey Jarvis" siap pakai tanpa melatih model. Untuk mode offline penuh, ganti pengenalan suara ke *Lokal* lalu unduh model Whisper Base atau Small.
3. **Suara:** pilih suara Piper dan persona per wake word.

Tanpa API key apa pun, Jarvis tetap bisa menjalankan perintah Windows dan menjawab pertanyaan lewat Wikipedia.

### Pembaruan otomatis

Mulai v0.6.0, Jarvis mengecek rilis baru saat mulai dan setiap 6 jam (tab *Umum* > *Pembaruan*). Jika *Perbarui otomatis* aktif, versi baru diunduh dan dipasang saat Jarvis sedang diam.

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

## Build sendiri

### Persiapan alat (sekali saja)

`whisper.cpp` ikut dikompilasi dari C++, jadi selain Rust dan Node.js dibutuhkan tiga alat tambahan:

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

```powershell
npm install
npm run dev      # mode pengembangan
npm run build    # installer NSIS + MSI di src-tauri/target/release/bundle
```

Untuk build Whisper lokal dengan akselerasi GPU Vulkan (butuh [Vulkan SDK](https://vulkan.lunarg.com/)):

```powershell
npm run tauri build -- --features gpu-vulkan
```

## Struktur kode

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
```

File data lokal:

- Pengaturan: `%APPDATA%\id.gogojarvis.app\config.toml`
- Model, riwayat (`history.jsonl`), memori (`facts.json`), dan log: `%LOCALAPPDATA%\id.gogojarvis.app\`

## Privasi

Jarvis tidak punya akun, analitik, atau server sendiri. Rincian apa yang tersimpan lokal dan apa yang dikirim ke Groq, Gemini, atau layanan lain ada di [PRIVACY.md](PRIVACY.md).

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

## Lisensi

[MIT](LICENSE)
