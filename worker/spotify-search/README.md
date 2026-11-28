# jarvis-spotify (Cloudflare Worker)

Server kecil yang membantu Jarvis mencari lagu di Spotify. Jarvis bertanya
“lagu *Hindia* apa?”, Worker ini menjawab `spotify:track:…`, lalu Jarvis membuka
link itu di aplikasi Spotify yang sudah login di PC pengguna.

- Client ID & Secret disimpan sebagai **secret Cloudflare**, tidak ada di repo atau aplikasi.
- Hanya untuk mencari lagu, tidak bisa mengontrol akun siapa pun.
- Batas 30 pencarian per menit per IP, hasil disimpan 1 hari.
- Paket gratis Cloudflare: 100.000 permintaan per hari.

## Cara pasang (sekali saja, ±10 menit)

1. **Buat app Spotify** di <https://developer.spotify.com/dashboard> → *Create app*.
   Isi nama bebas, Redirect URI `http://127.0.0.1:8888/callback` (tidak dipakai),
   centang **Web API**, simpan. Buka *Settings*, catat **Client ID** dan **Client Secret**.
2. **Daftar Cloudflare** gratis di <https://dash.cloudflare.com/sign-up>.
3. **Pasang Node.js** (versi LTS) dari <https://nodejs.org> kalau belum ada.
4. Buka terminal (PowerShell) di folder ini, `worker/spotify-search`, lalu jalankan:

   ```powershell
   npx wrangler login
   npx wrangler secret put SPOTIFY_CLIENT_ID
   npx wrangler secret put SPOTIFY_CLIENT_SECRET
   npx wrangler deploy
   ```

   `login` membuka browser untuk masuk Cloudflare. Dua perintah `secret put` meminta
   kamu menempelkan Client ID lalu Client Secret (tidak tampil di layar dan tidak
   tersimpan di file). Kalau Wrangler bertanya soal subdomain `workers.dev`, pilih nama bebas.
5. `deploy` menampilkan alamat seperti `https://jarvis-spotify.<namamu>.workers.dev`.
   Tes di browser: `https://jarvis-spotify.<namamu>.workers.dev/search?q=hindia`
   harus menampilkan judul lagu.
6. Kirim alamat itu ke Claude (alamatnya bukan rahasia) supaya dipasang sebagai bawaan di Jarvis.

## Ganti Secret

Kalau Secret bocor atau di-reset di dashboard Spotify, cukup ulangi
`npx wrangler secret put SPOTIFY_CLIENT_SECRET`. Tidak perlu rilis Jarvis baru.
