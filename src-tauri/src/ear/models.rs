//! Model diunduh saat pertama kali dipakai ke `%LOCALAPPDATA%\id.gogojarvis.app\models\`:
//! Whisper (pengenalan suara), openWakeWord (deteksi prefix), dan Piper (suara balasan).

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
        file: "ggml-base.bin",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.bin",
        approx_mb: 148,
    },
    ModelSpec {
        key: "small",
        file: "ggml-small.bin",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-small.bin",
        approx_mb: 488,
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

/// Model satu kata untuk tiap prefix. Dilatih dengan `training/` lalu diunggah
/// ke rilis `wakeword-models` di repo ini.
const RELEASE: &str = "https://github.com/ajimikoo/GogoJarvis/releases/download/wakeword-models";
pub const WAKE_WORDS: [ModelSpec; 5] = [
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
    format!("wake-{}", prefix.trim().to_lowercase())
}

fn all() -> impl Iterator<Item = ModelSpec> {
    WHISPER_MODELS
        .into_iter()
        .chain([OWW_MEL, OWW_EMBED])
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

#[derive(Debug, Clone, Serialize)]
pub struct ModelStatus {
    pub key: String,
    pub installed: bool,
    pub approx_mb: u32,
}

pub fn status(app: &AppHandle) -> Vec<ModelStatus> {
    all()
        .map(|m| ModelStatus {
            key: m.key.into(),
            installed: path(app, m.key).exists(),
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

/// Unduh ke file sementara lalu ganti nama, supaya unduhan yang
/// terputus tidak meninggalkan model rusak.
async fn fetch(
    app: &AppHandle,
    key: &str,
    from: &str,
    target: &std::path::Path,
) -> Result<(), String> {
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

    let result: Result<(), String> = async {
        tokio::fs::create_dir_all(dir(app))
            .await
            .map_err(|e| format!("Folder model tidak bisa dibuat: {e}"))?;
        let resp = reqwest::get(from)
            .await
            .map_err(|e| format!("Unduhan gagal, periksa koneksi internet: {e}"))?;
        if resp.status() == reqwest::StatusCode::NOT_FOUND && spec.key.starts_with("wake-") {
            return Err(format!(
                "Model wake word untuk prefix ini belum dilatih. Sementara itu Jarvis memakai Whisper. Lihat training/README.md di repo ({}).",
                spec.file
            ));
        }
        if resp.status() == reqwest::StatusCode::NOT_FOUND && spec.key.starts_with("voice-") {
            return Err("Suara ini tidak ditemukan di server Piper. Coba pilih suara lain.".into());
        }
        let resp = resp
            .error_for_status()
            .map_err(|e| format!("Unduhan gagal: {e}"))?;
        let total = resp.content_length();
        let mut file = tokio::fs::File::create(&part)
            .await
            .map_err(|e| format!("File model tidak bisa ditulis: {e}"))?;
        let mut stream = resp.bytes_stream();
        let mut downloaded = 0u64;
        let mut last_emit = 0u64;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| format!("Unduhan terputus: {e}"))?;
            file.write_all(&chunk)
                .await
                .map_err(|e| format!("File model tidak bisa ditulis: {e}"))?;
            downloaded += chunk.len() as u64;
            if downloaded - last_emit > 2 * 1024 * 1024 {
                last_emit = downloaded;
                emit(downloaded, total, false, None);
            }
        }
        file.flush().await.map_err(|e| e.to_string())?;
        drop(file);
        tokio::fs::rename(&part, &target)
            .await
            .map_err(|e| format!("File model tidak bisa disimpan: {e}"))?;
        emit(downloaded, total, true, None);
        Ok(())
    }
    .await;

    if let Err(e) = &result {
        let _ = tokio::fs::remove_file(&part).await;
        emit(0, None, true, Some(e.clone()));
    }
    result
}
