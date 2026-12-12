//! Riwayat percakapan: satu baris JSON per percakapan di
//! `%LOCALAPPDATA%\id.gogojarvis.app\history.jsonl`, paling banyak `MAX` baris.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager};

pub const EVENT: &str = "history://added";
const MAX: usize = 300;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Entry {
    /// Waktu lokal, format RFC 3339.
    pub at: String,
    pub heard: String,
    pub reply: String,
    pub action: Option<String>,
    pub latency_ms: Option<u32>,
}

#[derive(Default)]
pub struct History {
    lock: Mutex<()>,
}

fn path(app: &AppHandle) -> PathBuf {
    app.path()
        .app_local_data_dir()
        .unwrap_or_else(|_| std::env::temp_dir().join("gogojarvis"))
        .join("history.jsonl")
}

pub fn read_file(path: &Path) -> Vec<Entry> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

/// Tambah satu entri; file dipangkas ke `MAX` entri terakhir.
pub fn append_file(path: &Path, entry: &Entry, max: usize) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut entries = read_file(path);
    if entries.len() >= max {
        entries.drain(..entries.len() + 1 - max);
        let mut text = String::new();
        for e in entries.iter().chain(Some(entry)) {
            text.push_str(&serde_json::to_string(e).unwrap_or_default());
            text.push('\n');
        }
        return fs::write(path, text);
    }
    let mut f = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    writeln!(f, "{}", serde_json::to_string(entry).unwrap_or_default())
}

pub fn add(
    app: &AppHandle,
    heard: &str,
    reply: &str,
    action: Option<String>,
    latency_ms: Option<u32>,
) {
    let entry = Entry {
        at: chrono::Local::now().to_rfc3339(),
        heard: heard.trim().to_string(),
        reply: reply.trim().to_string(),
        action,
        latency_ms,
    };
    let history = app.state::<History>();
    let _guard = history.lock.lock().unwrap_or_else(|e| e.into_inner());
    if let Err(e) = append_file(&path(app), &entry, MAX) {
        log::warn!("riwayat: {e}");
        return;
    }
    let _ = app.emit(EVENT, &entry);
}

/// Terbaru lebih dulu.
pub fn list(app: &AppHandle) -> Vec<Entry> {
    let history = app.state::<History>();
    let _guard = history.lock.lock().unwrap_or_else(|e| e.into_inner());
    let mut entries = read_file(&path(app));
    entries.reverse();
    entries
}

pub fn clear(app: &AppHandle) -> Result<(), String> {
    let history = app.state::<History>();
    let _guard = history.lock.lock().unwrap_or_else(|e| e.into_inner());
    match fs::remove_file(path(app)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Riwayat tidak bisa dihapus: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(n: usize) -> Entry {
        Entry {
            at: format!("2026-11-28T10:{n:02}:00+07:00"),
            heard: format!("Jarvis, perintah {n}"),
            reply: "Baik.".into(),
            action: None,
            latency_ms: Some(300),
        }
    }

    #[test]
    fn appends_and_trims() {
        let dir = std::env::temp_dir().join(format!("jarvis-history-test-{}", std::process::id()));
        let file = dir.join("history.jsonl");
        let _ = fs::remove_file(&file);
        for n in 0..7 {
            append_file(&file, &entry(n), 5).unwrap();
        }
        let got = read_file(&file);
        assert_eq!(got.len(), 5);
        assert_eq!(got[0], entry(2));
        assert_eq!(got[4], entry(6));
        let _ = fs::remove_dir_all(&dir);
    }
}
