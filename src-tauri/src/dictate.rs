//! Dikte cepat (Hold-to-Dictate) ala Flow: tahan satu tombol/kombinasi di aplikasi
//! mana pun, bicara, lepaskan → hasil transkripsi langsung ditempel ke kursor aktif dan
//! isi clipboard sebelumnya dipulihkan.
//!
//! Memakai `WH_KEYBOARD_LL` non-blocking (hanya mengintip tombol pemicu, tidak pernah menelan
//! ketikan normal atau mencuri fokus). Perekaman memakai ulang stream mikrofon di `Ear`.

use std::sync::Mutex;
use std::time::{Duration, Instant};
use tauri::{AppHandle, Manager};

use crate::assistant::{self, Assistant};
use crate::ear::Ear;
use crate::settings::SettingsStore;
use crate::voice;

/// Tahan kurang dari ini dianggap tersentuh tidak sengaja / batal.
pub const MIN_HOLD: Duration = Duration::from_millis(180);

/// Spesifikasi pemicu dikte yang sudah diparsing menjadi virtual key Win32.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trigger {
    pub canonical: String,
    pub vks: Vec<u32>,
    pub masks_alt_win: bool,
}

fn single_vk(token: &str) -> Option<(&'static str, u32, bool)> {
    match token.trim().to_ascii_lowercase().as_str() {
        "rightctrl" | "controlright" | "rctrl" | "ctrlkanan" => Some(("RightCtrl", 0xA3, false)),
        "leftctrl" | "controlleft" | "lctrl" | "ctrl" => Some(("Ctrl", 0xA2, false)),
        "rightalt" | "altright" | "ralt" | "altkanan" => Some(("RightAlt", 0xA5, true)),
        "leftalt" | "altleft" | "lalt" | "alt" => Some(("Alt", 0xA4, true)),
        "rightshift" | "shiftright" | "rshift" => Some(("RightShift", 0xA1, false)),
        "leftshift" | "shiftleft" | "lshift" | "shift" => Some(("Shift", 0xA0, false)),
        "leftwin" | "metaleft" | "lwin" | "win" => Some(("Win", 0x5B, true)),
        "rightwin" | "metaright" | "rwin" => Some(("RightWin", 0x5C, true)),
        "pause" => Some(("Pause", 0x13, false)),
        "capslock" => Some(("CapsLock", 0x14, false)),
        "scrolllock" => Some(("ScrollLock", 0x91, false)),
        "insert" => Some(("Insert", 0x2D, false)),
        _ => None,
    }
}

fn function_key(token: &str) -> Option<(String, u32)> {
    let trimmed = token.trim();
    let num_str = trimmed
        .strip_prefix('f')
        .or_else(|| trimmed.strip_prefix('F'))?;
    let n: u32 = num_str.parse().ok()?;
    if (1..=24).contains(&n) {
        Some((format!("F{n}"), 0x70 + n - 1))
    } else {
        None
    }
}

/// Urai string pemicu (mis. `"RightCtrl"`, `"Ctrl+Win"`, `"RightAlt"`, `"F8"`) menjadi `Trigger`.
pub fn parse_trigger(spec: &str) -> Option<Trigger> {
    let parts: Vec<&str> = spec
        .split('+')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() || parts.len() > 3 {
        return None;
    }
    let mut names = Vec::with_capacity(parts.len());
    let mut vks = Vec::with_capacity(parts.len());
    let mut masks_alt_win = false;
    for part in parts {
        if let Some((name, vk, mask)) = single_vk(part) {
            if !vks.contains(&vk) {
                names.push(name.to_string());
                vks.push(vk);
                masks_alt_win |= mask;
            }
        } else if let Some((name, vk)) = function_key(part) {
            if !vks.contains(&vk) {
                names.push(name);
                vks.push(vk);
            }
        } else {
            return None;
        }
    }
    Some(Trigger {
        canonical: names.join("+"),
        vks,
        masks_alt_win,
    })
}

pub fn normalize_spec(spec: &str) -> Option<String> {
    parse_trigger(spec).map(|t| t.canonical)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyEvent {
    Down,
    Up,
    Other,
    Escape,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DictateDecision {
    None,
    Start,
    Finish,
    Cancel,
}

/// Mesin status murni untuk tombol dikte: membedakan tahan-lama vs sentuh singkat (< `MIN_HOLD`),
/// membatalkan segera bila tombol shortcut lain ditekan di tengah tahanan (mis. `Ctrl+C`),
/// atau bila `Esc` ditekan.
#[derive(Debug, Default)]
pub struct DictateLogic {
    active_since: Option<Instant>,
    cancelled_until_release: bool,
}

impl DictateLogic {
    pub fn on_event(&mut self, ev: KeyEvent, now: Instant) -> DictateDecision {
        match ev {
            KeyEvent::Down => {
                if self.active_since.is_none() && !self.cancelled_until_release {
                    self.active_since = Some(now);
                    DictateDecision::Start
                } else {
                    DictateDecision::None
                }
            }
            KeyEvent::Other => {
                self.cancelled_until_release = true;
                if self.active_since.take().is_some() {
                    DictateDecision::Cancel
                } else {
                    DictateDecision::None
                }
            }
            KeyEvent::Escape => {
                self.cancelled_until_release = true;
                if self.active_since.take().is_some() {
                    DictateDecision::Cancel
                } else {
                    DictateDecision::None
                }
            }
            KeyEvent::Up => {
                let was_cancelled = std::mem::take(&mut self.cancelled_until_release);
                let Some(since) = self.active_since.take() else {
                    let _ = was_cancelled;
                    return DictateDecision::None;
                };
                if was_cancelled || now.duration_since(since) < MIN_HOLD {
                    DictateDecision::Cancel
                } else {
                    DictateDecision::Finish
                }
            }
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, DispatchMessageW, GetMessageW, PostThreadMessageW, SetWindowsHookExW,
        TranslateMessage, UnhookWindowsHookEx, KBDLLHOOKSTRUCT, MSG, WH_KEYBOARD_LL, WM_KEYDOWN,
        WM_KEYUP, WM_QUIT, WM_SYSKEYDOWN, WM_SYSKEYUP,
    };

    const LLKHF_INJECTED: u32 = 0x10;
    const VK_CAPITAL: u32 = 0x14;
    const VK_ESCAPE: u32 = 0x1B;
    const VK_LCONTROL: u32 = 0xA2;
    const VK_RMENU: u32 = 0xA5;
    /// Tombol netral tak terpakai agar pelepasan Alt / Win tidak membuka menu/Start Windows.
    const VK_MASK: u16 = 0xE8;

    struct WatchState {
        trigger: Trigger,
        down: Vec<bool>,
        was_combo_down: bool,
        masks: bool,
        logic: DictateLogic,
        app: AppHandle,
    }

    static HOOK_THREAD_ID: AtomicU32 = AtomicU32::new(0);
    static CAPS_WATCH: AtomicBool = AtomicBool::new(false);
    static CAPS_DOWN: AtomicBool = AtomicBool::new(false);
    static STATE: Mutex<Option<WatchState>> = Mutex::new(None);

    fn is_modifier_vk(vk: u32) -> bool {
        matches!(vk, 0x10 | 0x11 | 0x12 | 0x14 | 0x5B | 0x5C | 0xA0..=0xA5)
    }

    fn unmask_alt_win() {
        let key = |flags: u32| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: VK_MASK,
                    wScan: 0,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        let inputs = [key(0), key(KEYEVENTF_KEYUP)];
        // SAFETY: slice event keyboard statis berukuran 2.
        unsafe {
            SendInput(
                inputs.len() as u32,
                inputs.as_ptr(),
                std::mem::size_of::<INPUT>() as i32,
            );
        }
    }

    fn dispatch(app: &AppHandle, decision: DictateDecision, masks_alt_win: bool) {
        match decision {
            DictateDecision::None => {}
            DictateDecision::Start => {
                if !app.state::<SettingsStore>().get().jarvis_enabled
                    || app.state::<Assistant>().is_muted()
                {
                    return;
                }
                if masks_alt_win {
                    unmask_alt_win();
                }
                let ok = app.state::<Ear>().start_dictation();
                if ok {
                    assistant::dictating(app, "Mendikte…");
                    if app.state::<SettingsStore>().get().chime_enabled {
                        voice::chime(app);
                    }
                }
            }
            DictateDecision::Finish => {
                if masks_alt_win {
                    unmask_alt_win();
                }
                app.state::<Ear>().finish_dictation();
            }
            DictateDecision::Cancel => {
                app.state::<Ear>().cancel_dictation();
                assistant::cancel_if_dictating(app);
            }
        }
    }

    fn handle_key(vk: u32, down: bool, up: bool) {
        let action = {
            let mut guard = STATE.lock().unwrap_or_else(|e| e.into_inner());
            let Some(st) = guard.as_mut() else {
                return;
            };
            let pos = st.trigger.vks.iter().position(|&k| k == vk);
            let event = if let Some(idx) = pos {
                if down {
                    st.down[idx] = true;
                } else if up {
                    st.down[idx] = false;
                }
                let all_down = st.down.iter().all(|&d| d);
                if all_down && !st.was_combo_down {
                    st.was_combo_down = true;
                    Some(KeyEvent::Down)
                } else if !all_down && st.was_combo_down {
                    st.was_combo_down = false;
                    Some(KeyEvent::Up)
                } else {
                    None
                }
            } else if st.was_combo_down && down {
                // Layout Eropa/AltGr sering menyisipkan LCtrl sintetis sebelum RAlt.
                let altgr_prefix = vk == VK_LCONTROL && st.trigger.vks == [VK_RMENU];
                if altgr_prefix {
                    None
                } else if vk == VK_ESCAPE {
                    Some(KeyEvent::Escape)
                } else if !is_modifier_vk(vk) {
                    Some(KeyEvent::Other)
                } else {
                    None
                }
            } else {
                None
            };
            let Some(ev) = event else {
                return;
            };
            let decision = st.logic.on_event(ev, Instant::now());
            (decision, st.app.clone(), st.masks)
        };
        dispatch(&action.1, action.0, action.2);
    }

    unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        if code >= 0 && lparam != 0 {
            let info = &*(lparam as *const KBDLLHOOKSTRUCT);
            if (info.flags & LLKHF_INJECTED) == 0 {
                let wp = wparam as u32;
                let down = wp == WM_KEYDOWN || wp == WM_SYSKEYDOWN;
                let up = wp == WM_KEYUP || wp == WM_SYSKEYUP;
                if down || up {
                    if info.vkCode == VK_CAPITAL && CAPS_WATCH.load(Ordering::Relaxed) {
                        if down && !CAPS_DOWN.swap(true, Ordering::Relaxed) {
                            crate::hud::on_capslock_key();
                        } else if up {
                            CAPS_DOWN.store(false, Ordering::Relaxed);
                        }
                    }
                    handle_key(info.vkCode, down, up);
                }
            }
        }
        CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
    }

    fn ensure_hook_thread() {
        if HOOK_THREAD_ID.load(Ordering::SeqCst) != 0 {
            return;
        }
        let _ = std::thread::Builder::new()
            .name("jarvis-dictate-hook".into())
            .spawn(|| unsafe {
                let tid = GetCurrentThreadId();
                HOOK_THREAD_ID.store(tid, Ordering::SeqCst);
                let hmod = GetModuleHandleW(std::ptr::null());
                let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), hmod, 0);
                if hook.is_null() {
                    HOOK_THREAD_ID.store(0, Ordering::SeqCst);
                    log::warn!("dikte cepat: gagal memasang WH_KEYBOARD_LL");
                    return;
                }
                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                let _ = UnhookWindowsHookEx(hook);
                HOOK_THREAD_ID.store(0, Ordering::SeqCst);
            });
    }

    fn stop_hook_thread() {
        let tid = HOOK_THREAD_ID.load(Ordering::SeqCst);
        if tid != 0 {
            // SAFETY: kirim WM_QUIT untuk keluar dari GetMessageW loop dan lepas hook.
            unsafe {
                let _ = PostThreadMessageW(tid, WM_QUIT, 0, 0);
            }
        }
    }

    fn sync_hook_thread() {
        let need_dictate = STATE.lock().unwrap_or_else(|e| e.into_inner()).is_some();
        let need = need_dictate || CAPS_WATCH.load(Ordering::Relaxed);
        if need {
            ensure_hook_thread();
        } else {
            stop_hook_thread();
        }
    }

    pub fn set_capslock_watch(enabled: bool) {
        CAPS_WATCH.store(enabled, Ordering::Relaxed);
        if !enabled {
            CAPS_DOWN.store(false, Ordering::Relaxed);
        }
        sync_hook_thread();
    }

    pub fn configure(app: &AppHandle, enabled: bool, spec: &str) {
        if !enabled {
            *STATE.lock().unwrap_or_else(|e| e.into_inner()) = None;
            sync_hook_thread();
            dispatch(app, DictateDecision::Cancel, false);
            return;
        }
        let Some(trigger) = parse_trigger(spec) else {
            log::warn!("dikte cepat: pemicu “{spec}” tidak dikenal");
            return;
        };
        let n = trigger.vks.len();
        let masks = trigger.masks_alt_win;
        *STATE.lock().unwrap_or_else(|e| e.into_inner()) = Some(WatchState {
            trigger,
            down: vec![false; n],
            was_combo_down: false,
            masks,
            logic: DictateLogic::default(),
            app: app.clone(),
        });
        sync_hook_thread();
    }
}

#[cfg(not(windows))]
mod imp {
    use super::*;
    pub fn configure(_app: &AppHandle, _enabled: bool, _spec: &str) {}
    pub fn set_capslock_watch(_enabled: bool) {}
}

pub fn start(app: &AppHandle, enabled: bool, spec: &str) {
    imp::configure(app, enabled, spec);
}

pub fn configure(app: &AppHandle, enabled: bool, spec: &str) {
    imp::configure(app, enabled, spec);
}

pub fn set_capslock_watch(enabled: bool) {
    imp::set_capslock_watch(enabled);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_supported_triggers_and_normalizes() {
        let rctrl = parse_trigger("controlright").unwrap();
        assert_eq!(rctrl.canonical, "RightCtrl");
        assert_eq!(rctrl.vks, vec![0xA3]);
        assert!(!rctrl.masks_alt_win);

        let cw = parse_trigger("ctrl + win").unwrap();
        assert_eq!(cw.canonical, "Ctrl+Win");
        assert_eq!(cw.vks, vec![0xA2, 0x5B]);
        assert!(cw.masks_alt_win);

        let f8 = parse_trigger("f8").unwrap();
        assert_eq!(f8.canonical, "F8");
        assert_eq!(f8.vks, vec![0x77]);

        assert!(parse_trigger("not_a_key").is_none());
    }

    #[test]
    fn dictate_logic_handles_hold_bump_other_key_and_escape() {
        let mut logic = DictateLogic::default();
        let t0 = Instant::now();

        // Tahan singkat (< MIN_HOLD) → batal, tidak mengirim teks kosong/noise.
        assert_eq!(logic.on_event(KeyEvent::Down, t0), DictateDecision::Start);
        assert_eq!(
            logic.on_event(KeyEvent::Up, t0 + Duration::from_millis(80)),
            DictateDecision::Cancel
        );

        // Tahan normal (>= MIN_HOLD) → selesai.
        assert_eq!(
            logic.on_event(KeyEvent::Down, t0 + Duration::from_secs(1)),
            DictateDecision::Start
        );
        assert_eq!(
            logic.on_event(KeyEvent::Down, t0 + Duration::from_secs(2)),
            DictateDecision::None
        );
        assert_eq!(
            logic.on_event(KeyEvent::Up, t0 + Duration::from_millis(1500)),
            DictateDecision::Finish
        );

        // Menekan tombol lain saat menahan → batal agar pintasan OS tetap mulus.
        assert_eq!(
            logic.on_event(KeyEvent::Down, t0 + Duration::from_secs(3)),
            DictateDecision::Start
        );
        assert_eq!(
            logic.on_event(KeyEvent::Other, t0 + Duration::from_secs(4)),
            DictateDecision::Cancel
        );
        assert_eq!(
            logic.on_event(KeyEvent::Up, t0 + Duration::from_secs(5)),
            DictateDecision::None
        );

        // Escape saat menahan → batal.
        assert_eq!(
            logic.on_event(KeyEvent::Down, t0 + Duration::from_secs(6)),
            DictateDecision::Start
        );
        assert_eq!(
            logic.on_event(KeyEvent::Escape, t0 + Duration::from_secs(7)),
            DictateDecision::Cancel
        );
    }
}
