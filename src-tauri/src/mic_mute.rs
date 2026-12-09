//! Simpan status bisu di data lokal Jarvis.

use std::{
    fs,
    io::{self, ErrorKind},
    path::Path,
};

pub const FILE_NAME: &str = "mic-muted";

pub fn load(path: &Path) -> io::Result<bool> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(text.trim() != "unmuted"),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

pub fn save(path: &Path, muted: bool) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    fs::write(path, if muted { "muted" } else { "unmuted" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };

    struct TestDir(PathBuf);

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_file(self.0.join(FILE_NAME));
            let _ = fs::remove_dir(&self.0);
        }
    }

    #[test]
    fn defaults_to_unmuted_and_remembers_toggle_state() {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap();
        let dir = std::env::temp_dir().join(format!(
            "jarvis-mic-mute-test-{}-{}",
            std::process::id(),
            stamp.as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        let dir = TestDir(dir);
        let path = dir.0.join(FILE_NAME);
        assert!(!load(&path).unwrap());
        save(&path, true).unwrap();
        assert!(load(&path).unwrap());
        save(&path, false).unwrap();
        assert!(!load(&path).unwrap());
        // Kompatibel dengan file penanda 0-byte dari versi lama.
        fs::write(&path, "").unwrap();
        assert!(load(&path).unwrap());
    }
}
