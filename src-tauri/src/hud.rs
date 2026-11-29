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

    use windows::core::{implement, Result};
    use windows::Win32::Media::Audio::Endpoints::{
        IAudioEndpointVolume, IAudioEndpointVolumeCallback, IAudioEndpointVolumeCallback_Impl,
        AUDIO_VOLUME_NOTIFICATION_DATA,
    };
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator,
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

    unsafe fn listen() -> Result<()> {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let endpoint: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
        let callback: IAudioEndpointVolumeCallback = VolumeCallback.into();
        endpoint.RegisterControlChangeNotify(&callback)?;
        // Tahan endpoint & callback agar event volume tetap aktif; thread tidur total (0% CPU).
        loop {
            std::thread::park();
        }
    }
}
