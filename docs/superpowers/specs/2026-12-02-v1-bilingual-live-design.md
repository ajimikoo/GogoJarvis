# Desain Proyek 2 v1.0 GogoJarvis: Bahasa English & Indonesia Live Tanpa Restart

Tanggal: 2026-12-02
Baseline kode: `origin/main` (`569261b`) + Proyek 1 (`2026-12-02-v1-cozy-ux-design.md`)
Status: Draf (menunggu konfirmasi pemilik proyek sebelum lanjut ke Proyek 3: Apple Mac Dock)

## 1. Intent & Alasan

GogoJarvis v1.0 ditujukan agar langsung nyaman dipakai pengguna global maupun Indonesia sejak instalasi pertama. Saat ini setelan `language` sudah mengatur suara dan AI (`id` / `en` / `auto`, default `id`), tetapi seluruh antarmuka (Pengaturan, menu Tray, Dynamic Island, dan teks status) masih berbahasa Indonesia paten. Proyek 2 menyatukan seluruh aplikasi ke sistem bilingual **English & Indonesia** dengan **English sebagai default** dan **pergantian bahasa secara langsung tanpa membuka ulang aplikasi**.

## 2. Goals, Non-Goals, & Anti-Goals

### Goals
- **Satu Bahasa Utama untuk Semuanya:** Pemilih bahasa (`English` | `Indonesia`) di popup **Welcome** dan **Pengaturan > General** langsung mengganti bahasa seluruh tampilan (Welcome, Pengaturan, hasil pencarian setelan, menu & tooltip Tray, serta teks di Dynamic Island) sekaligus menyelaraskan `language` untuk suara, balasan lokal, briefing, Wikipedia, dan AI secara langsung tanpa restart.
- **Default v1.0 `English`:** Instalasi baru (`config.toml` belum ada) otomatis memulai dalam bahasa `English` (UI + STT `en` + suara `voice-en-us` Lessac). Pengguna lama yang sudah punya `config.toml` dengan `language = "id"` tetap dipertahankan bahasanya.
- **Fleksibilitas Lanjutan Tetap Ada:** Di tab *Mic & Dictation* tetap tersedia opsi `Auto-detect` (`auto`) untuk STT bila pengguna ingin berbicara campur ID/EN, sementara tampilan UI tetap mengikuti bahasa utama yang dipilih (`ui_language`: `"en"` | `"id"`).
- **Zero Restart:** Mengganti bahasa di Welcome atau Pengaturan langsung memicu pembaruan live di seluruh jendela yang terbuka, menu tray (`tray::sync_menu_now`), dan Dynamic Island (`island_view::wake`).

### Non-Goals
- Tidak menambahkan bahasa selain English dan Indonesia pada v1.0.
- Tidak menerjemahkan ulang rekaman riwayat obrolan pengguna di `history.jsonl` (hanya label/kontrol UI dan header *History* yang berubah bahasa).

### Tambahan Changelog Dwibahasa
- Sediakan `CHANGELOG.en.md` di root repo (selain `CHANGELOG.md` Bahasa Indonesia) yang dimuat oleh command `changelog(lang)` sehingga tab **Changelog** ikut tampil dalam bahasa **English** atau **Indonesia** secara langsung tanpa restart.

### Anti-Goals
- Meminta pengguna restart aplikasi setelah mengganti bahasa.
- Memutus fungsi pencarian setelan di Pengaturan ketika bahasa diganti ke English (pencarian harus otomatis mencari kamus di bahasa aktif maupun sinonim kunci umum).
- Meninggalkan kata bahasa Indonesia terselip di Tray atau Dynamic Island saat mode English aktif (dan sebaliknya).

## 3. Pendekatan & Arsitektur (Satu Cara Terbaik)

Karena proyek ini tidak memakai bundler/framework eksternal (`script-src 'self'`), pendekatan paling bersih dan ringan adalah:
1. **State Pengaturan (`settings.rs`):**
   - Tambah `pub ui_language: String` (`"en"` | `"id"`, default `"en"` pada fresh install; migrasi untuk `config.toml` lama membaca dari `language` jika `"id"`, atau `"en"` jika `"en"`/`"auto"`).
   - Ubah default `Settings::default()` untuk `language` menjadi `"en"` dan `voice` menjadi `"voice-en-us"`.
   - Tambahkan helper pembaruan bahasa utama (`set_primary_language`): mengganti `ui_language` (`"en"`/`"id"`), menyelaraskan `language`, dan otomatis memindahkan `voice` antara `"voice-id"` dan suara Inggris default (`"voice-en-us"`, tanpa menimpa jika pengguna sudah memakai `"voice-en-gb"`).
2. **Kamus Frontend Bersama (`ui/shared/i18n.js`):**
   - Satu file kamus JS ringan (berisi peta kunci EN & ID) dipakai bersama oleh `ui/welcome/` dan `ui/settings/`.
   - Elemen statis memakai atribut `data-i18n` / `data-i18n-placeholder` / `data-i18n-aria`; string dinamis JS (catatan model, toast, status error, perintah bawaan, label hasil pencarian, dan judul grup pencarian) memanggil helper `t(key, vars)`.
   - Saat event `settings://changed` diterima dengan perubahan `ui_language`, `applyI18n()` langsung me-render ulang teks DOM di Welcome/Settings tanpa reload atau restart.
3. **Kamus Backend Ringan (`src-tauri/src/i18n.rs`):**
   - Kamus `&'static str` terpusat di Rust untuk string Tray (`Aktifkan mikrofon` / `Unmute microphone`, `Pengaturan` / `Settings`, `Keluar` / `Exit`, tooltip tray), Dynamic Island (`Mendengarkan…` / `Listening…`, `Fokus` / `Focus`, `Update tersedia` / `Update available`, tombol `Pasang`/`Install` & `Nanti`/`Later`, label Hub/Drop Shelf/Smart Call/Calendar/HUD, sapaan `mascot::greeting`), **label unduhan setup di `setup.rs`**, serta **pesan miss recovery & error mikrofon (`assistant.rs`)**; sementara banner multi-monitor dan keterangan akibat setelan masuk di `ui/shared/i18n.js`.
   - Menyimpan `pub ui_lang: UiLang` di `overlay::Model` agar `island_view.rs` langsung menggambar bahasa terbaru pada frame berikutnya begitu `overlay::apply_settings` dipanggil.
   - `commands::save_settings` memanggil `tray::reflect_jarvis` (memperbarui label menu tray & tooltip di main thread) dan `overlay::apply_settings` (membangunkan `island_view` untuk menggambar ulang teks Dynamic Island).

## 4. Yang Diserahkan ke Builder

- Penamaan exact kunci i18n antara `ui/shared/i18n.js` dan `src-tauri/src/i18n.rs`.
- Penanganan teks yang berasal dari error Rust `Result<_, String>` di `commands.rs` (diterjemahkan sesuai `ui_language` aktif saat command dipanggil).
- Pembaruan mockup [v1_cozy_mockup.html](file:///C:/Users/ajimiko/.gemini/antigravity/brain/8a0eff08-4cfd-4a35-9351-7c473fdc5941/v1_cozy_mockup.html) bila diperlukan saat menggabungkan pratinjau Proyek 1–3.
