//! HUD Volume ringan (event-driven) untuk Dynamic Island.
//!
//! Menggunakan Windows Core Audio `IAudioEndpointVolumeCallback` sehingga 0% CPU saat diam,
//! tanpa polling dan tanpa keyboard hook global.

use std::sync::atomic::{AtomicBool, Ordering};

static ENABLED: AtomicBool = AtomicBool::new(true);

pub fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
    if !enabled {
        crate::overlay::clear_volume_hud();
    }
}

pub fn start(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
    #[cfg(windows)]
    imp::start();
}

#[cfg(windows)]
mod imp {
    use std::sync::atomic::Ordering;
    use std::sync::mpsc;
    use std::time::Duration;

    use windows::core::{implement, Result, PCWSTR};
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::Media::Audio::Endpoints::{
        IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
    };
    use windows::Win32::Media::Audio::{
        eConsole, eRender, EDataFlow, ERole, IMMDeviceEnumerator, IMMNotificationClient,
        IMMNotificationClient_Impl, MMDeviceEnumerator, AUDIO_VOLUME_NOTIFICATION_DATA,
        DEVICE_STATE,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED,
    };

    use super::ENABLED;

    #[implement(IAudioEndpointVolumeCallback)]
    struct VolumeCallback;

    impl IAudioEndpointVolumeCallback_Impl for VolumeCallback_Impl {
        fn OnNotify(&self, pnotify: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
            if !ENABLED.load(Ordering::Relaxed) || pnotify.is_null() {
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

    #[implement(IMMNotificationClient)]
    struct DeviceCallback(mpsc::Sender<()>);

    impl IMMNotificationClient_Impl for DeviceCallback_Impl {
        fn OnDeviceStateChanged(&self, _id: &PCWSTR, _state: DEVICE_STATE) -> Result<()> {
            let _ = self.0.send(());
            Ok(())
        }

        fn OnDeviceAdded(&self, _id: &PCWSTR) -> Result<()> {
            let _ = self.0.send(());
            Ok(())
        }

        fn OnDeviceRemoved(&self, _id: &PCWSTR) -> Result<()> {
            let _ = self.0.send(());
            Ok(())
        }

        fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _p: &PCWSTR) -> Result<()> {
            if flow == eRender && role == eConsole {
                let _ = self.0.send(());
            }
            Ok(())
        }

        fn OnPropertyValueChanged(&self, _id: &PCWSTR, _key: &PROPERTYKEY) -> Result<()> {
            Ok(())
        }
    }

    pub fn start() {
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
    ) -> Result<(IAudioEndpointVolume, IAudioEndpointVolumeCallback)> {
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let endpoint: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
        let callback: IAudioEndpointVolumeCallback = VolumeCallback.into();
        endpoint.RegisterControlChangeNotify(&callback)?;
        Ok((endpoint, callback))
    }

    unsafe fn listen() -> Result<()> {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let (tx, rx) = mpsc::channel::<()>();
        let notif_cb: IMMNotificationClient = DeviceCallback(tx).into();
        enumerator.RegisterEndpointNotificationCallback(&notif_cb)?;

        let mut bound: Option<(IAudioEndpointVolume, IAudioEndpointVolumeCallback)> = None;
        loop {
            if let Some((old_ep, old_cb)) = bound.take() {
                let _ = old_ep.UnregisterControlChangeNotify(&old_cb);
            }
            match bind_default(&enumerator) {
                Ok(pair) => bound = Some(pair),
                Err(e) => log::debug!("hud volume: belum ada perangkat audio default ({e})"),
            }
            // Tidur total (0% CPU) saat sudah terikat; bangun hanya ketika perangkat audio berubah.
            // Bila belum ada perangkat saat startup, coba ulang tiap 15 detik atau saat perangkat masuk.
            let keep_going = if bound.is_some() {
                rx.recv().is_ok()
            } else {
                match rx.recv_timeout(Duration::from_secs(15)) {
                    Ok(()) | Err(mpsc::RecvTimeoutError::Timeout) => true,
                    Err(mpsc::RecvTimeoutError::Disconnected) => false,
                }
            };
            if !keep_going {
                break;
            }
            // Gabungkan burst event perubahan perangkat agar tidak rebind berulang kali.
            while rx.try_recv().is_ok() {}
        }
        if let Some((old_ep, old_cb)) = bound.take() {
            let _ = old_ep.UnregisterControlChangeNotify(&old_cb);
        }
        let _ = enumerator.UnregisterEndpointNotificationCallback(&notif_cb);
        Ok(())
    }
}
