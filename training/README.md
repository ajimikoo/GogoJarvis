# Melatih model wake word

Jarvis mendeteksi prefix ("Jarvis", "Friday", "Atlas", "Nova", "Wok") dengan model
[openWakeWord](https://github.com/dscripka/openWakeWord). Model kecil ini berjalan terus
dengan biaya sekitar 3–4% dari satu inti CPU, jadi Whisper baru dinyalakan setelah prefix
terdengar. Model untuk empat kata ini belum ada di openWakeWord, jadi kita melatihnya sendiri
satu kali.

Sebelum model sebuah kata terpasang, Jarvis tetap bisa dipakai: prefix dideteksi lewat
Whisper seperti di tahap 2 (lebih berat).

## Langkah

1. Buka [`train_wakewords.ipynb`](train_wakewords.ipynb) di Google Colab
   (File > Open notebook > GitHub, tempel URL repo ini), lalu pilih runtime GPU.
2. Jalankan semua sel. Persiapan sekitar 20 menit, latihan sekitar 1 jam per kata.
   Mulai dengan `jarvis` saja.
3. Unggah hasilnya ke rilis GitHub bernama `wakeword-models` dengan nama file
   `jarvis.onnx`, `friday.onnx`, `atlas.onnx`, `nova.onnx`, `wok.onnx`:

   ```bash
   gh release create wakeword-models jarvis.onnx --title "Model wake word" --notes "openWakeWord"
   # menambah kata berikutnya:
   gh release upload wakeword-models friday.onnx
   ```

   Atau lewat halaman Releases di GitHub (Draft a new release, tag `wakeword-models`).
4. Di aplikasi: Pengaturan > Prefix suara > **Unduh model wake word**.

Mau mencoba tanpa mengunggah? Salin file ke
`%LOCALAPPDATA%\id.gogojarvis.app\models\wake-jarvis.onnx`, bersama
`melspectrogram.onnx` dan `embedding_model.onnx` dari
[rilis openWakeWord v0.5.1](https://github.com/dscripka/openWakeWord/releases/tag/v0.5.1).

## Tanpa Colab

Butuh Linux dengan GPU NVIDIA dan sekitar 30 GB ruang kosong:

```bash
cd training
python train_wakeword.py setup
python train_wakeword.py train jarvis
# hasil: wakeword_work/output/jarvis/jarvis.onnx
```

## Kalau sering salah terpicu atau susah terpanggil

- Atur **Sensitivitas** di Pengaturan > Prefix suara terlebih dahulu.
- Tambah kata mirip bunyinya di `CONFUSABLES` pada `train_wakeword.py`, lalu latih ulang.
- Latih tanpa `--quick` (50.000 contoh, 50.000 langkah) untuk akurasi terbaik.
