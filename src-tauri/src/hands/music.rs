//! Musik lokal: cari file audio di folder Music (atau folder pilihan pengguna),
//! saring dengan judul yang diucapkan, tulis playlist .m3u lalu buka dengan pemutar
//! bawaan Windows. Tanpa indeks dan tanpa proses latar: folder dipindai saat diminta.

use std::path::{Path, PathBuf};

const EXTS: &[&str] = &["mp3", "m4a", "flac", "wav", "ogg", "opus", "wma", "aac"];
const MAX_FILES: usize = 5000;
const MAX_DEPTH: usize = 5;
/// Batas isi playlist acak (tanpa judul).
const SHUFFLE_LIMIT: usize = 200;

/// Folder musik: pengaturan, lalu `%USERPROFILE%\Music`, lalu Music di OneDrive.
pub fn music_dir(custom: &str) -> Option<PathBuf> {
    if !custom.trim().is_empty() {
        let p = PathBuf::from(custom.trim());
        return p.is_dir().then_some(p);
    }
    let home = std::env::var_os("USERPROFILE").map(PathBuf::from)?;
    [home.join("Music"), home.join("OneDrive").join("Music")]
        .into_iter()
        .find(|p| p.is_dir())
}

fn scan(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_DEPTH || out.len() >= MAX_FILES {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        if out.len() >= MAX_FILES {
            return;
        }
        let path = e.path();
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_dir() {
            scan(&path, depth + 1, out);
        } else if path
            .extension()
            .and_then(|x| x.to_str())
            .is_some_and(|x| EXTS.contains(&x.to_lowercase().as_str()))
        {
            out.push(path);
        }
    }
}

fn norm(text: &str) -> String {
    text.to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// File yang cocok dengan judul: semua kata judul ada di nama file atau nama foldernya
/// (artis/album). Diurutkan supaya kecocokan di nama file didahulukan.
pub fn filter(files: &[PathBuf], root: &Path, query: &str) -> Vec<PathBuf> {
    let q: Vec<String> = norm(query).split(' ').map(str::to_string).collect();
    if q.iter().all(|w| w.is_empty()) {
        return files.to_vec();
    }
    let mut scored: Vec<(usize, &PathBuf)> = files
        .iter()
        .filter_map(|f| {
            let rel = f.strip_prefix(root).unwrap_or(f);
            let stem = norm(&f.file_stem()?.to_string_lossy());
            let all = norm(&rel.with_extension("").to_string_lossy());
            if !q.iter().all(|w| all.contains(w.as_str())) {
                return None;
            }
            let in_name = q.iter().filter(|w| stem.contains(w.as_str())).count();
            Some((in_name, f))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    scored.into_iter().map(|(_, f)| f.clone()).collect()
}

/// Acak urutan tanpa crate tambahan (xorshift dari jam).
fn shuffle(list: &mut [PathBuf]) {
    let mut x = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9E37_79B9)
        | 1;
    for i in (1..list.len()).rev() {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        list.swap(i, (x % (i as u64 + 1)) as usize);
    }
}

pub struct Found {
    pub playlist: PathBuf,
    pub count: usize,
    /// Nama file pertama (tanpa ekstensi), untuk diucapkan.
    pub first: String,
}

/// Siapkan playlist. `Err` berisi kalimat yang siap diucapkan.
pub fn prepare(custom_dir: &str, query: Option<&str>, en: bool) -> Result<Found, String> {
    let Some(root) = music_dir(custom_dir) else {
        return Err(if en {
            "I can't find your Music folder. Set it in Settings > Commands.".into()
        } else {
            "Folder musik tidak ditemukan. Atur di Pengaturan > Perintah & aplikasi.".into()
        });
    };
    let mut files = Vec::new();
    scan(&root, 0, &mut files);
    if files.is_empty() {
        return Err(if en {
            "There are no songs in your Music folder yet.".into()
        } else {
            "Belum ada lagu di folder musik.".into()
        });
    }
    let mut list = match query {
        Some(q) => filter(&files, &root, q),
        None => files,
    };
    if list.is_empty() {
        let q = query.unwrap_or_default();
        return Err(if en {
            format!("I couldn't find “{q}” in your Music folder.")
        } else {
            format!("Lagu “{q}” tidak ada di folder musik.")
        });
    }
    if query.is_none() {
        shuffle(&mut list);
        list.truncate(SHUFFLE_LIMIT);
    }
    let first = list[0]
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut m3u = String::from("#EXTM3U\r\n");
    for f in &list {
        m3u.push_str(&f.to_string_lossy());
        m3u.push_str("\r\n");
    }
    let playlist = std::env::temp_dir().join("gogojarvis-musik.m3u8");
    std::fs::write(&playlist, m3u).map_err(|e| e.to_string())?;
    Ok(Found {
        playlist,
        count: list.len(),
        first,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_by_words_in_path() {
        let root = PathBuf::from("/m");
        let files: Vec<PathBuf> = [
            "/m/Hindia/Menari Dengan Bayangan/Evaluasi.mp3",
            "/m/Hindia/Secukupnya.flac",
            "/m/Lain/Lagu Santai.mp3",
        ]
        .iter()
        .map(PathBuf::from)
        .collect();
        assert_eq!(filter(&files, &root, "hindia").len(), 2);
        assert_eq!(
            filter(&files, &root, "evaluasi hindia"),
            vec![PathBuf::from(
                "/m/Hindia/Menari Dengan Bayangan/Evaluasi.mp3"
            )]
        );
        assert!(filter(&files, &root, "coldplay").is_empty());
    }
}
