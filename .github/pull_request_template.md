## Jenis versi

<!-- Pilih satu, lalu tulis penandanya di awal judul PR. Judul tanpa penanda dianggap patch.
     Contoh judul: "[minor] Tambah fitur alarm" -->

- [ ] **Patch** (tanpa penanda): perbaikan bug atau perubahan kecil, 0.6.40 → 0.6.41
- [ ] **Minor** `[minor]`: fitur baru yang tidak merusak yang lama, 0.6.40 → 0.7.0
- [ ] **Major** `[major]`: perubahan besar atau yang merusak kebiasaan lama, 0.6.40 → 1.0.0

## Apa yang berubah

<!-- Jelaskan singkat perubahannya dan alasannya. Tulis "Closes #123" kalau menutup issue. -->

## Cara mengetes

<!-- Langkah yang kamu coba di Windows, misalnya perintah suara yang diucapkan dan hasilnya. -->

## Cek sebelum minta review

- [ ] `cargo fmt --check` bersih (di folder `src-tauri`)
- [ ] `cargo clippy --all-targets -- -D warnings` dan `cargo test` lolos di Windows
- [ ] Sudah dicoba lewat `npm run dev`
- [ ] Ada satu baris di `CHANGELOG.md` bagian **Belum dirilis** kalau perubahannya terasa oleh pengguna
- [ ] Nomor versi di `package.json`, `tauri.conf.json`, dan `Cargo.toml` tidak diubah (CI yang mengatur)
