//! Model diunduh saat pertama kali dipakai ke `%LOCALAPPDATA%\id.gogojarvis.app\models\`:
//! Whisper (pengenalan suara), openWakeWord (deteksi prefix), Silero (deteksi suara),
//! Piper (suara balasan), dan model Voice Match (hanya kalau dinyalakan).

use futures_util::StreamExt;
use serde::Serialize;
use std::path::PathBuf;
use tauri::{AppHandle, Emitter, Manager};
use tokio::io::AsyncWriteExt;

pub const PROGRESS_EVENT: &str = "models://progress";

#[derive(Debug, Clone, Copy)]
pub struct ModelSpec {
    pub key: &'static str,
    pub file: &'static str,
    pub url: &'static str,
    /// Perkiraan ukuran untuk ditampilkan sebelum unduh.
    pub approx_mb: u32,
}

pub const WHISPER_MODELS: [ModelSpec; 2] = [
    ModelSpec {
        key: "base",
        file: "ggml-base-q5_1.bin",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_1.bin",
        approx_mb: 60,
    },
    ModelSpec {
        key: "small",
        file: "ggml-small-q5_1.bin",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small-q5_1.bin",
        approx_mb: 190,
    },
];

/// Dua model dasar openWakeWord, dipakai bersama oleh semua kata.
pub const OWW_MEL: ModelSpec = ModelSpec {
    key: "oww-mel",
    file: "melspectrogram.onnx",
    url: "https://github.com/dscripka/openWakeWord/releases/download/v0.5.1/melspectrogram.onnx",
    approx_mb: 1,
};
pub const OWW_EMBED: ModelSpec = ModelSpec {
    key: "oww-embed",
    file: "embedding_model.onnx",
    url: "https://github.com/dscripka/openWakeWord/releases/download/v0.5.1/embedding_model.onnx",
    approx_mb: 2,
};

/// Silero VAD (versi 16 kHz tanpa cabang 8 kHz, bisa dijalankan `tract`), dipin ke tag rilis.
pub const SILERO: ModelSpec = ModelSpec {
    key: "silero-vad",
    file: "silero_vad_16k.onnx",
    url: "https://raw.githubusercontent.com/snakers4/silero-vad/v6.3/src/silero_vad/data/silero_vad_16k_op15.onnx",
    approx_mb: 2,
};

/// Voice Match: WeSpeaker ResNet34 (VoxCeleb), diunduh hanya kalau Voice Match dinyalakan.
pub const SPEAKER: ModelSpec = ModelSpec {
    key: "speaker-match",
    file: "wespeaker_en_voxceleb_resnet34.onnx",
    url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-recongition-models/wespeaker_en_voxceleb_resnet34.onnx",
    approx_mb: 26,
};

/// Model satu kata untuk tiap prefix. Dilatih dengan `training/` lalu diunggah
/// ke rilis `wakeword-models` di repo ini.
const RELEASE: &str = "https://github.com/ajimikoo/GogoJarvis/releases/download/wakeword-models";
/// Prefix bawaan siap pakai tanpa perlu dilatih sendiri.
pub const HEY_JARVIS: &str = "wake-hey-jarvis";
pub const HEY_LUNA: &str = "wake-hey-luna";

/// True kalau model wake word tersedia siap unduh (tidak perlu dilatih sendiri).
pub fn is_prebuilt_wake(key: &str) -> bool {
    matches!(key, HEY_JARVIS | HEY_LUNA)
}

pub const WAKE_WORDS: [ModelSpec; 7] = [
    ModelSpec {
        key: HEY_JARVIS,
        file: "wake-hey-jarvis.onnx",
        url:
            "https://github.com/dscripka/openWakeWord/releases/download/v0.5.1/hey_jarvis_v0.1.onnx",
        approx_mb: 2,
    },
    ModelSpec {
        key: HEY_LUNA,
        file: "wake-hey-luna.onnx",
        url: "https://raw.githubusercontent.com/fwartner/home-assistant-wakewords-collection/7406ea971affaefb15fc62e1082df98fc4214e69/en/Hey%20Luna/hey_luna.onnx",
        approx_mb: 1,
    },
    ModelSpec {
        key: "wake-jarvis",
        file: "wake-jarvis.onnx",
        url: "jarvis.onnx",
        approx_mb: 1,
    },
    ModelSpec {
        key: "wake-friday",
        file: "wake-friday.onnx",
        url: "friday.onnx",
        approx_mb: 1,
    },
    ModelSpec {
        key: "wake-atlas",
        file: "wake-atlas.onnx",
        url: "atlas.onnx",
        approx_mb: 1,
    },
    ModelSpec {
        key: "wake-nova",
        file: "wake-nova.onnx",
        url: "nova.onnx",
        approx_mb: 1,
    },
    ModelSpec {
        key: "wake-wok",
        file: "wake-wok.onnx",
        url: "wok.onnx",
        approx_mb: 1,
    },
];

/// Mesin Piper untuk Windows (piper.exe + espeak-ng-data + onnxruntime), diekstrak dari zip.
pub const PIPER: ModelSpec = ModelSpec {
    key: "piper",
    file: "piper/piper.exe",
    url: "https://github.com/rhasspy/piper/releases/download/2023.11.14-2/piper_windows_amd64.zip",
    approx_mb: 22,
};

/// Suara Piper. Tiap suara terdiri dari `.onnx` dan `.onnx.json` di sebelahnya.
pub const VOICES: [ModelSpec; 3] = [
    ModelSpec {
        key: "voice-id",
        file: "id_ID-news_tts-medium.onnx",
        url: "https://huggingface.co/rhasspy/piper-voices/resolve/main/id/id_ID/news_tts/medium/id_ID-news_tts-medium.onnx",
        approx_mb: 63,
    },
    ModelSpec {
        key: "voice-en-gb",
        file: "en_GB-alan-medium.onnx",
        url: "https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/en/en_GB/alan/medium/en_GB-alan-medium.onnx",
        approx_mb: 63,
    },
    ModelSpec {
        key: "voice-en-us",
        file: "en_US-lessac-medium.onnx",
        url: "https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/en/en_US/lessac/medium/en_US-lessac-medium.onnx",
        approx_mb: 63,
    },
];

/// Kunci model wake word untuk sebuah prefix, mis. "Jarvis" → "wake-jarvis".
pub fn wake_key(prefix: &str) -> String {
    let word = prefix.split_whitespace().collect::<Vec<_>>().join("-");
    format!("wake-{}", word.to_lowercase())
}

fn all() -> impl Iterator<Item = ModelSpec> {
    WHISPER_MODELS
        .into_iter()
        .chain([OWW_MEL, OWW_EMBED, SILERO, SPEAKER])
        .chain(WAKE_WORDS)
        .chain([PIPER])
        .chain(VOICES)
}

fn url(spec: &ModelSpec) -> String {
    if spec.url.starts_with("https://") {
        spec.url.to_string()
    } else {
        format!("{RELEASE}/{}", spec.url)
    }
}

pub fn spec(key: &str) -> ModelSpec {
    all().find(|m| m.key == key).unwrap_or(WHISPER_MODELS[0])
}

pub fn dir(app: &AppHandle) -> PathBuf {
    app.path()
        .app_local_data_dir()
        .unwrap_or_else(|_| std::env::temp_dir().join("gogojarvis"))
        .join("models")
}

pub fn path(app: &AppHandle, key: &str) -> PathBuf {
    dir(app).join(spec(key).file)
}

/// Versi lama memakai model Whisper penuh (f16). Model terkuantisasi q5_1 hampir sama
/// akuratnya, tetapi RAM-nya kurang dari separuh.
fn legacy_whisper(key: &str) -> Option<&'static str> {
    match key {
        "base" => Some("ggml-base.bin"),
        "small" => Some("ggml-small.bin"),
        _ => None,
    }
}

/// File Whisper yang dipakai: model q5_1 kalau sudah ada (file lama lalu dihapus),
/// kalau belum, model lama selama model baru diunduh.
pub fn whisper_path(app: &AppHandle, key: &str) -> PathBuf {
    let new = path(app, key);
    let old = legacy_whisper(key).map(|f| dir(app).join(f));
    match old {
        Some(old) if new.exists() => {
            if old.exists() {
                match std::fs::remove_file(&old) {
                    Ok(()) => log::info!("model lama {} dihapus", old.display()),
                    Err(e) => log::warn!("hapus model lama: {e}"),
                }
            }
            new
        }
        Some(old) if old.exists() => old,
        _ => new,
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ModelStatus {
    pub key: String,
    pub installed: bool,
    pub approx_mb: u32,
}

fn non_empty(path: &std::path::Path) -> bool {
    std::fs::metadata(path)
        .map(|m| m.len() > 0)
        .unwrap_or(false)
}

/// Cek apakah model terpasang dan tidak kosong. Untuk suara Piper, file `.onnx.json`
/// di sebelahnya juga harus ada.
pub fn is_installed(app: &AppHandle, key: &str) -> bool {
    let p = path(app, key);
    if !non_empty(&p) {
        return false;
    }
    if key.starts_with("voice-") {
        let json = dir(app).join(format!("{}.json", spec(key).file));
        return non_empty(&json);
    }
    true
}

/// Ukuran persis untuk rilis GitHub yang dipin, mencegah file korup/terpotong.
fn expected_bytes(key: &str) -> Option<u64> {
    match key {
        "piper" => Some(22_477_236),
        "oww-mel" => Some(1_087_958),
        "oww-embed" => Some(1_326_578),
        "wake-hey-jarvis" => Some(1_271_370),
        "wake-hey-luna" => Some(206_975),
        "silero-vad" => Some(1_250_932),
        "speaker-match" => Some(26_534_365),
        _ => None,
    }
}

pub fn status(app: &AppHandle) -> Vec<ModelStatus> {
    all()
        .map(|m| ModelStatus {
            key: m.key.into(),
            installed: is_installed(app, m.key),
            approx_mb: m.approx_mb,
        })
        .collect()
}

#[derive(Debug, Clone, Serialize)]
struct Progress {
    key: String,
    downloaded: u64,
    total: Option<u64>,
    done: bool,
    error: Option<String>,
}

/// Unduh model. Model wake word ikut mengunduh dua model dasar openWakeWord;
/// suara Piper ikut mengunduh mesin Piper dan file konfigurasinya.
pub async fn download(app: AppHandle, key: String) -> Result<(), String> {
    // Satu unduhan per model: tombol manual dan persiapan otomatis bisa meminta model
    // yang sama bersamaan. Yang kedua menunggu, lalu selesai kalau file sudah ada.
    let lock = key_lock(&key);
    let _guard = lock.lock().await;
    if is_installed(&app, &key) && (!key.starts_with("voice-") || is_installed(&app, PIPER.key)) {
        return Ok(());
    }
    if key.starts_with("wake-") {
        for base in [OWW_MEL, OWW_EMBED] {
            if !path(&app, base.key).exists() {
                download_one(app.clone(), base.key.to_string()).await?;
            }
        }
    }
    if key.starts_with("voice-") {
        if !path(&app, PIPER.key).exists() {
            download_piper(app.clone()).await?;
        }
        let spec = spec(&key);
        let json = dir(&app).join(format!("{}.json", spec.file));
        fetch(&app, spec.key, &format!("{}.json", url(&spec)), &json).await?;
        return download_one(app, key).await;
    }
    if key == PIPER.key {
        return download_piper(app).await;
    }
    download_one(app, key).await
}

fn key_lock(key: &str) -> std::sync::Arc<tokio::sync::Mutex<()>> {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock};
    static LOCKS: OnceLock<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>> = OnceLock::new();
    LOCKS
        .get_or_init(Default::default)
        .lock()
        .unwrap()
        .entry(key.to_string())
        .or_default()
        .clone()
}

/// Zip Piper diekstrak ke folder model (isinya sudah berada di subfolder `piper/`).
async fn download_piper(app: AppHandle) -> Result<(), String> {
    let zip_path = dir(&app).join("piper.zip");
    fetch(&app, PIPER.key, PIPER.url, &zip_path).await?;
    let out = dir(&app);
    let zp = zip_path.clone();
    let result = tokio::task::spawn_blocking(move || -> Result<(), String> {
        let file = std::fs::File::open(&zp).map_err(|e| e.to_string())?;
        let mut archive =
            zip::ZipArchive::new(file).map_err(|e| format!("Zip Piper rusak: {e}"))?;
        archive
            .extract(&out)
            .map_err(|e| format!("Piper tidak bisa diekstrak: {e}"))
    })
    .await
    .map_err(|e| e.to_string())?;
    let _ = tokio::fs::remove_file(&zip_path).await;
    result
}

async fn download_one(app: AppHandle, key: String) -> Result<(), String> {
    let spec = spec(&key);
    let target = path(&app, spec.key);
    fetch(&app, spec.key, &url(&spec), &target).await
}

/// Unduh ke file sementara lalu ganti nama, supaya unduhan yang terputus tidak
/// meninggalkan model rusak. Kalau koneksi putus, dilanjutkan dari byte terakhir
/// (HTTP Range) sampai 3 kali sebelum menyerah.
async fn fetch(
    app: &AppHandle,
    key: &str,
    from: &str,
    target: &std::path::Path,
) -> Result<(), String> {
    const ATTEMPTS: u32 = 3;
    let spec = spec(key);
    let target = target.to_path_buf();
    let part = target.with_extension("part");
    let emit = |downloaded, total, done, error: Option<String>| {
        let _ = app.emit(
            PROGRESS_EVENT,
            Progress {
                key: spec.key.into(),
                downloaded,
                total,
                done,
                error,
            },
        );
    };

    let mut attempt = 0;
    let result = loop {
        attempt += 1;
        match fetch_once(from, &spec, &part, &emit).await {
            Ok(downloaded) => {
                // Pastikan ukuran cocok untuk berkas rilis yang dipin (tidak termasuk .json).
                let is_sidecar_json = target.extension().is_some_and(|e| e == "json");
                if !is_sidecar_json {
                    if let Some(expected) = expected_bytes(spec.key) {
                        if downloaded != expected {
                            break Err((
                                format!(
                                    "Ukuran berkas {} tidak sesuai ({downloaded} != {expected} byte), kemungkinan unduhan korup.",
                                    spec.file
                                ),
                                false,
                            ));
                        }
                    }
                }
                if let Err(e) = tokio::fs::rename(&part, &target).await {
                    break Err((format!("File model tidak bisa disimpan: {e}"), false));
                }
                emit(downloaded, Some(downloaded), true, None);
                break Ok(());
            }
            Err(Fetch::Retry(e)) if attempt < ATTEMPTS => {
                log::warn!("unduh {key}: {e}; mencoba lagi ({attempt}/{ATTEMPTS})");
                tokio::time::sleep(std::time::Duration::from_secs(2 * attempt as u64)).await;
            }
            // Sisa unduhan disimpan supaya "Coba lagi" bisa melanjutkan.
            Err(Fetch::Retry(e)) => break Err((e, true)),
            Err(Fetch::Fatal(e)) => break Err((e, false)),
        }
    };

    result.map_err(|(e, resumable)| {
        log::warn!("unduh {key}: {e}");
        if !resumable {
            let _ = std::fs::remove_file(&part);
        }
        emit(0, None, true, Some(e.clone()));
        e
    })
}

enum Fetch {
    /// Koneksi putus atau server sibuk: boleh dicoba lagi (dilanjutkan).
    Retry(String),
    Fatal(String),
}

async fn fetch_once(
    from: &str,
    spec: &ModelSpec,
    part: &std::path::Path,
    emit: &impl Fn(u64, Option<u64>, bool, Option<String>),
) -> Result<u64, Fetch> {
    use std::time::{Duration, Instant};
    if let Some(dir) = part.parent() {
        tokio::fs::create_dir_all(dir)
            .await
            .map_err(|e| Fetch::Fatal(format!("Folder model tidak bisa dibuat: {e}")))?;
    }
    let have = tokio::fs::metadata(part)
        .await
        .map(|m| m.len())
        .unwrap_or(0);
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| Fetch::Fatal(e.to_string()))?;
    let mut req = client.get(from);
    if have > 0 {
        req = req.header(reqwest::header::RANGE, format!("bytes={have}-"));
    }
    let resp = req
        .send()
        .await
        .map_err(|e| Fetch::Retry(format!("Unduhan gagal, periksa koneksi internet: {e}")))?;
    let status = resp.status();
    if status == reqwest::StatusCode::NOT_FOUND && spec.key.starts_with("wake-") {
        return Err(Fetch::Fatal(format!(
            "Model wake word untuk prefix ini belum dilatih. Sementara itu Jarvis memakai Whisper. Lihat training/README.md di repo ({}).",
            spec.file
        )));
    }
    if status == reqwest::StatusCode::NOT_FOUND && spec.key.starts_with("voice-") {
        return Err(Fetch::Fatal(
            "Suara ini tidak ditemukan di server Piper. Coba pilih suara lain.".into(),
        ));
    }
    if status.is_server_error() || status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Err(Fetch::Retry(format!("Server sibuk ({status})")));
    }
    if !status.is_success() {
        return Err(Fetch::Fatal(format!("Unduhan gagal ({status})")));
    }
    // 206 = server melanjutkan dari byte `have`; 200 = mulai dari awal.
    let resumed = status == reqwest::StatusCode::PARTIAL_CONTENT;
    let start = if resumed { have } else { 0 };
    let total = resp.content_length().map(|n| n + start);
    let mut file = tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .append(resumed)
        .truncate(!resumed)
        .open(part)
        .await
        .map_err(|e| Fetch::Fatal(format!("File model tidak bisa ditulis: {e}")))?;
    let mut stream = resp.bytes_stream();
    let mut downloaded = start;
    let mut last_emit = Instant::now();
    emit(downloaded, total, false, None);
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| Fetch::Retry(format!("Unduhan terputus: {e}")))?;
        file.write_all(&chunk)
            .await
            .map_err(|e| Fetch::Fatal(format!("File model tidak bisa ditulis: {e}")))?;
        downloaded += chunk.len() as u64;
        if last_emit.elapsed() >= Duration::from_millis(200) {
            last_emit = Instant::now();
            emit(downloaded, total, false, None);
        }
    }
    file.flush()
        .await
        .map_err(|e| Fetch::Fatal(e.to_string()))?;
    if let Some(t) = total {
        if downloaded < t {
            return Err(Fetch::Retry("Unduhan terputus sebelum selesai".into()));
        }
    }
    Ok(downloaded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prebuilt_wake_words() {
        assert_eq!(wake_key("Hey Luna"), HEY_LUNA);
        assert!(is_prebuilt_wake(HEY_JARVIS));
        assert!(is_prebuilt_wake(HEY_LUNA));
        assert!(!is_prebuilt_wake("wake-friday"));
        assert_eq!(spec(HEY_LUNA).file, "wake-hey-luna.onnx");
        assert_eq!(expected_bytes(HEY_LUNA), Some(206_975));
    }
}
