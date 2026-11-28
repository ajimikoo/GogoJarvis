# Jarvis (GogoJarvis)

Asisten suara lokal untuk Windows. Jarvis berjalan di system tray, dipanggil dengan prefix suara
satu kata (misalnya "Jarvis, buka Chrome"), membalas dengan suara, dan menampilkan percakapan di
pulau kaca transparan di tengah layar.

Dibangun dengan **Tauri 2 + Rust**; UI memakai token desain [Astryx](https://astryx.atmeta.com/).

## Status

| Tahap | Isi | Status |
| --- | --- | --- |
| 1. Kerangka | Tray, autostart, tutup ke tray, satu instance, overlay pulau kaca, pintasan Ctrl+Space, pengaturan dasar | Sedang dikerjakan |
| 2. Telinga | Mikrofon, prefix suara (openWakeWord), VAD, Whisper | Belum |
| 3. Tangan dan suara | Tabel perintah, buka aplikasi/URL/sistem, suara Piper | Belum |
| 4. Otak | Gemini API atau Ollama lokal, tool calling, konfirmasi aksi berisiko | Belum |
| 5. Rapikan | Riwayat, unduh model saat pertama jalan, installer | Belum |

## Menjalankan

Kebutuhan: Windows 10/11, [Rust](https://rustup.rs) stable, Node.js 18+, dan WebView2 (sudah ada di Windows 11).

```powershell
npm install
npm run dev      # mode pengembangan
npm run build    # installer NSIS + MSI di src-tauri/target/release/bundle
```

Setelah jalan: ikon Jarvis muncul di tray. Tekan **Ctrl+Space** (atau "Bicara sekarang" di menu tray)
untuk melihat overlay memutar percakapan contoh. Di tahap 1 belum ada audio.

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
ui/
  overlay/           # pulau kaca
  settings/          # jendela pengaturan
  shared/tokens.css  # token Astryx
```

Pengaturan disimpan di `%APPDATA%\id.gogojarvis.app\config.toml`.
