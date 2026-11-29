//! Voice Match di sisi aplikasi: sidik suara tersimpan, pemuatan model sesaat,
//! dan pendaftaran suara dari Pengaturan.
//!
//! Model (~26 MB di disk, ~70 MB RAM) baru dimuat di latar saat wake word terdengar,
//! dinilai bersamaan dengan pengenalan suara (jadi hampir tidak menambah jeda), lalu
//! dilepas lagi setelah 2 menit tidak dipakai. Saat siaga, Voice Match tidak memakan RAM.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

use super::speaker::{self, Speaker};

pub const ENROLL_EVENT: &str = "ear://enroll";
/// Jumlah kalimat yang diucapkan saat mendaftar.
pub const ENROLL_PHRASES: usize = 3;
/// Pendaftaran dibatalkan kalau tidak selesai dalam waktu ini.
pub const ENROLL_TIMEOUT: Duration = Duration::from_secs(90);
/// Model dilepas dari RAM setelah tidak dipakai selama ini.
const UNLOAD_AFTER: Duration = Duration::from_secs(120);

#[derive(Serialize, Deserialize)]
struct Print {
    version: u32,
    embedding: Vec<f32>,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct EnrollProgress {
    pub step: usize,
    pub total: usize,
    pub done: bool,
    pub error: Option<String>,
}

fn print_path(app: &AppHandle) -> PathBuf {
    app.path()
        .app_local_data_dir()
        .unwrap_or_else(|_| std::env::temp_dir().join("gogojarvis"))
        .join("voiceprint.json")
}

/// Ada berkas sidik suara (meski mungkin rusak).
pub fn has_print(app: &AppHandle) -> bool {
    print_path(app).exists()
}

/// Sidik suara yang sudah didaftarkan, kalau ada.
pub fn load_print(app: &AppHandle) -> Option<Vec<f32>> {
    let text = std::fs::read_to_string(print_path(app)).ok()?;
    let p: Print = serde_json::from_str(&text).ok()?;
    (p.version == 1 && !p.embedding.is_empty()).then_some(p.embedding)
}

fn save_print(app: &AppHandle, embedding: Vec<f32>) -> Result<(), String> {
    let path = print_path(app);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string(&Print {
        version: 1,
        embedding,
    })
    .map_err(|e| e.to_string())?;
    // Tulis ke berkas sementara dulu, supaya sidik lama tetap utuh kalau penyimpanan gagal.
    let tmp = path.with_extension("json.tmp");
    let result = std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, &path));
    if let Err(e) = result {
        let _ = std::fs::remove_file(&tmp);
        return Err(format!("Sidik suara tidak bisa disimpan: {e}"));
    }
    Ok(())
}

pub fn delete_print(app: &AppHandle) -> Result<(), String> {
    match std::fs::remove_file(print_path(app)) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Sidik suara tidak bisa dihapus: {e}")),
    }
}

/// Rata-rata beberapa sidik suara (sudah dinormalisasi) jadi satu.
pub fn average(prints: &[Vec<f32>]) -> Option<Vec<f32>> {
    let first = prints.first()?;
    let mut sum = vec![0f32; first.len()];
    for p in prints {
        sum.iter_mut().zip(p).for_each(|(s, v)| *s += v);
    }
    speaker::normalize(&mut sum);
    Some(sum)
}

/// Hitung dan simpan sidik suara dari rekaman pendaftaran. `commit` dipanggil tepat sebelum
/// menyimpan; `None` berarti pendaftaran sudah dibatalkan dan tidak boleh disimpan. Nilai
/// yang dikembalikan (mis. kunci) dipegang selama menyimpan.
pub fn finish_enroll<G>(
    app: &AppHandle,
    model: &Path,
    samples: &[Vec<f32>],
    commit: impl FnOnce() -> Option<G>,
) -> Result<(), String> {
    let spk = Speaker::load(model)?;
    let prints = samples
        .iter()
        .map(|a| spk.embed(a))
        .collect::<Result<Vec<_>, _>>()?;
    // Kalimat yang jauh berbeda dari yang lain biasanya rekaman yang salah
    // (ada orang lain bicara, atau terpotong). Minta ulang daripada menyimpan sidik buruk.
    for (i, a) in prints.iter().enumerate() {
        for b in prints.iter().skip(i + 1) {
            if speaker::similarity(a, b) < 0.35 {
                return Err(
                    "Rekaman kurang konsisten. Coba lagi di tempat yang lebih tenang.".into(),
                );
            }
        }
    }
    let avg = average(&prints).ok_or("Belum ada rekaman")?;
    let _held = commit().ok_or("Pendaftaran dibatalkan")?;
    save_print(app, avg)
}

/// Model Voice Match yang dimuat sesaat setelah wake word dan dilepas saat lama tidak dipakai.
#[derive(Default)]
pub struct Matcher {
    model: Arc<Mutex<Option<Arc<Speaker>>>>,
    loading: Option<std::thread::JoinHandle<()>>,
    last_used: Option<Instant>,
}

impl Matcher {
    /// Mulai memuat model di latar (dipanggil saat wake word terdengar).
    pub fn prepare(&mut self, path: &Path) {
        self.last_used = Some(Instant::now());
        if self.model.lock().unwrap().is_some() || self.loading.is_some() {
            return;
        }
        let slot = self.model.clone();
        let path = path.to_path_buf();
        self.loading = std::thread::Builder::new()
            .name("jarvis-voicematch".into())
            .spawn(move || {
                let started = Instant::now();
                match Speaker::load(&path) {
                    Ok(m) => {
                        log::info!(
                            "Voice Match dimuat dalam {} ms",
                            started.elapsed().as_millis()
                        );
                        *slot.lock().unwrap() = Some(Arc::new(m));
                    }
                    Err(e) => log::warn!("{e}"),
                }
            })
            .ok();
    }

    /// Model siap pakai (menunggu pemuatan yang sedang berjalan).
    pub fn model(&mut self, path: &Path) -> Option<Arc<Speaker>> {
        self.prepare(path);
        if let Some(h) = self.loading.take() {
            let _ = h.join();
        }
        self.last_used = Some(Instant::now());
        self.model.lock().unwrap().clone()
    }

    /// Lepas model dari RAM kalau sudah lama tidak dipakai.
    pub fn idle(&mut self) {
        // Pemuatan yang sudah selesai (wake word tanpa perintah) dibereskan dulu,
        // supaya modelnya bisa dilepas.
        if self.loading.as_ref().is_some_and(|h| h.is_finished()) {
            if let Some(h) = self.loading.take() {
                let _ = h.join();
            }
        }
        let stale = self.last_used.is_some_and(|t| t.elapsed() >= UNLOAD_AFTER);
        if stale && self.loading.is_none() && self.model.lock().unwrap().take().is_some() {
            log::info!("Voice Match dilepas dari memori (tidak dipakai)");
            self.last_used = None;
        }
    }
}

/// Nilai satu ucapan. `Ok(skor)`; diterima kalau skor ≥ ambang.
pub fn score(model: &Speaker, print: &[f32], audio: &[f32]) -> Result<f32, String> {
    let emb = model.embed(audio)?;
    Ok(speaker::similarity(&emb, print))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn average_is_normalized() {
        let a = vec![1.0, 0.0];
        let b = vec![0.0, 1.0];
        let avg = average(&[a, b]).unwrap();
        let norm: f32 = avg.iter().map(|x| x * x).sum::<f32>().sqrt();
        assert!((norm - 1.0).abs() < 1e-6);
        assert!((avg[0] - avg[1]).abs() < 1e-6);
        assert!(average(&[]).is_none());
    }
}
