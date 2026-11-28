# Jarvis (GogoJarvis)

Asisten suara lokal untuk Windows. Jarvis berjalan di system tray, dipanggil dengan prefix suara
satu kata (misalnya "Jarvis, buka Chrome"), membalas dengan suara, dan menampilkan percakapan di
pulau kaca transparan di tengah layar.

Dibangun dengan **Tauri 2 + Rust**; UI memakai token desain [Astryx](https://astryx.atmeta.com/).

## Status

| Tahap | Isi | Status |
| --- | --- | --- |
| 1. Kerangka | Tray, autostart, tutup ke tray, satu instance, overlay pulau kaca, pintasan Ctrl+Space, pengaturan dasar | Selesai |
| 2. Telinga | Mikrofon, deteksi suara, Whisper lokal, prefix suara satu kata | Selesai |
| 2b. Wake word ringan | openWakeWord di Rust (tract), Whisper hanya setelah prefix terdengar | Sedang dikerjakan, model kata perlu dilatih ([training/](training/README.md)) |
| 3. Tangan dan suara | Tabel perintah, buka aplikasi/URL/sistem, suara Piper | Belum |
| 4. Otak | Gemini API atau Ollama lokal, tool calling, konfirmasi aksi berisiko | Belum |
| 5. Rapikan | Riwayat, unduh model saat pertama jalan, installer | Belum |

## Menjalankan

Kebutuhan untuk build: Windows 10/11, [Rust](https://rustup.rs) stable, Node.js 18+,
Visual Studio Build Tools (C++), [CMake](https://cmake.org/download/), dan
[LLVM](https://github.com/llvm/llvm-project/releases) (untuk membangun whisper.cpp).
WebView2 sudah ada di Windows 11.

Build dengan dukungan GPU (Vulkan, butuh [Vulkan SDK](https://vulkan.lunarg.com/)):
`npm run tauri build -- --features gpu-vulkan`.

```powershell
npm install
npm run dev      # mode pengembangan
npm run build    # installer NSIS + MSI di src-tauri/target/release/bundle
```

Setelah jalan: ikon Jarvis muncul di tray. Buka Pengaturan > Prefix suara, unduh model Base
(sekitar 150 MB, sekali saja), lalu ucapkan "Jarvis, buka Chrome". Pulau kaca muncul dan
menampilkan ucapanmu. Tanpa prefix, tekan **Ctrl+Space** lalu ucapkan perintahnya.
Menjalankan perintah dan suara balasan hadir di tahap 3.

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
training/            # notebook Colab untuk melatih model wake word satu kata
ui/
  overlay/           # pulau kaca
  settings/          # jendela pengaturan
  shared/tokens.css  # token Astryx
```

Pengaturan disimpan di `%APPDATA%\id.gogojarvis.app\config.toml`.
