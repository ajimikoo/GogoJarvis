# Contoh kalimat perintah lokal

Satu file per perintah. Nama file = label perintah, dan harus terdaftar di
`src/hands/skills.rs` (tes `skills_match_data_files` gagal kalau tidak), lengkap
dengan balasannya di `data/replies.json`.

`build.rs` melatih jaringan saraf mini dari semua file `*.txt` di sini setiap
kali isinya berubah. Hasilnya (sekitar 30 KB) tertanam di aplikasi.

- Satu kalimat per baris, huruf besar/kecil dan tanda baca bebas.
- Baris diawali `#` adalah komentar.
- `none.txt` berisi kalimat yang **bukan** perintah lokal (pertanyaan, obrolan,
  perintah yang butuh nama aplikasi atau judul). Tanpa contoh ini model akan
  memaksakan tebakan.
- Perintah yang butuh isi bebas (buka X, cari X, ketik X, ingat X, putar judul X)
  sengaja tidak ditebak model; aturan di `intent.rs` dan AI yang menanganinya.

## Menambah contoh dari pemakaian sehari-hari

GogoJarvis mencatat setiap tebakan di
`%LOCALAPPDATA%\id.gogojarvis.app\logs\guesses.jsonl` (kalimat, label, keyakinan,
diterima atau tidak, dan siapa yang akhirnya menjawab), dan perintah yang tidak
dikenali di `misses.jsonl` (juga terlihat di Pengaturan → Riwayat). Kalimat yang
sering muncul tapi ditebak salah atau ditolak bisa disalin ke file yang cocok di
sini.
