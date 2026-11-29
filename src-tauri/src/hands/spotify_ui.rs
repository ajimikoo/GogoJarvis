//! "Putar Hindia di Spotify" tanpa Web API (yang sekarang butuh Premium):
//! buka `spotify:search:hindia` di aplikasi Spotify yang sudah login, lalu tekan tombol
//! Play hasil teratas lewat UI Automation Windows (aksesibilitas, bukan tangkapan layar).
//! Berjalan di thread latar; hasilnya dicek lewat Windows Media Session.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use super::{close, media, system};

/// Pengabar kegagalan: `session()` dicatat saat perintah dimulai, `notify(sesi, pesan)`
/// dipanggil kalau gagal. Pemanggil yang memutuskan pesan basi (sudah ada perintah baru)
/// dibuang, supaya kabar lama tidak memotong perintah yang lebih baru.
type SessionFn = Box<dyn Fn() -> u64 + Send + Sync>;
type NotifyFn = Box<dyn Fn(u64, &str) + Send + Sync>;
struct Notifier {
    session: SessionFn,
    notify: NotifyFn,
}
static ON_FAIL: OnceLock<Notifier> = OnceLock::new();

/// Diisi saat Jarvis mulai (biasanya: ucapkan lewat overlay kalau sesinya masih sama).
pub fn on_failure(
    session: impl Fn() -> u64 + Send + Sync + 'static,
    notify: impl Fn(u64, &str) + Send + Sync + 'static,
) {
    let _ = ON_FAIL.set(Notifier {
        session: Box::new(session),
        notify: Box::new(notify),
    });
}

/// Buka pencarian lalu putar hasil teratas di latar belakang. `Ok(true)` hanya berarti
/// pencarian sudah dibuka; kalau tombolnya tidak ketemu, `fail_msg` diucapkan nanti.
/// `alive` adalah cek milik perintah pemanggil: sesi dicatat dulu, baru `alive` dicek,
/// jadi sesi yang tercatat pasti milik perintah ini (bukan perintah lebih baru).
/// Kalau perintahnya sudah basi, tidak ada yang dibuka dan hasilnya `Ok(false)`.
pub fn play_search(
    query: &str,
    fail_msg: String,
    alive: &dyn Fn() -> bool,
) -> Result<bool, String> {
    let session = ON_FAIL.get().map(|n| (n.session)());
    if !alive() {
        return Ok(false);
    }
    system::shell_open(&format!("spotify:search:{}", super::url_encode(query)))?;
    let query = query.to_string();
    std::thread::spawn(move || {
        let ok = click_until(&query, Duration::from_secs(15));
        log::info!("spotify: putar “{query}” → {ok}");
        if let (false, Some(n), Some(session)) = (ok, ON_FAIL.get(), session) {
            (n.notify)(session, &fail_msg);
        }
    });
    Ok(true)
}

fn click_until(query: &str, timeout: Duration) -> bool {
    let until = Instant::now() + timeout;
    // Beri waktu halaman pencarian berganti, supaya tidak menekan hasil pencarian lama.
    std::thread::sleep(Duration::from_millis(1200));
    while Instant::now() < until {
        if let Some(hwnd) = spotify_window() {
            match imp::play_buttons(hwnd) {
                Ok(buttons) => {
                    let names: Vec<String> = buttons.iter().map(|(n, _)| n.clone()).collect();
                    if let Some(i) = pick(&names, query) {
                        log::info!("spotify: tekan “{}”", names[i]);
                        // Tekan elemen yang sama persis (bukan indeks), supaya tombol lain
                        // tidak tertekan kalau daftar hasil berubah.
                        if imp::invoke(&buttons[i].1).is_ok()
                            && media::wait_playing("spotify", Duration::from_secs(4))
                        {
                            return true;
                        }
                    }
                }
                Err(e) => log::warn!("spotify: UI Automation: {e}"),
            }
        }
        std::thread::sleep(Duration::from_millis(600));
    }
    false
}

fn spotify_window() -> Option<isize> {
    close::windows()
        .into_iter()
        .find(|w| w.exe == "spotify.exe")
        .map(|w| w.id)
}

/// Awalan nama tombol Play di Spotify (bahasa Inggris dan Indonesia).
const PLAY_PREFIXES: &[&str] = &["play ", "putar ", "mainkan "];

/// Pilih tombol "Play <judul>" pertama yang cocok dengan pencarian. Tombol Play/Pause
/// di bar pemutar (tanpa judul) dilewati.
pub fn pick(names: &[String], query: &str) -> Option<usize> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return None;
    }
    // Kata pendek hanya dibuang untuk pencocokan per kata; judul "7" tetap dicocokkan utuh.
    let words: Vec<&str> = q.split_whitespace().filter(|w| w.len() >= 2).collect();
    let rests: Vec<Option<String>> = names
        .iter()
        .map(|n| {
            let n = n.to_lowercase();
            PLAY_PREFIXES
                .iter()
                .find_map(|p| n.strip_prefix(p).map(|r| r.trim().to_string()))
                .filter(|r| !r.is_empty())
        })
        .collect();
    // Cocok penuh dulu ("hindia"), baru semua katanya ada ("evaluasi hindia").
    rests
        .iter()
        .position(|r| r.as_deref().is_some_and(|r| r.contains(&q)))
        .or_else(|| {
            (!words.is_empty()).then_some(())?;
            rests.iter().position(|r| {
                r.as_deref()
                    .is_some_and(|r| words.iter().all(|w| r.contains(w)))
            })
        })
}

#[cfg(windows)]
mod imp {
    use windows::core::Interface;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern,
        TreeScope_Descendants, UIA_ButtonControlTypeId, UIA_InvokePatternId,
    };

    use super::PLAY_PREFIXES;

    /// Semua tombol di jendela, urut sesuai tampilan.
    fn buttons(hwnd: isize) -> windows::core::Result<Vec<IUIAutomationElement>> {
        // SAFETY: panggilan COM biasa; objek dilepas otomatis oleh wrapper `windows`.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
            let root = uia.ElementFromHandle(HWND(hwnd as *mut _))?;
            let all = root.FindAll(TreeScope_Descendants, &uia.CreateTrueCondition()?)?;
            let mut out = Vec::new();
            for i in 0..all.Length()? {
                let Ok(e) = all.GetElement(i) else { continue };
                if e.CurrentControlType()
                    .is_ok_and(|t| t == UIA_ButtonControlTypeId)
                {
                    out.push(e);
                }
            }
            Ok(out)
        }
    }

    /// Tombol di jendela beserta namanya; nama kosong untuk yang bukan tombol Play.
    pub fn play_buttons(hwnd: isize) -> Result<Vec<(String, IUIAutomationElement)>, String> {
        let all = buttons(hwnd).map_err(|e| e.to_string())?;
        Ok(all
            .into_iter()
            .map(|e| {
                // SAFETY: lihat `buttons`.
                let name = unsafe { e.CurrentName() }
                    .map(|s| s.to_string())
                    .unwrap_or_default();
                let l = name.to_lowercase();
                let name = if PLAY_PREFIXES.iter().any(|p| l.starts_with(p)) {
                    name
                } else {
                    String::new()
                };
                (name, e)
            })
            .collect())
    }

    /// Tekan elemen ini. Kalau sudah hilang dari layar, gagal (tidak menekan yang lain).
    pub fn invoke(el: &IUIAutomationElement) -> Result<(), String> {
        // SAFETY: lihat `buttons`.
        unsafe {
            let pattern = el
                .GetCurrentPattern(UIA_InvokePatternId)
                .map_err(|e| e.to_string())?;
            let invoke: IUIAutomationInvokePattern = pattern.cast().map_err(|e| e.to_string())?;
            invoke.Invoke().map_err(|e| e.to_string())
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub struct Element;
    pub fn play_buttons(_hwnd: isize) -> Result<Vec<(String, Element)>, String> {
        Err("hanya di Windows".into())
    }
    pub fn invoke(_el: &Element) -> Result<(), String> {
        Err("hanya di Windows".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn picks_top_result_play_button() {
        let names = v(&[
            "",
            "Play",
            "Play Liked Songs",
            "Play Hindia",
            "Play Evaluasi by Hindia",
        ]);
        assert_eq!(pick(&names, "hindia"), Some(3));
        assert_eq!(pick(&names, "evaluasi hindia"), Some(4));
        assert_eq!(pick(&v(&["Putar", "Putar Hindia"]), "Hindia"), Some(1));
        assert_eq!(pick(&names, "tulus"), None);
        assert_eq!(pick(&v(&["Play"]), "play"), None);
        assert_eq!(pick(&v(&["Play", "Play 7"]), "7"), Some(1));
        assert_eq!(pick(&names, "  "), None);
    }
}
