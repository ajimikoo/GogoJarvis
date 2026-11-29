//! Catatan tebakan model perintah lokal, di
//! `%LOCALAPPDATA%\id.gogojarvis.app\logs\guesses.jsonl`.
//!
//! Tiap baris: kalimat, label tebakan, keyakinan, porsi kata yang dikenal, diterima
//! atau tidak, dan siapa yang akhirnya menjawab. Dipakai untuk menyetel ambang di
//! `hands/skills.rs` dan mencari contoh kalimat baru untuk `data/skills/`.
//! Hanya ditulis kalau Riwayat aktif. File diputar di 512 KB.

use std::fs;
use std::io::Write;
use std::sync::Mutex;

use serde::Serialize;

use crate::hands::Prediction;

const MAX_BYTES: u64 = 512 * 1024;

static LOCK: Mutex<()> = Mutex::new(());

#[derive(Serialize)]
struct Entry<'a> {
    at: String,
    text: &'a str,
    #[serde(flatten)]
    prediction: &'a Prediction,
    /// "lokal", "ai", "wikipedia", atau "none".
    via: &'a str,
}

pub fn record(text: &str, prediction: &Prediction, via: &str) {
    let Some(path) = crate::crashlog::dir().map(|d| d.join("guesses.jsonl")) else {
        return;
    };
    let entry = Entry {
        at: chrono::Local::now().to_rfc3339(),
        text: text.trim(),
        prediction,
        via,
    };
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let result = (|| -> std::io::Result<()> {
        if fs::metadata(&path).map(|m| m.len()).unwrap_or(0) > MAX_BYTES {
            let _ = fs::rename(&path, path.with_extension("old.jsonl"));
        }
        let mut f = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?;
        writeln!(f, "{}", serde_json::to_string(&entry).unwrap_or_default())
    })();
    if let Err(e) = result {
        log::warn!("guesses.jsonl: {e}");
    }
}
