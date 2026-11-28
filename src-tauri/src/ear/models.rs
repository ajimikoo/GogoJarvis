//! Model Whisper diunduh saat pertama kali dipakai ke
//! `%LOCALAPPDATA%\id.gogojarvis.app\models\`.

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

pub fn spec(key: &str) -> ModelSpec {
    WHISPER_MODELS
        .iter()
        .copied()
        .find(|m| m.key == key)
        .unwrap_or(WHISPER_MODELS[0])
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
    WHISPER_MODELS
        .iter()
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

/// Unduh model ke file sementara lalu ganti nama, supaya unduhan yang
/// terputus tidak meninggalkan model rusak.
pub async fn download(app: AppHandle, key: String) -> Result<(), String> {
    let spec = spec(&key);
    let target = path(&app, spec.key);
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
        tokio::fs::create_dir_all(dir(&app))
            .await
            .map_err(|e| format!("Folder model tidak bisa dibuat: {e}"))?;
        let resp = reqwest::get(spec.url)
            .await
            .and_then(|r| r.error_for_status())
            .map_err(|e| format!("Unduhan gagal, periksa koneksi internet: {e}"))?;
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
