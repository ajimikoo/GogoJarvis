//! Model diunduh saat pertama kali dipakai ke `%LOCALAPPDATA%\id.gogojarvis.app\models\`:
//! Whisper (pengenalan suara), openWakeWord (deteksi prefix), Silero (deteksi suara),
//! dan Piper (suara balasan).

use crate::overlay::{DownloadFailureKind, DownloadNotice, DownloadPhase, DownloadSource};
use futures_util::StreamExt;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager};
use tokio::io::AsyncWriteExt;

pub const PROGRESS_EVENT: &str = "models://progress";
pub const DOWNLOAD_STATE_EVENT: &str = "download://state";

static CANCEL_REQUESTED: AtomicBool = AtomicBool::new(false);
static OFFLINE_RETRY_RUNNING: AtomicBool = AtomicBool::new(false);
static ACTIVE_SOURCE: Mutex<DownloadSource> = Mutex::new(DownloadSource::Settings);
static LAST_KEY: Mutex<Option<String>> = Mutex::new(None);

pub fn request_cancel() {
    CANCEL_REQUESTED.store(true, Ordering::SeqCst);
}

pub fn clear_cancel() {
    CANCEL_REQUESTED.store(false, Ordering::SeqCst);
}

pub fn is_cancel_requested() -> bool {
    CANCEL_REQUESTED.load(Ordering::SeqCst)
}

pub fn set_download_source(source: DownloadSource) {
    *ACTIVE_SOURCE.lock().unwrap() = source;
}

pub fn current_download_source() -> DownloadSource {
    *ACTIVE_SOURCE.lock().unwrap()
}

pub fn last_download_key() -> Option<String> {
    LAST_KEY.lock().unwrap().clone()
}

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
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-base-q5_1.bin",
        approx_mb: 60,
    },
    ModelSpec {
        key: "small",
        file: "ggml-small-q5_1.bin",
        url: "https://huggingface.co/ggerganov/whisper.cpp/resolve/5359861c739e955e79d9a303bcbc70fb988958b1/ggml-small-q5_1.bin",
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

/// Model wake word siap pakai dari openWakeWord (rilis v0.5.1, dipin) dan koleksi komunitas.
/// Pengguna memilih salah satunya di pengaturan; tidak ada model yang perlu dilatih sendiri.
const OWW_RELEASE: &str = "https://github.com/dscripka/openWakeWord/releases/download/v0.5.1";
pub const HEY_JARVIS: &str = "wake-hey-jarvis";
pub const HEY_LUNA: &str = "wake-hey-luna";
/// "Hey Jarvis v2 (BETA)": model streaming LiveKit WakeWord (Apache-2.0 untuk kodenya),
/// satu file ONNX tanpa model mel/embedding terpisah. Dipin ke tag rilis.
pub const HEY_JARVIS_V2: &str = "wake-hey-jarvis-v2";

/// True kalau `key` adalah model wake word yang tersedia untuk diunduh.
pub fn is_prebuilt_wake(key: &str) -> bool {
    WAKE_WORDS.iter().any(|m| m.key == key)
}

pub const WAKE_WORDS: [ModelSpec; 4] = [
    ModelSpec {
        key: HEY_JARVIS,
        file: "wake-hey-jarvis.onnx",
        url: "hey_jarvis_v0.1.onnx",
        approx_mb: 2,
    },
    ModelSpec {
        key: HEY_LUNA,
        file: "wake-hey-luna.onnx",
        url: "https://raw.githubusercontent.com/fwartner/home-assistant-wakewords-collection/7406ea971affaefb15fc62e1082df98fc4214e69/en/Hey%20Luna/hey_luna.onnx",
        approx_mb: 1,
    },
    ModelSpec {
        key: HEY_JARVIS_V2,
        file: "wake-hey-jarvis-v2.onnx",
        url: "https://github.com/livekit/livekit-wakeword/releases/download/v2.1.3/hey_jarvis.onnx",
        approx_mb: 8,
    },
    ModelSpec {
        key: "wake-alexa",
        file: "wake-alexa.onnx",
        url: "alexa_v0.1.onnx",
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
        url: "https://huggingface.co/rhasspy/piper-voices/resolve/a2a2ad2739cb8a08e4fca97d6d08cd635d8333b7/id/id_ID/news_tts/medium/id_ID-news_tts-medium.onnx",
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

/// Kunci model wake word untuk sebuah prefix, mis. "Hey Jarvis" → "wake-hey-jarvis".
pub fn wake_key(prefix: &str) -> String {
    let word = prefix.split_whitespace().collect::<Vec<_>>().join("-");
    format!("wake-{}", word.to_lowercase())
}

fn all() -> impl Iterator<Item = ModelSpec> {
    WHISPER_MODELS
        .into_iter()
        .chain([OWW_MEL, OWW_EMBED, SILERO])
        .chain(WAKE_WORDS)
        .chain([PIPER])
        .chain(VOICES)
}

fn url(spec: &ModelSpec) -> String {
    if spec.url.starts_with("https://") {
        spec.url.to_string()
    } else {
        format!("{OWW_RELEASE}/{}", spec.url)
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
    if key.starts_with("wake-")
        && key != HEY_JARVIS_V2
        && (!non_empty(&path(app, OWW_MEL.key)) || !non_empty(&path(app, OWW_EMBED.key)))
    {
        return false;
    }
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

/// Ukuran persis dan SHA-256 hex untuk semua aset model & konfigurasi yang dipin.
fn expected_asset(key: &str, is_json: bool) -> Option<(u64, &'static str)> {
    match (key, is_json) {
        ("base", false) => Some((
            59_707_625,
            "422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898",
        )),
        ("small", false) => Some((
            190_085_487,
            "ae85e4a935d7a567bd102fe55afc16bb595bdb618e11b2fc7591bc08120411bb",
        )),
        ("piper", false) => Some((
            22_477_236,
            "f3c58906402b24f3a96d92145f58acba6d86c9b5db896d207f78dc80811efcea",
        )),
        ("oww-mel", false) => Some((
            1_087_958,
            "ba2b0e0f8b7b875369a2c89cb13360ff53bac436f2895cced9f479fa65eb176f",
        )),
        ("oww-embed", false) => Some((
            1_326_578,
            "70d164290c1d095d1d4ee149bc5e00543250a7316b59f31d056cff7bd3075c1f",
        )),
        ("wake-hey-jarvis", false) => Some((
            1_271_370,
            "94a13cfe60075b132f6a472e7e462e8123ee70861bc3fb58434a73712ee0d2cb",
        )),
        ("wake-hey-jarvis-v2", false) => Some((
            7_406_177,
            "8b554c50809888ac14f67fa21acc3bd85e58f5678ee4f2be5d0041f9a2e62843",
        )),
        ("wake-hey-luna", false) => Some((
            206_975,
            "e925e442c91e1d4db89951930a04cf8de9ede90eb634cbe1c3e9905db7db8013",
        )),
        ("wake-alexa", false) => Some((
            854_246,
            "6ff566a01d12670e8d9e3c59da32651db1575d17272a601b7f8a39283dfbae3e",
        )),
        ("silero-vad", false) => Some((
            1_250_932,
            "59892301a48e373121ff29ef512598b4e5ff7ebba1a461e05d490fb3c21b354b",
        )),
        ("voice-id", false) => Some((
            62_950_044,
            "ed8f02aa593f7af6b19acbdb8142e0da0dd72f46194eb33d38e0eb10a52597e8",
        )),
        ("voice-id", true) => Some((
            5_050,
            "1ef677072668a5e172e0759b1d3871f129009d1167f093325a17607f7add5ad7",
        )),
        ("voice-en-gb", false) => Some((
            63_201_294,
            "0a309668932205e762801f1efc2736cd4b0120329622adf62be09e56339d3330",
        )),
        ("voice-en-gb", true) => Some((
            4_888,
            "c0f0d124e5895c00e7c03b35dcc8287f319a6998a365b182deb5c8e752ee8c1e",
        )),
        ("voice-en-us", false) => Some((
            63_201_294,
            "5efe09e69902187827af646e1a6e9d269dee769f9877d17b16b1b46eeaaf019f",
        )),
        ("voice-en-us", true) => Some((
            4_885,
            "efe19c417bed055f2d69908248c6ba650fa135bc868b0e6abb3da181dab690a0",
        )),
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
    error_kind: Option<DownloadFailureKind>,
    can_resume: bool,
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
    // Model v2 berdiri sendiri; hanya model openWakeWord yang butuh mel + embedding.
    if key.starts_with("wake-") && key != HEY_JARVIS_V2 {
        for base in [OWW_MEL, OWW_EMBED] {
            let base_lock = key_lock(base.key);
            let _base_guard = base_lock.lock().await;
            if !is_installed(&app, base.key) {
                download_one(app.clone(), base.key.to_string()).await?;
            }
        }
    }
    if key.starts_with("voice-") {
        if !is_installed(&app, PIPER.key) {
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
        const MAX_ENTRIES: usize = 1024;
        const MAX_ENTRY_BYTES: u64 = 64 * 1024 * 1024;
        const MAX_TOTAL_BYTES: u64 = 128 * 1024 * 1024;
        let file = std::fs::File::open(&zp).map_err(|e| e.to_string())?;
        let mut archive =
            zip::ZipArchive::new(file).map_err(|e| format!("Zip Piper rusak: {e}"))?;
        if archive.len() > MAX_ENTRIES {
            return Err("Arsip Piper melebihi batas jumlah berkas.".into());
        }
        let mut total_bytes: u64 = 0;
        for idx in 0..archive.len() {
            let entry = archive
                .by_index(idx)
                .map_err(|e| format!("Zip Piper rusak: {e}"))?;
            if entry.enclosed_name().is_none() {
                return Err("Path berkas zip Piper tidak aman.".into());
            }
            let sz = entry.size();
            if sz > MAX_ENTRY_BYTES {
                return Err("Berkas di dalam zip Piper terlalu besar.".into());
            }
            total_bytes = total_bytes.saturating_add(sz);
            if total_bytes > MAX_TOTAL_BYTES {
                return Err("Total ukuran ekstrak zip Piper melebihi batas aman.".into());
            }
        }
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
    let language = app
        .state::<crate::settings::SettingsStore>()
        .get()
        .ui_language;
    let target = target.to_path_buf();
    let part = target.with_extension("part");
    *LAST_KEY.lock().unwrap() = Some(key.to_string());
    clear_cancel();
    let emit = |downloaded: u64, total: Option<u64>, phase: DownloadPhase, error: Option<Fetch>| {
        let failed = error.is_some();
        let _ = app.emit(
            PROGRESS_EVENT,
            Progress {
                key: spec.key.into(),
                downloaded,
                total,
                done: phase == DownloadPhase::Ready || failed,
                error: error.as_ref().map(|e| e.message.clone()),
                error_kind: error.as_ref().map(|e| e.kind),
                can_resume: error.as_ref().is_some_and(Fetch::can_resume),
            },
        );
        let source = current_download_source();
        let percent = total
            .filter(|&t| t > 0)
            .map(|t| ((downloaded.saturating_mul(100)) / t).min(100) as u8);
        let notice = if phase == DownloadPhase::Ready && source == DownloadSource::Settings {
            None
        } else {
            Some(DownloadNotice {
                key: spec.key.into(),
                label: spec.file.into(),
                phase,
                downloaded,
                total,
                percent,
                error_kind: error.as_ref().map(|e| e.kind),
                error: error.as_ref().map(|e| e.message.clone()),
                source,
            })
        };
        let _ = app.emit(DOWNLOAD_STATE_EVENT, &notice);
        crate::overlay::set_download(notice);
        crate::tray::reflect_download(app);
    };

    let is_sidecar_json = target.extension().is_some_and(|e| e == "json");
    let expected = expected_asset(spec.key, is_sidecar_json);

    let mut attempt = 0;
    let result = loop {
        attempt += 1;
        match fetch_once(from, &spec, &part, expected.map(|(b, _)| b), &emit).await {
            Ok(downloaded) => {
                if let Some((expected_size, expected_sha)) = expected {
                    emit(
                        downloaded,
                        Some(expected_size),
                        DownloadPhase::Verifying,
                        None,
                    );
                    if downloaded != expected_size {
                        break Err(Fetch::new(
                            DownloadFailureKind::Checksum,
                            crate::i18n::trf(
                                "dl_size_mismatch",
                                &[
                                    ("file", spec.file),
                                    ("actual", &downloaded.to_string()),
                                    ("expected", &expected_size.to_string()),
                                ],
                            ),
                        ));
                    }
                    let verify_path = part.clone();
                    let verify_res = tokio::task::spawn_blocking(move || sha256_file(&verify_path))
                        .await
                        .map_err(|e| e.to_string())
                        .and_then(|r| r.map_err(|e| e.to_string()));
                    match verify_res {
                        Ok(actual_sha) if actual_sha == expected_sha => {}
                        Ok(_) => {
                            break Err(Fetch::new(
                                DownloadFailureKind::Checksum,
                                crate::i18n::trf("dl_checksum_mismatch", &[("file", spec.file)]),
                            ));
                        }
                        Err(e) => {
                            break Err(Fetch::fatal(crate::i18n::trf(
                                "dl_verify_failed",
                                &[("file", spec.file), ("detail", &e)],
                            )));
                        }
                    }
                }
                if let Err(e) = tokio::fs::rename(&part, &target).await {
                    break Err(Fetch::io(e));
                }
                emit(downloaded, Some(downloaded), DownloadPhase::Ready, None);
                break Ok(());
            }
            Err(e) if e.retry_automatically() && attempt < ATTEMPTS && !is_cancel_requested() => {
                log::warn!(
                    "unduh {key}: {}; mencoba lagi ({attempt}/{ATTEMPTS})",
                    e.message
                );
                tokio::time::sleep(std::time::Duration::from_secs(2 * attempt as u64)).await;
            }
            // Sisa unduhan disimpan supaya "Coba lagi" bisa melanjutkan.
            Err(e) => break Err(e),
        }
    };

    result.map_err(|mut e| {
        log::warn!("unduh {key}: {}", e.message);
        if !e.can_resume() {
            let _ = std::fs::remove_file(&part);
        }
        let retained = std::fs::metadata(&part).map_or(0, |m| m.len());
        e.message = match e.kind {
            DownloadFailureKind::Offline => {
                crate::i18n::fill(&language, "download_offline", "{detail}", &e.message)
            }
            DownloadFailureKind::DiskFull => {
                crate::i18n::fill(&language, "download_io", "{detail}", &e.message)
            }
            DownloadFailureKind::Interrupted => {
                crate::i18n::fill(&language, "download_interrupted", "{detail}", &e.message)
            }
            DownloadFailureKind::Cancelled => {
                crate::i18n::text(&language, "dl_err_cancelled").into()
            }
            _ => e.message,
        };
        let message = e.message.clone();
        let err_kind = e.kind;
        emit(
            if err_kind == DownloadFailureKind::Checksum {
                0
            } else {
                retained
            },
            expected.map(|(size, _)| size),
            DownloadPhase::Failed,
            Some(e),
        );
        if err_kind == DownloadFailureKind::Offline {
            schedule_offline_retry(app.clone(), key.to_string(), current_download_source());
        }
        message
    })
}

fn schedule_offline_retry(app: AppHandle, key: String, source: DownloadSource) {
    if OFFLINE_RETRY_RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    tauri::async_runtime::spawn(async move {
        for _ in 0..24 {
            tokio::time::sleep(std::time::Duration::from_secs(15)).await;
            if is_cancel_requested() {
                break;
            }
            let notice = crate::overlay::current_download();
            let still_offline = notice.as_ref().is_some_and(|n| {
                n.phase == DownloadPhase::Failed
                    && n.error_kind == Some(DownloadFailureKind::Offline)
            });
            if !still_offline {
                break;
            }
            if source == DownloadSource::Setup {
                if !app
                    .state::<crate::settings::SettingsStore>()
                    .get()
                    .jarvis_enabled
                {
                    break;
                }
                if !crate::setup::is_running(&app) {
                    crate::setup::start(&app);
                    break;
                }
            } else {
                let res = download(app.clone(), key.clone()).await;
                if res.is_ok() {
                    break;
                }
            }
        }
        OFFLINE_RETRY_RUNNING.store(false, Ordering::SeqCst);
    });
}

struct Fetch {
    kind: DownloadFailureKind,
    message: String,
}

fn is_disk_full(error: &std::io::Error) -> bool {
    #[cfg(windows)]
    {
        matches!(error.raw_os_error(), Some(39 | 112))
    }
    #[cfg(not(windows))]
    {
        error.raw_os_error() == Some(28)
    }
}

impl Fetch {
    fn new(kind: DownloadFailureKind, message: String) -> Self {
        Self { kind, message }
    }
    fn fatal(message: String) -> Self {
        Self::new(DownloadFailureKind::Other, message)
    }
    fn retry(message: String) -> Self {
        Self::new(DownloadFailureKind::Interrupted, message)
    }
    fn io(error: std::io::Error) -> Self {
        let kind = if is_disk_full(&error) {
            DownloadFailureKind::DiskFull
        } else {
            DownloadFailureKind::Other
        };
        Self::new(kind, error.to_string())
    }
    fn retry_automatically(&self) -> bool {
        matches!(
            self.kind,
            DownloadFailureKind::Offline | DownloadFailureKind::Interrupted
        )
    }
    fn can_resume(&self) -> bool {
        self.retry_automatically()
            || matches!(
                self.kind,
                DownloadFailureKind::DiskFull | DownloadFailureKind::Cancelled
            )
    }
}

async fn fetch_once(
    from: &str,
    spec: &ModelSpec,
    part: &std::path::Path,
    expected_len: Option<u64>,
    emit: &impl Fn(u64, Option<u64>, DownloadPhase, Option<Fetch>),
) -> Result<u64, Fetch> {
    if is_cancel_requested() {
        return Err(Fetch::new(
            DownloadFailureKind::Cancelled,
            crate::i18n::tr("dl_err_cancelled"),
        ));
    }
    use std::time::{Duration, Instant};
    if let Some(dir) = part.parent() {
        tokio::fs::create_dir_all(dir).await.map_err(Fetch::io)?;
    }
    let raw_have = tokio::fs::metadata(part)
        .await
        .map(|m| m.len())
        .unwrap_or(0);
    // Jika file `.part` sudah sama/melebihi ukuran target (mis. korup), mulai ulang dari nol.
    let have = match expected_len {
        Some(exp) if raw_have >= exp => 0,
        _ => raw_have,
    };
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| Fetch::fatal(e.to_string()))?;
    let mut req = client.get(from);
    if have > 0 {
        req = req.header(reqwest::header::RANGE, format!("bytes={have}-"));
    }
    let resp = req.send().await.map_err(|e| {
        if e.is_connect() {
            Fetch::new(DownloadFailureKind::Offline, e.to_string())
        } else {
            Fetch::retry(crate::i18n::trf("dl_failed", &[("detail", &e.to_string())]))
        }
    })?;
    let status = resp.status();
    if status == reqwest::StatusCode::NOT_FOUND && spec.key.starts_with("wake-") {
        return Err(Fetch::fatal(crate::i18n::trf(
            "dl_wake_missing",
            &[("file", spec.file)],
        )));
    }
    if status == reqwest::StatusCode::NOT_FOUND && spec.key.starts_with("voice-") {
        return Err(Fetch::fatal(crate::i18n::tr("dl_voice_missing")));
    }
    if status.is_server_error() || status == reqwest::StatusCode::TOO_MANY_REQUESTS {
        return Err(Fetch::retry(crate::i18n::trf(
            "dl_server_busy",
            &[("status", &status.to_string())],
        )));
    }
    if !status.is_success() {
        return Err(Fetch::fatal(crate::i18n::trf(
            "dl_failed_status",
            &[("status", &status.to_string())],
        )));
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
        .map_err(Fetch::io)?;
    let mut stream = resp.bytes_stream();
    let mut downloaded = start;
    let mut last_emit = Instant::now();
    emit(downloaded, total, DownloadPhase::Downloading, None);
    while let Some(chunk) = stream.next().await {
        if is_cancel_requested() {
            let _ = file.flush().await;
            return Err(Fetch::new(
                DownloadFailureKind::Cancelled,
                crate::i18n::tr("dl_err_cancelled"),
            ));
        }
        let chunk = chunk.map_err(|e| Fetch::retry(e.to_string()))?;
        file.write_all(&chunk).await.map_err(Fetch::io)?;
        downloaded += chunk.len() as u64;
        if last_emit.elapsed() >= Duration::from_millis(200) {
            last_emit = Instant::now();
            emit(downloaded, total, DownloadPhase::Downloading, None);
        }
    }
    file.flush().await.map_err(Fetch::io)?;
    if let Some(t) = total {
        if downloaded < t {
            return Err(Fetch::retry(crate::i18n::tr("dl_cut_short")));
        }
    }
    Ok(downloaded)
}

/// Implementasi ringkas SHA-256 (FIPS 180-4) tanpa dependensi eksternal agar verifikasi integritas tetap jalan offline.
struct Sha256 {
    state: [u32; 8],
    len_bits: u64,
    buf: [u8; 64],
    buf_len: usize,
}

impl Sha256 {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    fn new() -> Self {
        Self {
            state: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
                0x5be0cd19,
            ],
            len_bits: 0,
            buf: [0; 64],
            buf_len: 0,
        }
    }

    fn compress(&mut self, block: &[u8; 64]) {
        let mut w = [0u32; 64];
        for (i, chunk) in block.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;
        for (&k, &word) in Self::K.iter().zip(w.iter()) {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = h
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(k)
                .wrapping_add(word);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        let next = [a, b, c, d, e, f, g, h];
        for (acc, delta) in self.state.iter_mut().zip(next) {
            *acc = acc.wrapping_add(delta);
        }
    }

    fn update(&mut self, mut data: &[u8]) {
        self.len_bits = self.len_bits.wrapping_add((data.len() as u64) * 8);
        if self.buf_len > 0 {
            let need = 64 - self.buf_len;
            let take = need.min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                self.compress(&block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            self.compress(&block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    fn finalize_hex(mut self) -> String {
        let len_bits = self.len_bits;
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            self.buf[self.buf_len..].fill(0);
            let block = self.buf;
            self.compress(&block);
            self.buf_len = 0;
        }
        self.buf[self.buf_len..56].fill(0);
        self.buf[56..64].copy_from_slice(&len_bits.to_be_bytes());
        let block = self.buf;
        self.compress(&block);

        let mut out = String::with_capacity(64);
        for word in self.state {
            use std::fmt::Write;
            let _ = write!(&mut out, "{word:08x}");
        }
        out
    }
}

fn sha256_file(path: &std::path::Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize_hex())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_recovery_preserves_only_resumable_parts() {
        let no_space = std::io::Error::from_raw_os_error(if cfg!(windows) { 112 } else { 28 });
        let disk = Fetch::io(no_space);
        assert_eq!(disk.kind, DownloadFailureKind::DiskFull);
        assert!(disk.can_resume());
        assert!(!disk.retry_automatically());
        let offline = Fetch::new(DownloadFailureKind::Offline, String::new());
        assert!(offline.can_resume() && offline.retry_automatically());
        let corrupt = Fetch::new(DownloadFailureKind::Checksum, String::new());
        assert!(!corrupt.can_resume() && !corrupt.retry_automatically());
    }

    #[test]
    fn prebuilt_wake_words() {
        assert_eq!(wake_key("Hey Luna"), HEY_LUNA);
        assert!(is_prebuilt_wake(HEY_JARVIS));
        assert!(is_prebuilt_wake(HEY_LUNA));
        assert!(is_prebuilt_wake("wake-alexa"));
        assert!(!is_prebuilt_wake("wake-friday"));
        assert!(!is_prebuilt_wake("wake-hey-mycroft"));
        assert!(!is_prebuilt_wake("wake-hey-rhasspy"));
        assert_eq!(spec(HEY_LUNA).file, "wake-hey-luna.onnx");
        assert!(is_prebuilt_wake(HEY_JARVIS_V2));
        assert_eq!(spec(HEY_JARVIS_V2).file, "wake-hey-jarvis-v2.onnx");
        assert_eq!(
            expected_asset(HEY_LUNA, false).map(|(b, _)| b),
            Some(206_975)
        );
    }

    #[test]
    fn sha256_matches_nist_vectors() {
        let hash = |b: &[u8]| {
            let mut h = Sha256::new();
            h.update(b);
            h.finalize_hex()
        };
        assert_eq!(
            hash(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hash(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hash(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn all_models_are_pinned_with_size_and_sha256() {
        for m in all() {
            let resolved = url(&m);
            assert!(
                !resolved.contains("/resolve/main/"),
                "URL {} masih memakai branch mutable main",
                m.key
            );
            let (bytes, sha) = expected_asset(m.key, false)
                .unwrap_or_else(|| panic!("model {} belum punya ukuran & sha256", m.key));
            assert!(bytes > 0);
            assert_eq!(sha.len(), 64);
            assert!(sha
                .chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
            if m.key.starts_with("voice-") {
                let (j_bytes, j_sha) = expected_asset(m.key, true)
                    .unwrap_or_else(|| panic!("config json {} belum punya ukuran & sha256", m.key));
                assert!(j_bytes > 0);
                assert_eq!(j_sha.len(), 64);
            }
        }
    }
}
