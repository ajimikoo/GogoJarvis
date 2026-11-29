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
