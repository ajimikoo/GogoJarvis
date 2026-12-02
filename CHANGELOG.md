# Changelog

Catatan perubahan GogoJarvis, versi terbaru di atas. Bagian versi di file ini juga dipakai
sebagai catatan rilis di GitHub.

## 0.14.1
### Perbaikan
- Menyamakan seluruh layout Dynamic Island (Idle, Hub, Player, Timer, Calendar, Download, HUD Peek, Drop Shelf) agar presisi sesuai desain Apple-style.
- Menyempurnakan ekstraksi warna adaptif sampul album dengan agregasi 12 bucket hue serta peningkatan kontras.

### Bug fix
- Memperbaiki tombol `×` pada Drop Shelf agar selalu bisa diklik untuk menutup rak.
- Memperbaiki kedipan/getar saat mengarahkan kursor dari mode siaga ke Hub.

## 0.14.0
### Baru
- Memperbarui tampilan Dynamic Island bergaya Apple: latar hitam murni, animasi **Spring Physics**, **Split Live Activity**, **Drop Shelf**, serta indikator privasi kamera/mikrofon.
- Menambahkan pintasan kontrol utama **Dynamic Island** dan **Jarvis** di bagian paling atas menu **Pengaturan**, serta mengaktifkan jam dan baterai sebagai bawaan.

## 0.13.0
### Perbaikan
- Membisukan mikrofon Jarvis secara bawaan saat aplikasi dibuka dan menampilkan status ikon mikrofon di menu tray.

## 0.12.0
### Perbaikan
- Menyederhanakan deteksi drag-and-drop dan fokus jendela agar Dynamic Island tetap responsif di berbagai aplikasi.

## 0.11.1
### Perbaikan
- Memperbesar ikon aplikasi di taskbar, menu tray, dan header **Pengaturan** agar sejajar dengan aplikasi lain.
- Merapikan tampilan tab **Changelog** dengan kategori **Baru**, **Perbaikan**, dan **Bug fix** serta format teks yang lebih jelas.
- Merombak menu **Pengaturan** menjadi kategori `Jarvis`, `Dynamic Island`, dan `Info & Log` lengkap dengan pencarian instan, judul grup, opsi bersyarat, dan dropdown bertema.

### Bug fix
- Menyembunyikan tombol **Perbarui** di menu tray ketika aplikasi sudah memakai versi terbaru.
- Memperbaiki respons sorot garis Dynamic Island saat jendela dimaksimalkan.
- Menyelaraskan daftar **Persona per wake word** hanya ke prefix aktif (`Hey Jarvis`, `Hey Luna`, `Alexa`), menambah tombol reset bawaan, dan melengkapi balasan `Luna`/`Alexa`.

## 0.11.0
### Baru
- Mengganti nama aplikasi menjadi **GogoJarvis** dan mencopot instalasi lama saat update otomatis.
- Identitas baru maskot **Gogo-Sprout** bernuansa biru Cobalt di ikon aplikasi, tray, Pengaturan, dan Dynamic Island.

### Bug fix
- Sapaan pembuka tidak lagi muncul di atas aplikasi layar penuh.
- Setelan kehalusan animasi `15 fps` / `30 fps` kini berlaku juga pada kartu jawaban.
- Maskot langsung melek di awal jeda siaga baru dan langsung bergeser ke tengah saat indikator baterai hilang.

## 0.10.0
### Baru
- Dua bentuk Dynamic Island di Pengaturan > Umum: `Notch` (menempel di atas) atau `Capsule` (melayang).
- Seret-lepas file teks, kode, atau gambar langsung ke Dynamic Island untuk diringkas AI.
- Dikte cepat dengan menahan `RightCtrl` agar teks langsung ditempel di posisi kursor tanpa mengubah clipboard.
- Tatapan maskot mengikuti kursor di zona `360 px` saat siaga dan parkir saat tidur; garis layar penuh tembus klik sampai disentuh.

### Perbaikan
- Panel tray menampilkan tombol pasang update dan memangkas memori saat jendela tertutup.
- Pembacaan status API key memakai cache RAM sehingga lebih ringan.

### Bug fix
- Durasi sembunyikan overlay 2 detik di notifikasi kembali berfungsi dan VAD melewatkan pemrosesan saat wake word belum terpanggil.

## 0.8.4
### Perbaikan
- Lebar pemutar mini Dynamic Island kini menyesuaikan panjang judul lagu atau lirik aktif, dengan posisi jam lebih rapat ke tepi kanan.
- Pembaruan otomatis menunggu aplikasi diam alih-alih melewati siklus 6 jam.

### Bug fix
- Notifikasi pembaruan dan Windows kini tetap tampil saat jendela lain di-maximize, dan durasi tampil kartu update hanya dihitung saat terlihat di layar.

## 0.8.0
### Baru
- Model **Hey Jarvis v2 (BETA)** di Pengaturan > Prefix suara yang diunduh sekali (~8 MB) dan berjalan offline lewat `tract`.

## 0.7.0
### Baru
- Notifikasi update di Dynamic Island dengan kartu tombol **Pasang** / **Nanti** serta status mengunduh, memasang, dan selesai diperbarui.
- Cincin baterai di mode musik ringkas (mati secara bawaan, dapat dinyalakan di Pengaturan).
- Penomoran versi rilis mengikuti penanda `[major]`, `[minor]`, dan `[patch]` di judul PR.

### Perbaikan
- Mode musik ringkas lebih ringan saat diam, daftar wake word dirapikan (`Hey Jarvis`, `Hey Luna`, `Alexa`), dan menu tray diberi sorotan hover serta ikon merah saat dibisukan.

## 0.6.39
### Baru
- Banner notifikasi menampilkan ikon asli aplikasi Windows (huruf awal bila tidak tersedia).
- Tampilan mendengarkan menampilkan ucapan langsung; pemutar musik mendapat efek hover dan kursor tangan.

### Perbaikan
- Dynamic Island memakai satu aksen warna seragam, tinggi konsisten, dan kartu jawaban lebih ringkas.
- Wake word beralih penuh ke model siap pakai (pengaturan lama otomatis pindah ke `Hey Jarvis`).

## 0.6.38
### Baru
- Lirik sinkron opsional (LRCLIB + cache lokal) dan HUD volume singkat yang senyap saat layar penuh.
- Perintah suara baru: tanya cuaca atau jadwal terpisah, cek baterai, bacakan notifikasi terakhir, dan salin jawaban terakhir ke clipboard.
- Pencarian, tombol salin, muat bertahap di Riwayat, tombol `+` pada ucapan tak dikenali, serta ekspor/impor perintah kustom (JSON).

### Perbaikan
- Pengenalan perintah majemuk lebih akurat dan latensi pengenalan suara Gemini serta audio siaga lebih ringan.

## 0.6.29
### Baru
- Potong jawaban asisten dengan suara (barge-in) lewat wake word saat asisten sedang bicara, dengan peredam gema ~0,1% CPU.
- Tab **Timer & alarm** di Pengaturan dengan hitung mundur tampil di pulau saat siaga.

### Perbaikan
- Wake word dua tahap menurunkan pemakaian CPU di ruangan tenang sekitar 97%.
- Tema kembali ke palet bersih netral pada mode terang maupun gelap.

## 0.6.23
### Perbaikan
- Status bisu mikrofon diingat kembali ketika aplikasi dibuka ulang.

## 0.6.22
### Baru
- Mata maskot Dynamic Island berkedip saat siaga dan mengikuti kursor; panel pemutar menampilkan sampul dan kontrol lagu Spotify/YouTube.

### Perbaikan
- Pergeseran posisi lagu kurang dari 2 detik saat dijeda langsung terlihat di panel pemutar.

## 0.6.21
### Baru
- Pilihan suara **Otomatis**, **Windows**, dan **Piper** di Pengaturan.
- Perintah jendela (`minimize`, `maximize`, `minimize semua jendela` untuk menampilkan desktop).

### Perbaikan
- Klik kanan ikon tray membuka panel menu cepat; saat mikrofon dibisukan, perangkat mic dilepas penuh agar indikator mikrofon Windows padam.
- Pemahaman perintah bahasa Indonesia dan Inggris diperluas termasuk perintah lanjutan.

## 0.6.20
### Perbaikan
- Pemutaran Spotify langsung melalui aplikasi desktop tanpa Client ID/Secret maupun Worker tambahan.

## 0.6.19
### Perbaikan
- Penerapan konsisten palet tema pada logo, Dynamic Island, ikon, dan Pengaturan.

## 0.6.18
### Baru
- Tambahan pilihan wake word siap pakai `Hey Luna`.

## 0.6.17
### Perbaikan
- Otomatisasi penaikan versi installer Windows setiap perubahan masuk ke branch utama.

## 0.6.16
### Baru
- Dukungan persentase spesifik pada perintah volume (mis. `naikkan volume 20 persen`).

### Perbaikan
- Mikrofon headset diprioritaskan otomatis; aplikasi tetap berjalan di tray saat Pengaturan ditutup; dukungan pencarian protokol Spotify desktop; build installer paralel.

## 0.6.15
### Bug fix
- Mengatasi mikrofon putus-sambung (`xrun` WASAPI) pada perangkat audio tertentu serta memperbaiki pembatalan sesi dan pemeriksaan pembaruan.

## 0.6.14
### Perbaikan
- Ikon aplikasi dan tray transparan tanpa kotak latar serta otomatis mengikuti tema taskbar terang/gelap Windows.

## 0.6.13
### Baru
- Tampilan overlay **Dynamic Island** berbasis Direct2D (dengan pemutar mini otomatis dan hitung mundur jawaban balik).
- Deteksi suara **Silero VAD** (~1 MB), pembicaraan streaming per kalimat, perintah dikte dasar, serta pembacaan clipboard/jendela aktif saat diminta.
- Nada "ting" singkat saat wake word terdengar dan pintasan `Ctrl+Space` untuk memotong suara asisten.

### Perbaikan
- Dukungan Ollama dihapus, menyisakan **Gemini** dan **Groq** di Pengaturan > Model AI.

## 0.6.12
### Baru
- Memori fakta pribadi lokal (maks. 50 fakta), cadangan jawaban Wikipedia, pemutaran musik dari folder lokal, briefing pagi, persona per wake word, catatan ucapan tak dikenali, dan pengenalan suara lewat Gemini.

### Perbaikan
- OpenRouter dihapus dari daftar penyedia AI; opsi lama `Cloud` diganti menjadi **Otomatis**.

### Bug fix
- Perbaikan pemanggilan fungsi pencatat crash yang sebelumnya membuat build gagal.

## 0.6.11
### Bug fix
- Pemulihan otomatis saat mikrofon dicabut/berganti, kalimat > 7 detik tetap terbaca, kata biasa tidak lagi memicu perintah sistem secara keliru, penutupan jendela lebih akurat, dan speaker suara tidak lagi macet saat berpindah perangkat.

## 0.6.10
### Baru
- Menutup aplikasi atau tab browser lewat suara, perintah majemuk dua langkah, dan menu **Changelog** di Pengaturan.

### Perbaikan
- Kepatuhan AI pada pemanggilan aksi tool dan kelengkapan log diagnosa.

## 0.6.9
### Perbaikan
- Pengenalan suara cloud lewat Groq sebagai bawaan (Whisper lokal tetap opsional), pesan error API key yang lebih jelas, dan penghematan RAM saat Pengaturan ditutup ke tray.

## 0.6.8
### Perbaikan
- Installer difokuskan ke build CPU tanpa ketergantungan akselerasi GPU.

## 0.6.7
### Baru
- Wake word bawaan `Hey Jarvis` langsung siap pakai tanpa perlu pelatihan model manual.

## 0.6.6
### Bug fix
- Whisper tidak lagi salah menangkap contoh kalimat perintah atau keheningan sebagai perintah, dan perintah berisiko meminta konfirmasi `"ya"` terlebih dahulu.

## 0.6.5
### Perbaikan
- Pembaruan model bawaan ke **Gemini** dan **Groq** generasi terbaru.

## 0.6.4
### Perbaikan
- Log diagnosa telinga lebih lengkap serta fallback otomatis ke model cadangan saat kuota/antrean AI penuh.

## 0.6.3
### Perbaikan
- Unduhan model mendukung resume otomatis jika koneksi terputus dengan progress bar yang stabil.

## 0.6.2
### Baru
- Pilihan dropdown model AI dari daftar penyedia serta status **Terakhir terdengar** di Pengaturan.

## 0.6.1
### Perbaikan
- Overlay dengan sudut membulat lembut.

## 0.6.0
### Baru
- Pembaruan otomatis langsung melalui GitHub Releases.

## 0.5.1
### Bug fix
- Memperbaiki force close pada CPU tanpa dukungan instruksi tertentu dan menambahkan pencatatan `crash.log`.

## 0.5.0
### Baru
- Rilis perdana: sistem tray, overlay tepi layar, prefix suara, kontrol aplikasi dan sistem Windows, suara Piper, integrasi AI, dan riwayat lokal.
