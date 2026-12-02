//! HUD Volume & Perangkat Keras ringan (event-driven) untuk Dynamic Island.
//!
//! Menggunakan Core Audio `IAudioEndpointVolumeCallback`, `IMMNotificationClient`, serta sinyal
//! perubahan Caps Lock dari hook keyboard sehingga penggunaan CPU mendekati 0% saat diam.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

static ENABLED: AtomicBool = AtomicBool::new(true);
static HARDWARE_ENABLED: AtomicBool = AtomicBool::new(true);
static SUPPRESS_EPOCH: OnceLock<Instant> = OnceLock::new();
static SUPPRESS_UNTIL_MS: AtomicU64 = AtomicU64::new(0);

fn suppress_epoch() -> Instant {
    *SUPPRESS_EPOCH.get_or_init(Instant::now)
}

/// Tahan sebentar HUD volume eksternal saat scroll volume langsung terjadi di mode media pulau.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn suppress_volume_hud(dur: Duration) {
    let until_ms = (Instant::now() + dur)
        .saturating_duration_since(suppress_epoch())
        .as_millis() as u64;
    SUPPRESS_UNTIL_MS.store(until_ms, Ordering::Relaxed);
}

#[cfg(windows)]
fn volume_hud_suppressed() -> bool {
    let now_ms = Instant::now()
        .saturating_duration_since(suppress_epoch())
        .as_millis() as u64;
    now_ms < SUPPRESS_UNTIL_MS.load(Ordering::Relaxed)
}

pub fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
    if !enabled {
        crate::overlay::clear_volume_hud();
    }
}

pub fn set_hardware_enabled(enabled: bool) {
    HARDWARE_ENABLED.store(enabled, Ordering::Relaxed);
    crate::dictate::set_capslock_watch(enabled);
}

pub fn on_capslock_key() {
    #[cfg(windows)]
    imp::signal_capslock();
}

pub fn start(volume_enabled: bool, hardware_enabled: bool) {
    ENABLED.store(volume_enabled, Ordering::Relaxed);
    HARDWARE_ENABLED.store(hardware_enabled, Ordering::Relaxed);
    crate::dictate::set_capslock_watch(hardware_enabled);
    #[cfg(windows)]
    imp::start();
}

#[cfg(windows)]
mod imp {
    use std::sync::atomic::Ordering;
    use std::sync::{mpsc, OnceLock};
    use std::time::{Duration, Instant};

    use windows::core::{implement, Result, PCWSTR};
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::Media::Audio::Endpoints::{
        IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
    };
    use windows::Win32::Media::Audio::{
        eConsole, eRender, EDataFlow, ERole, IMMDeviceEnumerator, IMMNotificationClient,
        IMMNotificationClient_Impl, MMDeviceEnumerator, AUDIO_VOLUME_NOTIFICATION_DATA,
        DEVICE_STATE, DEVICE_STATE_ACTIVE,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_MULTITHREADED, STGM_READ,
    };

    use super::{ENABLED, HARDWARE_ENABLED};

    static CAPS_TX: OnceLock<mpsc::Sender<()>> = OnceLock::new();

    pub fn signal_capslock() {
        if let Some(tx) = CAPS_TX.get() {
            let _ = tx.send(());
        }
    }

    #[implement(IAudioEndpointVolumeCallback)]
    struct VolumeCallback;

    impl IAudioEndpointVolumeCallback_Impl for VolumeCallback_Impl {
        fn OnNotify(&self, pnotify: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
            if !ENABLED.load(Ordering::Relaxed)
                || super::volume_hud_suppressed()
                || pnotify.is_null()
            {
                return Ok(());
            }
            // SAFETY: pointer valid selama panggilan callback Core Audio.
            let data = unsafe { &*pnotify };
            let percent = (data.fMasterVolume * 100.0).round().clamp(0.0, 100.0) as u8;
            let muted = data.bMuted.as_bool();
            crate::overlay::show_volume_hud(percent, muted);
            Ok(())
        }
    }

    #[derive(Clone)]
    enum DevSignal {
        Rebind,
        DefaultChanged(String),
    }

    #[implement(IMMNotificationClient)]
    struct DeviceCallback(mpsc::Sender<DevSignal>);

    impl IMMNotificationClient_Impl for DeviceCallback_Impl {
        fn OnDeviceStateChanged(&self, id: &PCWSTR, state: DEVICE_STATE) -> Result<()> {
            if state == DEVICE_STATE_ACTIVE {
                // SAFETY: pointer valid selama callback COM berlangsung.
                if let Ok(s) = unsafe { id.to_string() } {
                    let _ = self.0.send(DevSignal::DefaultChanged(s));
                    return Ok(());
                }
            }
            let _ = self.0.send(DevSignal::Rebind);
            Ok(())
        }

        fn OnDeviceAdded(&self, _id: &PCWSTR) -> Result<()> {
            let _ = self.0.send(DevSignal::Rebind);
            Ok(())
        }

        fn OnDeviceRemoved(&self, _id: &PCWSTR) -> Result<()> {
            let _ = self.0.send(DevSignal::Rebind);
            Ok(())
        }

        fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, id: &PCWSTR) -> Result<()> {
            if flow == eRender && role == eConsole {
                // SAFETY: pointer valid selama callback COM berlangsung.
                if let Ok(s) = unsafe { id.to_string() } {
                    let _ = self.0.send(DevSignal::DefaultChanged(s));
                } else {
                    let _ = self.0.send(DevSignal::Rebind);
                }
            }
            Ok(())
        }

        fn OnPropertyValueChanged(&self, _id: &PCWSTR, _key: &PROPERTYKEY) -> Result<()> {
            Ok(())
        }
    }

    pub fn start() {
        let (ctx, crx) = mpsc::channel::<()>();
        let _ = CAPS_TX.set(ctx);
        let _ = std::thread::Builder::new()
            .name("jarvis-caps-hud".into())
            .spawn(move || {
                while crx.recv().is_ok() {
                    while crx.try_recv().is_ok() {}
                    // Tunggu Windows memperbarui status toggle VK_CAPITAL sebelum dibaca.
                    std::thread::sleep(Duration::from_millis(20));
                    if !HARDWARE_ENABLED.load(Ordering::Relaxed) {
                        continue;
                    }
                    // SAFETY: pembacaan bit toggle keyboard non-blokir.
                    let on = unsafe {
                        (windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x14) & 1)
                            != 0
                    };
                    crate::overlay::show_capslock_hud(on);
                }
            });

        let _ = std::thread::Builder::new()
            .name("jarvis-volume-hud".into())
            .spawn(|| {
                if let Err(e) = run() {
                    log::warn!("hud volume: gagal memantau audio Windows: {e}");
                }
            });
    }

    fn run() -> Result<()> {
        // SAFETY: inisialisasi COM multithreaded khusus thread pemantau volume ini.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let res = listen();
            CoUninitialize();
            res
        }
    }

    unsafe fn bind_default(
        enumerator: &IMMDeviceEnumerator,
    ) -> Result<(IAudioEndpointVolume, IAudioEndpointVolumeCallback, String)> {
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let id = device
            .GetId()
            .ok()
            .and_then(|pw| {
                let s = pw.to_string().ok();
                CoTaskMemFree(Some(pw.0.cast()));
                s
            })
            .unwrap_or_default();
        let endpoint: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
        let callback: IAudioEndpointVolumeCallback = VolumeCallback.into();
        endpoint.RegisterControlChangeNotify(&callback)?;
        Ok((endpoint, callback, id))
    }

    unsafe fn notify_bluetooth_if_new(
        enumerator: &IMMDeviceEnumerator,
        dev_id: &str,
        last_bt: &mut Option<(String, Instant)>,
    ) {
        if !HARDWARE_ENABLED.load(Ordering::Relaxed) || dev_id.is_empty() {
            return;
        }
        if let Some((prev, at)) = last_bt {
            if prev == dev_id && at.elapsed() < Duration::from_secs(6) {
                return;
            }
        }
        let wide: Vec<u16> = dev_id.encode_utf16().chain(Some(0)).collect();
        let Ok(dev) = enumerator.GetDevice(PCWSTR(wide.as_ptr())) else {
            return;
        };
        let Ok(store) = dev.OpenPropertyStore(STGM_READ) else {
            return;
        };
        let Some(name) = crate::audio_out::read_device_name(&store) else {
            return;
        };
        if !crate::audio_out::is_bluetooth_name_or_id(dev_id)
            && !crate::audio_out::is_bluetooth_name_or_id(&name)
        {
            return;
        }
        *last_bt = Some((dev_id.to_string(), Instant::now()));
        crate::overlay::show_bluetooth_hud(name, None);
    }

    unsafe fn listen() -> Result<()> {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let (tx, rx) = mpsc::channel::<DevSignal>();
        let notif_cb: IMMNotificationClient = DeviceCallback(tx).into();
        enumerator.RegisterEndpointNotificationCallback(&notif_cb)?;

        let started_at = Instant::now();
        let mut last_bt: Option<(String, Instant)> = None;
        let mut bound: Option<(IAudioEndpointVolume, IAudioEndpointVolumeCallback, String)> = None;
        loop {
            if let Some((old_ep, old_cb, _)) = bound.take() {
                let _ = old_ep.UnregisterControlChangeNotify(&old_cb);
            }
            match bind_default(&enumerator) {
                Ok(triple) => bound = Some(triple),
                Err(e) => log::debug!("hud volume: belum ada perangkat audio default ({e})"),
            }
            let first = if bound.is_some() {
                rx.recv().ok()
            } else {
                match rx.recv_timeout(Duration::from_secs(15)) {
                    Ok(sig) => Some(sig),
                    Err(mpsc::RecvTimeoutError::Timeout) => Some(DevSignal::Rebind),
                    Err(mpsc::RecvTimeoutError::Disconnected) => None,
                }
            };
            let Some(mut latest) = first else {
                break;
            };
            while let Ok(more) = rx.try_recv() {
                if matches!(more, DevSignal::DefaultChanged(_)) {
                    latest = more;
                }
            }
            if started_at.elapsed() >= Duration::from_secs(3) {
                if let DevSignal::DefaultChanged(dev_id) = latest {
                    notify_bluetooth_if_new(&enumerator, &dev_id, &mut last_bt);
                }
            }
        }
        if let Some((old_ep, old_cb, _)) = bound.take() {
            let _ = old_ep.UnregisterControlChangeNotify(&old_cb);
        }
        let _ = enumerator.UnregisterEndpointNotificationCallback(&notif_cb);
        Ok(())
    }
}
