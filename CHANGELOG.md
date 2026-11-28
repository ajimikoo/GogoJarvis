# Changelog

Catatan perubahan Jarvis, versi terbaru di atas. Bagian versi di file ini juga dipakai
sebagai catatan rilis di GitHub.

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
