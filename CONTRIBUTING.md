# Berkontribusi ke GogoJarvis

Perbaikan bug, perintah suara baru, dan laporan yang jelas sama-sama membantu.

## Sebelum mulai

- Cari dulu di [issue](https://github.com/ajimikoo/GogoJarvis/issues) dan branch `main`. Bisa jadi sudah ada yang mengerjakan.
- Untuk perubahan besar (fitur baru, ganti dependensi, ubah alur suara), buka issue dulu supaya arahnya disepakati sebelum kamu menulis banyak kode.

## Menyiapkan build

GogoJarvis hanya berjalan di Windows 10/11. Alat yang dibutuhkan (Build Tools C++, CMake, LLVM, Rust, Node.js) ada di bagian [Build sendiri](README.md#build-sendiri) README. Setelah terpasang:

```powershell
npm run cek      # cek alat dan isi LIBCLANG_PATH
npm install
npm run dev
```

Peta folder kode ada di bagian *Struktur kode* di README yang sama.

## Sebelum membuka PR

Jalankan dari folder `src-tauri`:

```powershell
cargo fmt
cargo clippy --all-targets -- -D warnings
cargo test
```

CI di PR hanya menjalankan `cargo fmt --check`, cek sintaks JavaScript/JSON, dan tes penomoran versi. Build Windows, clippy, dan tes Rust baru jalan setelah merge ke `main`, jadi tolong jalankan sendiri di Windows sebelum minta review.

Beberapa aturan lain:

- **Jangan ubah nomor versi** di `package.json`, `tauri.conf.json`, atau `Cargo.toml`. CI menentukan versi setiap kali build di `main`.
- **Penentuan versi oleh maintainer saat merge.** Gunakan judul PR yang jelas (format Conventional Commits seperti `fix:`, `feat:`, atau `feat!:` didukung otomatis; judul biasa dianggap patch). Maintainer dapat menyesuaikan penanda `[minor]`, `[major]`, atau `[skip release]` saat merge. Penandanya tidak ikut masuk catatan rilis.
- **Changelog:** catatan perubahan di aplikasi dan rilis disusun otomatis oleh CI dari judul PR (dikelompokkan ke *Baru*, *Perbaikan*, dan *Bug fix*). Kalau perlu catatan khusus tulisan tangan untuk versi tertentu, tulis di `CHANGELOG.md` di bawah `## X.Y.Z` dengan subjudul `### Baru`, `### Perbaikan`, atau `### Bug fix` dalam Bahasa Indonesia.
- **Satu PR, satu topik.** PR kecil lebih cepat direview.
- **Privasi:** fitur yang mengirim data ke luar PC harus bisa dimatikan dan dicatat di [PRIVACY.md](PRIVACY.md).
- **Tetap ringan saat diam.** GogoJarvis menyala terus di latar belakang, jadi hindari kerja berat yang berjalan tanpa dipanggil.

Pesan commit dan deskripsi PR boleh Bahasa Indonesia atau Inggris.

## Melapor

- Bug dan usul fitur: pakai [template issue](https://github.com/ajimikoo/GogoJarvis/issues/new/choose).
- Celah keamanan: lapor secara privat, lihat [SECURITY.md](SECURITY.md).

Dengan berkontribusi, kamu setuju karyamu dirilis di bawah [lisensi MIT](LICENSE) dan mengikuti [Kode Etik](CODE_OF_CONDUCT.md).
