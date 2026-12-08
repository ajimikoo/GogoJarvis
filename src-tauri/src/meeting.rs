//! Debounce for the Windows microphone activity watcher.

use std::time::{Duration, Instant};

const START: Duration = Duration::from_secs(3);
const END: Duration = Duration::from_secs(2);

#[derive(Default)]
pub struct Session {
    pub active: Option<String>,
    pending: Option<(Option<String>, Instant)>,
}

impl Session {
    pub fn observe(&mut self, candidate: Option<String>, now: Instant) -> bool {
        if candidate == self.active {
            self.pending = None;
            return false;
        }
        let delay = if candidate.is_some() && self.active.is_none() {
            START
        } else {
            END
        };
        let (pending, deadline) = self
            .pending
            .get_or_insert_with(|| (candidate.clone(), now + delay));
        if *pending != candidate {
            *pending = candidate;
            *deadline = now + delay;
        }
        if now < *deadline {
            return false;
        }
        self.active = self.pending.take().and_then(|(next, _)| next);
        true
    }

    pub fn timeout_ms(&self, now: Instant) -> Option<u32> {
        self.pending.as_ref().map(|(_, deadline)| {
            deadline
                .saturating_duration_since(now)
                .as_millis()
                .saturating_add(1) as u32
        })
    }
}

#[cfg(any(windows, test))]
fn restore_recorded(path: &std::path::Path, restore: impl FnOnce(&str) -> bool) -> bool {
    let id = match std::fs::read_to_string(path) {
        Ok(id) => id,
        Err(e) => return e.kind() == std::io::ErrorKind::NotFound,
    };
    if id.is_empty() || !restore(&id) {
        return false;
    }
    std::fs::remove_file(path).is_ok()
}

#[cfg(windows)]
mod mic {
    use std::io::Write;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, TryLockError};
    use std::time::{Duration, Instant};

    static EXITING: AtomicBool = AtomicBool::new(false);
    static ACTIVE: Mutex<bool> = Mutex::new(false);

    fn marker() -> std::path::PathBuf {
        crate::data_dir().join("meeting-mic-muted")
    }

    fn restore() -> bool {
        super::restore_recorded(&marker(), |id| {
            crate::audio_out::restore_capture(id).is_some()
        })
    }

    pub fn recover() {
        // A panic can happen while a mute operation holds this lock.
        if let Ok(mut active) = ACTIVE.try_lock() {
            *active = false;
            if !restore() {
                log::warn!("Smart Call could not restore the recorded microphone endpoint");
            }
        }
    }

    pub fn shutdown() {
        EXITING.store(true, Ordering::Release);
        let deadline = Instant::now() + Duration::from_secs(1);
        loop {
            let mut active = match ACTIVE.try_lock() {
                Ok(active) => active,
                Err(TryLockError::Poisoned(err)) => err.into_inner(),
                Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(10));
                    continue;
                }
                Err(TryLockError::WouldBlock) => {
                    log::warn!("Smart Call microphone operation is still running; recovery marker retained");
                    return;
                }
            };
            *active = false;
            if !restore() {
                log::warn!("Smart Call could not restore the recorded microphone endpoint on exit");
            }
            return;
        }
    }

    pub fn set_active(value: bool) {
        let mut active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        *active = value && !EXITING.load(Ordering::Acquire);
        if !value {
            if !restore() {
                log::warn!("Smart Call could not restore the recorded microphone endpoint");
            }
            crate::overlay::set_sys_mic_muted(false);
        }
    }

    pub fn set_muted(muted: bool, language: &str) -> Result<bool, String> {
        let active = ACTIVE.lock().unwrap_or_else(|e| e.into_inner());
        if !muted {
            return restore()
                .then_some(false)
                .ok_or_else(|| crate::i18n::text(language, "meeting_restore_failed").into());
        }
        if !*active || EXITING.load(Ordering::Acquire) {
            return Err(crate::i18n::text(language, "meeting_no_session").into());
        }
        if marker().is_file() {
            return Err(crate::i18n::text(language, "meeting_restore_first").into());
        }
        let result = crate::audio_out::mute_capture(|id| {
            let path = marker();
            let tmp = path.with_extension("tmp");
            let result = (|| -> std::io::Result<()> {
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                let mut file = std::fs::File::create(&tmp)?;
                file.write_all(id.as_bytes())?;
                file.sync_all()?;
                std::fs::rename(tmp, path)
            })();
            result.is_ok()
        });
        if EXITING.load(Ordering::Acquire) {
            return restore()
                .then_some(false)
                .ok_or_else(|| crate::i18n::text(language, "meeting_restore_failed").into());
        }
        result
            .map(|_| true)
            .ok_or_else(|| crate::i18n::text(language, "meeting_mute_failed").into())
    }
}

pub fn recover_mic() {
    #[cfg(windows)]
    mic::recover();
}

pub fn shutdown() {
    #[cfg(windows)]
    mic::shutdown();
}

#[cfg(windows)]
pub use mic::set_active;

#[tauri::command]
pub fn set_system_mic_muted(app: tauri::AppHandle, muted: bool) -> Result<bool, String> {
    use tauri::Manager;
    let settings = app.state::<crate::settings::SettingsStore>().get();
    #[cfg(windows)]
    {
        if muted && (!settings.island_enabled || !settings.meeting_mode_enabled) {
            return Err(crate::i18n::text(&settings.ui_language, "meeting_no_session").into());
        }
        let next = mic::set_muted(muted, &settings.ui_language)?;
        crate::overlay::set_sys_mic_muted(next);
        Ok(next)
    }
    #[cfg(not(windows))]
    {
        let _ = muted;
        Err(crate::i18n::text(&settings.ui_language, "meeting_windows_only").into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_preserves_marker_until_the_original_endpoint_is_restored() {
        let marker = std::env::temp_dir().join(format!(
            "gogojarvis-test-meeting-mic-{}",
            std::process::id()
        ));
        std::fs::write(&marker, "capture-endpoint-a").unwrap();
        assert!(!restore_recorded(&marker, |id| {
            assert_eq!(id, "capture-endpoint-a");
            false
        }));
        assert!(marker.exists());
        assert!(restore_recorded(&marker, |id| id == "capture-endpoint-a"));
        assert!(!marker.exists());
        assert!(restore_recorded(&marker, |_| panic!("no saved microphone")));
    }

    #[test]
    fn ignores_short_capture_and_merges_brief_dropouts() {
        let mut session = Session::default();
        let now = Instant::now();
        let zoom = || Some("Zoom".to_string());
        assert!(!session.observe(zoom(), now));
        assert!(!session.observe(None, now + Duration::from_secs(1)));
        assert!(!session.observe(zoom(), now + Duration::from_secs(2)));
        assert!(session.observe(zoom(), now + Duration::from_secs(5)));
        assert!(!session.observe(None, now + Duration::from_secs(6)));
        assert!(!session.observe(zoom(), now + Duration::from_secs(7)));
        assert!(!session.observe(None, now + Duration::from_secs(8)));
        assert!(session.observe(None, now + Duration::from_secs(10)));
        assert_eq!(session.active, None);
    }
}
