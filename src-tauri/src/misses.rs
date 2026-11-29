//! Catatan perintah yang tidak dikenali aturan lokal, di
//! `%LOCALAPPDATA%\id.gogojarvis.app\logs\misses.jsonl`.
//!
//! Tiap baris: ucapan, siapa yang akhirnya menjawab (AI, Wikipedia, atau tidak ada),
//! dan aksi yang dipilih AI. Yang sering muncul bisa dijadikan aturan bawaan atau
//! perintah buatan sendiri, supaya panggilan AI makin jarang. File diputar di 512 KB.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

const MAX_BYTES: u64 = 512 * 1024;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Miss {
    pub at: String,
    pub text: String,
    /// "ai", "wikipedia", atau "none".
    pub via: String,
    /// Aksi yang akhirnya dijalankan (label overlay), kalau ada.
    pub action: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct TopMiss {
    pub text: String,
    pub count: usize,
    pub via: String,
    pub action: Option<String>,
}

static LOCK: Mutex<()> = Mutex::new(());

fn path() -> Option<PathBuf> {
    crate::crashlog::dir().map(|d| d.join("misses.jsonl"))
}

/// Catat satu perintah yang tidak dikenal. Kegagalan menulis diabaikan.
pub fn record(text: &str, via: &str, action: Option<String>) {
    let Some(path) = path() else { return };
    let entry = Miss {
        at: chrono::Local::now().to_rfc3339(),
        text: text.trim().to_string(),
        via: via.into(),
        action,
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
        log::warn!("misses.jsonl: {e}");
    }
}

fn key(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Ucapan yang paling sering tidak dikenali, terbanyak di atas.
pub fn top_from(lines: &str, limit: usize) -> Vec<TopMiss> {
    let mut map: HashMap<String, TopMiss> = HashMap::new();
    for m in lines
        .lines()
        .filter_map(|l| serde_json::from_str::<Miss>(l).ok())
    {
        let k = key(&m.text);
        if k.is_empty() {
            continue;
        }
        let e = map.entry(k).or_insert_with(|| TopMiss {
            text: m.text.clone(),
            count: 0,
            via: m.via.clone(),
            action: None,
        });
        e.count += 1;
        // Yang terbaru menang: AI bisa saja memilih aksi berbeda dari waktu ke waktu.
        e.via = m.via;
        if m.action.is_some() {
            e.action = m.action;
        }
    }
    let mut list: Vec<TopMiss> = map.into_values().collect();
    list.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.text.cmp(&b.text)));
    list.truncate(limit);
    list
}

pub fn top(limit: usize) -> Vec<TopMiss> {
    let Some(path) = path() else {
        return Vec::new();
    };
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let old = fs::read_to_string(path.with_extension("old.jsonl")).unwrap_or_default();
    let new = fs::read_to_string(&path).unwrap_or_default();
    top_from(&(old + &new), limit)
}

pub fn clear() {
    let Some(path) = path() else { return };
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let _ = fs::remove_file(path.with_extension("old.jsonl"));
    let _ = fs::remove_file(&path);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_and_sorts() {
        let line = |t: &str, via: &str, a: Option<&str>| {
            serde_json::to_string(&Miss {
                at: String::new(),
                text: t.into(),
                via: via.into(),
                action: a.map(str::to_string),
            })
            .unwrap()
        };
        let text = [
            line("Nyalakan lampu kamar", "none", None),
            line("nyalakan lampu kamar.", "ai", Some("Google · lampu")),
            line("apa itu rust", "wikipedia", Some("Wikipedia")),
            "rusak".into(),
        ]
        .join("\n");
        let top = top_from(&text, 10);
        assert_eq!(top.len(), 2);
        assert_eq!(top[0].count, 2);
        assert_eq!(top[0].via, "ai");
        assert_eq!(top[0].action.as_deref(), Some("Google · lampu"));
    }
}
