# Aksesibilitas

GogoJarvis dibuat supaya PC bisa dipakai lewat suara. Halaman ini mencatat apa yang sudah ada, apa yang belum, dan cara melapor kalau ada yang menghalangimu.

## Yang sudah ada

**Kontrol suara**

- Perintah dijalankan tanpa menyentuh keyboard atau mouse: ucapkan wake word (mis. “Hey Jarvis” atau “Hey Luna”), lalu perintahnya.
- Bunyi "ting" pendek menandakan GogoJarvis siap mendengar. Bisa dimatikan di Pengaturan > Suara.
- GogoJarvis bisa mengetikkan teks yang kamu ucapkan ke jendela yang sedang aktif (dikte).
- Ucapkan wake word saat GogoJarvis bicara untuk memotongnya.

**Keyboard**

- Pintasan bicara (bawaan `Ctrl+Space`) bisa diganti di Pengaturan > Umum, misalnya ke `Alt+J`.
- Tekan pintasan saat GogoJarvis bicara untuk memotongnya.
- Jendela Pengaturan dan panel tray bisa dipakai dengan `Tab`, dan elemen yang sedang fokus diberi garis tepi yang jelas.

**Suara balasan**

- Kecepatan bicara bisa diatur dari 50% sampai 200%, volumenya juga.
- Mesin suara bisa dipilih: suara Windows atau Piper.

**Tampilan**

- Pulau di tepi atas layar menampilkan teks ucapanmu dan balasan GogoJarvis selagi diucapkan, jadi balasan bisa dibaca tanpa mendengar.
- Lama pulau tetap tampil bisa diatur (2, 4, atau 8 detik). Balasan yang terlewat bisa dibaca lagi di Pengaturan > Riwayat.
- Pulau mengikuti skala tampilan Windows (DPI).
- Pengaturan dan panel tray mengikuti tema terang/gelap Windows, dan animasinya dimatikan kalau Windows diatur untuk mengurangi animasi.
- Tombol on/off di Pengaturan dan tombol bisukan mikrofon di tray punya label untuk pembaca layar.

## Keterbatasan yang diketahui

- **Belum bisa mengetik perintah.** Semua perintah masih harus diucapkan. Pintasan hanya memulai sesi mendengar.
- **Pulau tidak terbaca pembaca layar.** Pulau digambar langsung dengan Direct2D, bukan elemen UI biasa, jadi Narrator dan NVDA tidak bisa membacanya. Balasan tetap terdengar lewat suara GogoJarvis.
- **Animasi pulau** tidak mengikuti pengaturan "kurangi animasi" di Windows, dan warnanya tidak berubah dalam mode kontras tinggi.
- **Pengaturan belum diuji dengan pembaca layar.** Slider kecepatan dan volume belum punya label yang terbaca, dan daftar tab belum bisa dipindah dengan tombol panah.
- **Bahasa:** pengenalan suara dan perintah lokal disetel untuk Bahasa Indonesia dan Inggris.

## Melapor

Kalau ada bagian GogoJarvis yang tidak bisa kamu pakai, [buka issue dengan label accessibility](https://github.com/ajimikoo/GogoJarvis/issues/new?template=bug_report.yml&labels=accessibility). Sebutkan alat bantu yang kamu pakai (misalnya NVDA, Narrator, kaca pembesar, atau kontrol suara Windows) dan bagian mana yang menghalangi. Laporan seperti ini membantu menentukan keterbatasan mana yang dikerjakan duluan.
