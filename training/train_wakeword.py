"""Latih model wake word satu kata untuk Jarvis dengan openWakeWord.

Dijalankan di Google Colab (GPU) lewat train_wakewords.ipynb, atau di mesin
Linux dengan GPU NVIDIA. Alurnya mengikuti notebook resmi openWakeWord
(notebooks/automatic_model_training.ipynb):

1. Buat ribuan contoh ucapan sintetis kata itu dengan Piper (banyak suara).
2. Campur dengan derau latar dan gema ruangan.
3. Latih model kecil di atas embedding openWakeWord, dengan contoh negatif
   dari ~2.000 jam audio umum (ACAV100M) agar jarang salah terpicu.

Hasil: output/<kata>/<kata>.onnx (sekitar 200 KB), siap dipakai Jarvis.

Contoh:
    python train_wakeword.py setup
    python train_wakeword.py train jarvis
    python train_wakeword.py train friday --quick
"""

import argparse
import os
import subprocess
import sys
from pathlib import Path

ROOT = Path(os.environ.get("WAKEWORD_WORKDIR", Path.cwd() / "wakeword_work")).resolve()
DATA = ROOT / "data"
OUTPUT = ROOT / "output"

# Kata yang mirip bunyinya, dipakai sebagai contoh negatif agar tidak salah terpicu.
CONFUSABLES = {
    "jarvis": ["jadi", "service", "harvest", "jervis", "charles", "travis", "nervous"],
    "friday": ["fried", "frida", "pride", "fly day", "freddy", "friendly"],
    "atlas": ["at last", "atlas mountains", "address", "a class", "outlast"],
    "nova": ["no va", "noah", "over", "nopa", "novel", "lova"],
    # Satu suku kata: paling rawan salah terpicu, jadi contoh negatifnya lebih banyak.
    "wok": ["work", "walk", "woke", "wow", "look", "rock", "ok", "bok", "cok", "wak", "what"],
}


def sh(cmd: str, cwd: Path | None = None) -> None:
    print(f"\n$ {cmd}", flush=True)
    subprocess.run(cmd, shell=True, check=True, cwd=cwd)


def setup() -> None:
    """Pasang openWakeWord, Piper sample generator, dan unduh data latih (~20 GB)."""
    ROOT.mkdir(parents=True, exist_ok=True)
    DATA.mkdir(exist_ok=True)

    if not (ROOT / "openWakeWord").exists():
        sh("git clone --depth 1 https://github.com/dscripka/openWakeWord", ROOT)
    sh(f"{sys.executable} -m pip install -q -e ./openWakeWord", ROOT)

    if not (ROOT / "piper-sample-generator").exists():
        sh("git clone --depth 1 https://github.com/rhasspy/piper-sample-generator", ROOT)
    model = ROOT / "piper-sample-generator/models/en_US-libritts_r-medium.pt"
    if not model.exists():
        sh(
            f"wget -q -O {model} "
            "https://github.com/rhasspy/piper-sample-generator/releases/download/v2.0.0/en_US-libritts_r-medium.pt"
        )

    sh(
        f"{sys.executable} -m pip install -q piper-phonemize webrtcvad mutagen torchinfo torchmetrics "
        "speechbrain==0.5.14 audiomentations torch-audiomentations acoustics pronouncing "
        "datasets==2.14.6 deep-phonemizer onnx onnxruntime onnx_tf scipy soundfile"
    )

    # Model dasar openWakeWord (melspectrogram + embedding).
    sh(
        f"{sys.executable} -c \"import openwakeword; openwakeword.utils.download_models()\"",
        ROOT,
    )

    # Data negatif dan validasi (fitur yang sudah dihitung).
    feats = DATA / "openwakeword_features_ACAV100M_2000_hrs_16bit.npy"
    if not feats.exists():
        sh(
            f"wget -q -O {feats} "
            "https://huggingface.co/datasets/davidscripka/openwakeword_features/resolve/main/openwakeword_features_ACAV100M_2000_hrs_16bit.npy"
        )
    val = DATA / "validation_set_features.npy"
    if not val.exists():
        sh(
            f"wget -q -O {val} "
            "https://huggingface.co/datasets/davidscripka/openwakeword_features/resolve/main/validation_set_features.npy"
        )

    # Gema ruangan dan derau latar, dikonversi ke WAV 16 kHz.
    sh(f"{sys.executable} {Path(__file__).resolve()} prepare-audio")


def prepare_audio() -> None:
    import datasets
    import numpy as np
    import scipy.io.wavfile
    from tqdm import tqdm

    def dump(ds, out: Path, limit: int | None = None) -> None:
        out.mkdir(parents=True, exist_ok=True)
        if any(out.iterdir()):
            return
        for i, row in enumerate(tqdm(ds, desc=out.name)):
            if limit and i >= limit:
                break
            audio = row["audio"]
            data = (np.array(audio["array"]) * 32767).astype(np.int16)
            scipy.io.wavfile.write(out / f"{i}.wav", 16000, data)

    rir = datasets.load_dataset("davidscripka/MIT_environmental_impulse_responses", split="train", streaming=True)
    dump(rir.cast_column("audio", datasets.Audio(sampling_rate=16000)), DATA / "mit_rirs")

    audioset = datasets.load_dataset("agkphysics/AudioSet", "balanced", split="train", streaming=True)
    dump(audioset.cast_column("audio", datasets.Audio(sampling_rate=16000)), DATA / "audioset_16k", limit=5000)

    fma = datasets.load_dataset("rudraml/fma", name="small", split="train", streaming=True)
    dump(fma.cast_column("audio", datasets.Audio(sampling_rate=16000)), DATA / "fma", limit=3000)


def write_config(word: str, quick: bool) -> Path:
    import yaml

    base = yaml.safe_load(open(ROOT / "openWakeWord/examples/custom_model.yml"))
    base.update(
        {
            "model_name": word,
            "target_phrase": [word],
            "custom_negative_phrases": CONFUSABLES.get(word, []),
            "n_samples": 5000 if quick else 50000,
            "n_samples_val": 1000 if quick else 5000,
            "steps": 10000 if quick else 50000,
            "target_false_positives_per_hour": 0.2,
            "max_negative_weight": 1500,
            "output_dir": str(OUTPUT / word),
            "piper_sample_generator_path": str(ROOT / "piper-sample-generator"),
            "rir_paths": [str(DATA / "mit_rirs")],
            "background_paths": [str(DATA / "audioset_16k"), str(DATA / "fma")],
            "background_paths_duplication_rate": [1, 1],
            "false_positive_validation_data_path": str(DATA / "validation_set_features.npy"),
            "feature_data_files": {
                "ACAV100M_sample": str(DATA / "openwakeword_features_ACAV100M_2000_hrs_16bit.npy")
            },
        }
    )
    path = ROOT / f"{word}.yml"
    yaml.safe_dump(base, open(path, "w"))
    return path


def train(word: str, quick: bool) -> None:
    word = word.lower()
    cfg = write_config(word, quick)
    script = ROOT / "openWakeWord/openwakeword/train.py"
    for step in ["--generate_clips", "--augment_clips", "--train_model"]:
        sh(f"{sys.executable} {script} --training_config {cfg} {step}", ROOT)
    model = OUTPUT / word / f"{word}.onnx"
    print(f"\nSelesai: {model}" if model.exists() else f"\nModel tidak ditemukan di {model}")


def main() -> None:
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = p.add_subparsers(dest="cmd", required=True)
    sub.add_parser("setup")
    sub.add_parser("prepare-audio")
    t = sub.add_parser("train")
    t.add_argument("word", choices=sorted(CONFUSABLES))
    t.add_argument("--quick", action="store_true", help="versi cepat (~20 menit) untuk mencoba alur")
    a = p.parse_args()
    if a.cmd == "setup":
        setup()
    elif a.cmd == "prepare-audio":
        prepare_audio()
    else:
        train(a.word, a.quick)


if __name__ == "__main__":
    main()
