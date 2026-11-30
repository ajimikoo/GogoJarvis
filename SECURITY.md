# Kebijakan keamanan

*English: please report vulnerabilities privately through [GitHub Security Advisories](https://github.com/ajimikoo/GogoJarvis/security/advisories/new), not in a public issue.*

## Versi yang didukung

Hanya rilis terbaru di [Releases](https://github.com/ajimikoo/GogoJarvis/releases/latest) yang menerima perbaikan. GogoJarvis memperbarui diri otomatis, jadi perbaikan keamanan dikirim sebagai rilis baru, bukan patch untuk versi lama.

## Cara melapor

Laporkan secara privat lewat [Security > Report a vulnerability](https://github.com/ajimikoo/GogoJarvis/security/advisories/new). Jangan buka issue publik untuk celah yang belum diperbaiki.

Sertakan:

- versi GogoJarvis dan Windows,
- langkah untuk mengulang, atau contoh ucapan/berkas yang memicunya,
- dampaknya menurutmu (misalnya perintah dijalankan tanpa wake word, API key bocor ke log).

GogoJarvis dikelola sukarela, jadi tidak ada tenggat balasan yang dijanjikan. Balasan dan diskusi perbaikannya ada di advisory yang sama.

## Yang termasuk

- Perintah atau aksi Windows yang bisa dipicu tanpa sepengetahuan pengguna.
- API key, riwayat, atau memori yang terbaca atau terkirim keluar dari yang dijelaskan di [PRIVACY.md](PRIVACY.md).
- Pembaruan otomatis yang bisa menerima paket tanpa tanda tangan yang sah.

Masalah di layanan pihak ketiga (Groq, Gemini, Spotify, YouTube) dilaporkan ke penyedianya masing-masing.
