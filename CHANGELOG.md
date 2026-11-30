# Changelog

Catatan perubahan GogoJarvis, versi terbaru di atas. Bagian versi di file ini juga dipakai
sebagai catatan rilis di GitHub.

## Belum dirilis
- Mengganti nama aplikasi menjadi **GogoJarvis** (berikut migrasi installer lama dan shortcut saat auto-update) dengan maskot **Gogo-Sprout** bernuansa **Cobalt** (`#3B82F6` / `#2563EB` terang, `#60A5FA` gelap) di ikon aplikasi, tray, Pengaturan, dan Dynamic Island, serta memperbaiki jadwal fps maskot, sapaan layar penuh, bangun siaga segar, dan pergeseran baterai di Dynamic Island.

## 0.10.0
- Dua bentuk fisik Dynamic Island di Pengaturan > Umum (`Notch` yang menempel di tepi atas layar atau `Capsule` yang melayang terpisah), garis layar penuh yang tembus klik sampai disentuh kursor, tatapan Mochi yang mengikuti kursor di zona 360 px saat siaga dan parkir saat tidur, serta seret-lepas file teks, kode, atau gambar ke Dynamic Island untuk diringkas AI.
- Dikte cepat dengan menahan tombol pemicu (`RightCtrl` bawaan, dapat diubah di Pengaturan > Prefix suara) untuk menempelkan teks ke aplikasi aktif tanpa mengubah clipboard lama, disertai opsi perapian tanda baca lewat AI.
- Panel tray kini menampilkan tombol pasang saat ada pembaruan dan memangkas memori WebView2 saat tertutup; pembacaan status API key memakai cache RAM, durasi sembunyikan overlay 2 detik di notifikasi kembali berfungsi, dan deteksi VAD melewatkan inferensi Silero ONNX saat wake word belum terpanggil.

## 0.8.4
- Dynamic Island di mode pemutar mini kini menyesuaikan lebarnya secara dinamis mengikuti panjang judul lagu atau lirik aktif, dengan posisi jam lebih rapat ke tepi kanan agar tidak menyisakan ruang kosong.
- Notifikasi pembaruan dan notifikasi Windows di Dynamic Island kini tetap muncul saat jendela aplikasi di-maximize, pembaruan otomatis menunggu Jarvis diam alih-alih melewati siklus 6 jam, dan waktu tampil kartu update hanya dihitung saat benar-benar terlihat di layar.

## 0.8.0
- Model Hey Jarvis v2 (BETA) di Pengaturan > Prefix suara: model LiveKit WakeWord yang diunduh sekali (sekitar 8 MB) dan jalan offline lewat `tract`, tanpa model mel/embedding terpisah. Bawaan tetap model Standar; v2 bisa dipilih untuk prefix Hey Jarvis dan kembali ke Standar kapan saja.

## 0.7.0
- Dynamic Island dibuat lebih ringan di mode musik ringkas (cover mini tanpa animasi, CPU nol saat diam), cincin baterai di mode ringkas seukuran cincin "Menunggu jawaban" dan mati secara bawaan (bisa dinyalakan di Pengaturan), serta menu tray diperhalus (sorotan saat hover, ikon merah saat mikrofon dibisukan, dan jarak antar-item).
- Daftar wake word siap pakai dirapikan menjadi Hey Jarvis (bawaan), Hey Luna, dan Alexa.
- Notif update di Dynamic Island (bisa dimatikan di Pengaturan, bawaan nyala): kartu "Update tersedia" dengan tombol Pasang dan Nanti saat pemasangan otomatis mati, baris "Mengunduh…" dan "Memasang…" saat dipasang, lalu "Diperbarui ke vX" sekali setelah Jarvis terbuka lagi. "Nanti" melewati versi itu sampai ada versi berikutnya.
- Penomoran versi rilis kini mengikuti penanda `[major]` / `[minor]` / `[patch]` di judul PR.

## 0.6.39
- Dynamic Island dirapikan di semua mode: satu aksen Amber (warna Spotify, YouTube, dan aplikasi notifikasi dihapus), tinggi seragam, bayangan lembut di bawah pulau, tampilan Mendengarkan yang menampilkan ucapanmu langsung, kartu jawaban lebih ringkas, serta efek hover dan kursor tangan pada tombol pemutar. Banner notifikasi kini memakai ikon asli aplikasi dari Windows (huruf awal bila tidak tersedia).
- Wake word kini memakai model siap pakai (prefix satu kata lama Jarvis, Friday, Atlas, Nova, Wok beserta folder pelatihan model dihapus; pengaturan lama otomatis pindah ke Hey Jarvis, dan model prefix baru diunduh sekali dari Pengaturan > Prefix suara).

## 0.6.38
- Lirik sinkron opsional (LRCLIB + cache lokal) dan HUD volume singkat di Dynamic Island yang otomatis senyap saat layar penuh.
- Perintah suara lokal baru: tanya cuaca atau jadwal terpisah dari briefing, cek baterai, bacakan notifikasi terakhir (on-demand), dan salin jawaban terakhir ke clipboard.
- Perbaikan pengenalan perintah untuk kalimat dengan kata “dan”/koma, prioritas pencarian vs perintah sistem, optimasi latensi Gemini STT & idle audio.
- Pengaturan & tray: pencarian, tombol salin, dan muat bertahap di Riwayat; tombol `+` pada daftar ucapan yang sering tidak dikenali; ekspor/impor perintah buatan sendiri (JSON); serta bingkai tipis di menu tray.

## 0.6.29
- Potong Jarvis dengan suara: ucapkan wake word saat Jarvis sedang bicara untuk memotongnya, tanpa menekan pintasan. Peredam gema membersihkan suara Jarvis sendiri dari mikrofon dan hanya berjalan selama Jarvis bicara (sekitar 0,1% CPU). Bisa dimatikan di Pengaturan > Prefix suara.
- Wake word dua tahap: bagian termahal dari pendeteksi wake word kini hanya berjalan saat ada suara yang menonjol. Di ruangan tenang, CPU untuk mendengarkan wake word turun sekitar 97% dengan akurasi yang sama.
- Timer dan alarm kini tampil di Pengaturan (tab Timer & alarm) untuk dipasang atau dibatalkan manual, dan hitung mundurnya terlihat di pulau saat Jarvis diam.
- Warna kembali ke aksen Grafit + Amber (logo, ikon, pulau, Pengaturan), dengan latar netral: putih polos di mode terang, gelap polos di mode gelap.

## 0.6.23
- Jarvis mengingat status bisu mikrofon saat aplikasi dibuka kembali.

## 0.6.22
- Dynamic Island menampilkan mata maskot yang berkedip saat siaga dan mengikuti kursor. Saat musik diputar, gelombang tetap bergerak dan panel pemutar menampilkan sampul jika tersedia.
- Panel pemutar untuk Spotify dan YouTube menampilkan kontrol lagu serta posisi pemutaran. Saat lagu dijeda, pergeseran posisi kurang dari dua detik juga langsung terlihat.

## 0.6.21
- Pengenal perintah lokal memahami lebih banyak variasi bahasa Indonesia dan Inggris, termasuk lanjutan seperti “lagi dong” atau “yang berikutnya”.
- Pengaturan suara menyediakan pilihan Otomatis, Windows, dan Piper. Mode otomatis memprioritaskan suara Windows untuk bahasa Indonesia.
- Tampilan memakai palet baru dengan aksen oranye.
- Panel tray kini dibuka dengan klik kanan. Klik kiri pada ikon tray tidak melakukan apa pun, dan menu bawaan Windows yang lama diganti panel yang sama.
- Perintah jendela: “Hey Jarvis, minimize Chrome”, “kecilkan jendela ini”, “maximize Word”, atau “maksimalkan jendela” untuk jendela yang sedang aktif. “Minimize semua jendela” menampilkan desktop.
- Saat mikrofon dibisukan, Jarvis benar-benar melepas mikrofon, jadi Windows tidak lagi menampilkan “Microphone used by Jarvis”. Mikrofon dibuka lagi begitu bisu dimatikan, tanpa memuat ulang model.

## 0.6.20
- Spotify diputar langsung lewat aplikasi desktop. Pengaturan Client ID dan Client Secret Spotify serta Worker dihapus.

## 0.6.19
- Palet grafit dan amber diterapkan pada logo, Dynamic Island, ikon, dan Pengaturan.

## 0.6.18
- Menambahkan pilihan wake word siap pakai “Hey Luna”.

## 0.6.17
- Versi installer Windows naik otomatis saat perubahan masuk ke branch utama. Build ulang dari commit yang sama memakai versi yang sama.

## 0.6.16
- Perintah untuk menaikkan atau menurunkan volume mengikuti angka yang disebut, misalnya “naikkan volume 20 persen”.
- Ucapan pelan lebih mudah tertangkap. Mode mikrofon otomatis memprioritaskan mikrofon headset dan beralih saat headset disambungkan atau dilepas.
- Klik kiri pada ikon tray membuka panel tindakan cepat. Jarvis tetap berjalan saat jendela Pengaturan ditutup, dan Pengaturan bisa dibuka kembali dari tray.
- Jarvis bisa membuka Spotify desktop yang tidak muncul di menu Start dengan mencari instalasinya atau memakai protokol Spotify yang terdaftar di Windows.
- Build installer Windows dapat berjalan paralel. Upload ke GitHub Releases tetap diproses satu per satu.

## 0.6.15
- Perbaikan mikrofon putus-sambung terus-menerus (“Mikrofon terputus. Mencoba lagi…”) pada beberapa perangkat audio Windows (mis. Realtek Microphone Array): gangguan buffer sementara (`xrun`) dari WASAPI kini diabaikan sehingga stream tetap berjalan normal, termasuk saat Jarvis berbicara lewat speaker.
- Perbaikan pembatalan sesi, pengaturan, pencatatan log, dan pemeriksaan pembaruan (termasuk pemeriksaan ulang sesi sebelum membuka hasil pencarian media).

## 0.6.14
- Tampilan lebih bersih tanpa efek glow: logo J-Wave kini datar tanpa pendar, dan pulau di tepi atas layar tidak lagi memakai bayangan lembut. Ikon aplikasi, installer, dan tray kini transparan tanpa kotak latar. Ikon tray otomatis berganti warna gelap saat taskbar Windows memakai tema terang, dan logo di Pengaturan mengikuti tema terang/gelap.

## 0.6.13
- Ollama dihapus dari pilihan AI: Jarvis kini hanya memakai Gemini atau Groq. Kalau sebelumnya memakai Ollama, pilih Gemini atau Groq di Pengaturan > Model AI.
- Overlay baru “Pulau”: menyatu dengan tepi atas layar dan melebar sesuai status Jarvis (mendengarkan, memproses, bicara). Logo J-Wave jadi penandanya: bar cyan bergerak sesuai status, titik coral menyala saat mikrofon mendengarkan. Pulau digambar langsung oleh kartu grafis (Direct2D), tanpa mesin web, dan berhenti menggambar sama sekali saat diam. Gaya kartu kaca lama dan pilihan posisinya dihapus.
- Pemutar mini di pulau: saat Jarvis diam dan ada lagu diputar (Spotify, YouTube di browser, pemutar lain), pulau menampilkan judul dan artisnya. Arahkan kursor ke pulau untuk tombol sebelumnya, putar/jeda, berikutnya. Hilang sendiri kalau musik dijeda lebih dari 10 detik atau ada aplikasi layar penuh. Lagu tidak dicek berkala: Windows yang memberi tahu saat lagu berganti atau dijeda. Bisa dimatikan di Pengaturan > Umum.
- Perbaikan: saat Jarvis bertanya balik (misalnya setelah membuka Spotify, “mau putar lagu apa?”), overlay tidak lagi langsung hilang. Pertanyaannya tetap tampil dengan hitung mundur 10 detik, dan kamu bisa menjawab tanpa menyebut “Jarvis” lagi. “Putar musik di Spotify” tanpa judul kini langsung melanjutkan musik, tidak bertanya dulu.
- Bunyi “ting” pendek saat “Hey Jarvis” terdengar atau Ctrl+Space ditekan, jadi kamu tahu Jarvis siap mendengar. Bisa dimatikan di Pengaturan > Suara.
- Potong Jarvis yang sedang bicara: tekan Ctrl+Space, suaranya langsung berhenti dan Jarvis mendengarkan perintah baru.
- Deteksi suara lebih akurat dengan Silero VAD (model ~1 MB, diunduh otomatis). Kipas, ketikan keyboard, dan musik tidak lagi dianggap ucapan, dan akhir kalimat terdeteksi lebih tepat. Saat ruangan sepi modelnya tidak dijalankan sama sekali, jadi tetap ringan. Kalau modelnya belum ada, Jarvis memakai deteksi lama.
- Jawaban lebih cepat terdengar: balasan AI diucapkan kalimat per kalimat selagi AI masih menulis, dan jawaban panjang (briefing, Wikipedia) mulai dibacakan tanpa menunggu seluruh teks selesai disusun.
- Dikte: “Hey Jarvis, ketik halo, rapat jam 3 ya?” mengetik teks itu di aplikasi yang sedang aktif (chat, dokumen, kolom pencarian). Kalau AI aktif, “tuliskan balasan sopan bahwa aku telat” juga bisa langsung diketik.
- Logo baru “J-Wave”: huruf J dari gelombang suara, dipakai di ikon aplikasi, installer, tray, dan pengaturan. Ikon tray berubah cyan dengan titik merah saat Jarvis mendengar, dan abu-abu saat mic dibisukan.
- Clipboard dan jendela aktif, hanya kalau kamu minta: “bacakan clipboard”, “jendela apa ini”, atau dengan AI “ringkas teks yang aku copy”, “terjemahkan isi clipboard ke Inggris”. Isinya tidak pernah dibaca kalau tidak disebut.

## 0.6.12
- Memori: Jarvis mengingat fakta kecil tentangmu, misalnya nama dan lagu favorit. Bilang “ingat bahwa band favoritku Hindia”, tanya “apa yang kamu ingat tentang aku”, atau “lupakan semua ingatan”. Kalau AI aktif, fakta juga dicatat sendiri dari obrolan. Daftarnya bisa dilihat dan dihapus di Pengaturan > Model AI. Tersimpan hanya di PC ini (maksimal 50 fakta).
- Cadangan Wikipedia: kalau AI belum diatur, kuotanya habis, atau sedang gagal, pertanyaan seperti “apa itu lubang hitam” dijawab dengan ringkasan Wikipedia.
- Putar musik dari folder Music: “putar musik lokal” memutar lagu acak, “putar Hindia dari folder musik” memutar lagu yang judul, artis, atau albumnya cocok. Foldernya bisa diganti di Pengaturan > Perintah & aplikasi.
- Briefing pagi: “Hey Jarvis, briefing” membacakan cuaca, jadwal hari ini dari kalender (alamat iCal), dan tiga berita utama. Bisa dibacakan otomatis sekali tiap pagi (Pengaturan > Umum).
- Persona per wake word: Jarvis, Friday, dan Nova punya gaya bicara, suara, dan kecepatan masing-masing. Bisa diubah di Pengaturan > Suara.
- Ucapan yang tidak dikenali perintah bawaan kini dicatat, lengkap dengan siapa yang akhirnya menjawab. Yang paling sering muncul tampil di Pengaturan > Perintah & aplikasi, supaya bisa dijadikan perintah sendiri tanpa perlu AI.
- Pengenalan suara lewat Gemini: cukup isi API key Gemini, perintah suara dikenali di cloud tanpa Whisper lokal. Pilihan baru di Pengaturan > Prefix suara: Otomatis (bawaan: Groq kalau ada key-nya, lalu Gemini, lalu lokal), Groq, Gemini, atau Lokal. Pengaturan lama “Cloud” otomatis jadi “Otomatis”.
- OpenRouter dihapus dari pilihan AI. Kalau sebelumnya memakai OpenRouter, pilih Gemini atau Groq di Pengaturan > Model AI.
- Perbaikan: versi sebelumnya di main gagal di-build karena salah panggil fungsi di pencatat crash.

## 0.6.11
- Mikrofon dicabut, headset Bluetooth putus, atau mikrofon default Windows berganti: Jarvis membuka ulang mikrofon sendiri, tidak lagi tuli sampai di-restart.
- Kalimat panjang setelah “Hey Jarvis” tidak lagi terbuang kalau lewat dari 7 detik.
- Kata biasa tidak lagi memicu perintah: “cari kunci gitar” tidak mengunci PC, “jam berapa di Tokyo” dan “apa merek jam bagus” diteruskan ke AI.
- “Oke, buka Chrome” dan “Tolong, buka Chrome” (dengan koma) langsung dijalankan, tidak dilempar ke AI.
- “Kecilin suaranya” dan “gedein volumenya” dikenali.
- Kalau AI bertanya balik, Jarvis langsung mendengarkan jawabanmu, dan “iya”/“tidak” diteruskan ke AI.
- Jarvis tidak lagi bilang “Sudah.” kalau AI tidak memberi jawaban apa pun.
- “Tutup word” menutup Word, bukan tab berjudul “WordPress”. Nama pendek seperti “wa” tidak menutup jendela sembarangan, dan desktop/taskbar tidak pernah ikut ditutup.
- Aplikasi yang baru dipasang langsung bisa dibuka tanpa me-restart Jarvis.
- Suara Jarvis tidak macet kalau speaker/headset diganti saat sedang bicara, atau kalau Piper berhenti merespons.
- Koneksi ke Groq/Gemini/OpenRouter dipakai ulang, jadi jawaban sedikit lebih cepat.
- Menjawab “oke” saat ditanya konfirmasi kini diterima. Label pintasan di menu tray ikut berubah.

## 0.6.10
- Bisa menutup aplikasi dan tab: “Hey Jarvis, tutup YouTube” menutup tab YouTube yang sedang aktif, “tutup Spotify” menutup aplikasinya.
- Perintah majemuk: “buka Spotify dan play music” dijalankan dua langkah, tidak lagi dianggap satu nama aplikasi.
- Hanya bilang “Hey Jarvis” tidak lagi dijawab basa-basi oleh AI. Jarvis menunggu perintahmu.
- Overlay langsung hilang setelah perintah selesai dan jawaban selesai diucapkan.
- AI lebih patuh: aksi selalu lewat tool, tidak mengaku sudah melakukan sesuatu, dan bertanya balik kalau perintah tidak jelas.
- Log lebih lengkap untuk menelusuri salah tangkap: transkrip, niat, dan hasil aksi.
- Menu baru “Changelog” di pengaturan.

## 0.6.9
- Pengenalan suara lewat Groq (cloud) jadi bawaan: setelah “Hey Jarvis”, hanya potongan perintah yang dikirim. Model Whisper tidak dimuat sama sekali, jadi CPU dan RAM jauh lebih ringan.
- Whisper lokal tetap ada sebagai mode offline, dan modelnya hanya diunduh kalau dipilih.
- Pesan jelas di overlay kalau API key Groq belum diisi, ditolak, atau tidak ada internet.
- Jendela pengaturan benar-benar ditutup saat ditutup ke tray, supaya tidak memakan RAM.

## 0.6.8
- Dukungan GPU dihapus dulu. Installer dibangun untuk CPU saja dan pilihan Akselerasi disembunyikan.

## 0.6.7
- Prefix baru “Hey Jarvis” dengan model wake word siap pakai, diunduh otomatis, tanpa perlu melatih.
- Whisper hanya menyala setelah “Hey Jarvis” atau Ctrl+Space, tidak lagi mendengarkan terus.
- Prefix tanpa model wake word tidak bisa dipilih. Pengaturan lama otomatis pindah ke “Hey Jarvis”.

## 0.6.6
- Perbaikan salah dengar: Whisper tidak lagi “mendengar” contoh kalimat dari petunjuknya sendiri (penyebab layar mati sendiri).
- Hasil saat hening dan halusinasi umum seperti “Terima kasih.” dibuang.
- Matikan layar dan tidur sekarang minta konfirmasi “ya” dulu.
- Whisper lebih hemat: hanya mengolah sepanjang ucapan, model terkompres q5_1, dan memakai setengah thread CPU.

## 0.6.5
- Model AI bawaan: Gemini 3.8 Flash untuk Gemini dan gpt-oss-120b untuk Groq (model Llama lama sudah dipensiunkan Groq).

## 0.6.4
- Log telinga lebih lengkap untuk diagnosa.
- AI mencoba lagi saat Gemini sedang penuh, lalu pindah ke model cadangan.

## 0.6.3
- Unduhan model lebih rapi: satu unduhan per model, lanjut otomatis kalau putus, dan progress bar tidak mundur lagi.

## 0.6.2
- Model AI dipilih otomatis dari daftar model penyedia, dengan pilihan dropdown.
- Baris “Terakhir terdengar” untuk melihat apa yang ditangkap Jarvis.

## 0.6.1
- Overlay kaca transparan dengan sudut bulat yang halus.

## 0.6.0
- Pembaruan otomatis dari GitHub Releases.

## 0.5.1
- Perbaikan force close di PC lain: whisper.cpp dikunci ke AVX2, ditambah file crash.log.

## 0.5.0
- Rilis pertama: tray, overlay “dynamic island”, prefix suara, perintah membuka aplikasi dan aksi sistem, suara Piper, AI (Gemini, Groq, OpenRouter), riwayat, dan unduhan model otomatis.
