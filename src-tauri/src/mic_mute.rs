//! Simpan status bisu di data lokal Jarvis.

use std::{
    fs,
    io::{self, ErrorKind},
    path::Path,
};

pub const FILE_NAME: &str = "mic-muted";

pub fn load(path: &Path) -> io::Result<bool> {
    path.try_exists()
}

pub fn save(path: &Path, muted: bool) -> io::Result<()> {
    if muted {
        match fs::File::create_new(path) {
            Ok(_) => Ok(()),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(()),
            Err(e) => Err(e),
        }
    } else {
        match fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    }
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
    fn remembers_mute_until_microphone_is_enabled_again() {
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
        save(&path, true).unwrap();
        save(&path, false).unwrap();
        assert!(!load(&path).unwrap());
        save(&path, false).unwrap();
    }
}
