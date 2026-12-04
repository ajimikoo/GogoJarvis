//! Kontrol audio Windows: daftar/ganti perangkat output default, atur volume master,
//! dan baca level baterai Bluetooth bila tersedia.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

#[cfg(windows)]
mod imp {
    use super::AudioDevice;
    use windows::core::{interface, Interface, GUID, HRESULT, PCWSTR};
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::{
        eCapture, eCommunications, eConsole, eMultimedia, eRender, ERole, IMMDeviceEnumerator,
        IMMEndpoint, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
    };
    use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_MULTITHREADED, STGM_READ,
    };
    use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;

    /// PKEY_Device_FriendlyName: {a45c254e-df1c-4efd-8020-67d146a850e0}, 14
    const PKEY_DEVICE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
        pid: 14,
    };
    /// DEVPKEY_DeviceInterface_FriendlyName / enumerator: {b3f8fa53-0004-438e-9003-51a46e139bfc}, 6
    const PKEY_INTERFACE_FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xb3f8fa53_0004_438e_9003_51a46e139bfc),
        pid: 6,
    };

    const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

    #[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
    unsafe trait IPolicyConfig: windows::core::IUnknown {
        unsafe fn get_mix_format(&self, id: PCWSTR, out: *mut *mut core::ffi::c_void) -> HRESULT;
        unsafe fn get_device_format(
            &self,
            id: PCWSTR,
            def: i32,
            out: *mut *mut core::ffi::c_void,
        ) -> HRESULT;
        unsafe fn reset_device_format(&self, id: PCWSTR) -> HRESULT;
        unsafe fn set_device_format(
            &self,
            id: PCWSTR,
            fmt: *const core::ffi::c_void,
            mix: *const core::ffi::c_void,
        ) -> HRESULT;
        unsafe fn get_processing_period(
            &self,
            id: PCWSTR,
            def: i32,
            pm1: *mut i64,
            pm2: *mut i64,
        ) -> HRESULT;
        unsafe fn set_processing_period(&self, id: PCWSTR, pm: *const i64) -> HRESULT;
        unsafe fn get_share_mode(&self, id: PCWSTR, mode: *mut core::ffi::c_void) -> HRESULT;
        unsafe fn set_share_mode(&self, id: PCWSTR, mode: *const core::ffi::c_void) -> HRESULT;
        unsafe fn get_property_value(
            &self,
            id: PCWSTR,
            store: i32,
            key: *const PROPERTYKEY,
            val: *mut core::ffi::c_void,
        ) -> HRESULT;
        unsafe fn set_property_value(
            &self,
            id: PCWSTR,
            store: i32,
            key: *const PROPERTYKEY,
            val: *const core::ffi::c_void,
        ) -> HRESULT;
        unsafe fn set_default_endpoint(&self, id: PCWSTR, role: ERole) -> HRESULT;
        unsafe fn set_endpoint_visibility(&self, id: PCWSTR, visible: i32) -> HRESULT;
    }

    fn with_com<T>(f: impl FnOnce() -> Option<T>) -> Option<T> {
        // SAFETY: inisialisasi COM per panggilan latar lalu bersihkan bila perlu.
        let need_uninit = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
        let res = f();
        if need_uninit {
            // SAFETY: berpasangan dengan CoInitializeEx yang berhasil di atas.
            unsafe { CoUninitialize() };
        }
        res
    }

    pub fn read_device_name(store: &IPropertyStore) -> Option<String> {
        read_prop_string(store, &PKEY_DEVICE_FRIENDLY_NAME)
            .or_else(|| read_prop_string(store, &PKEY_INTERFACE_FRIENDLY_NAME))
    }

    fn read_prop_string(store: &IPropertyStore, key: &PROPERTYKEY) -> Option<String> {
        // SAFETY: membaca PROPVARIANT dari property store COM lalu membersihkannya.
        unsafe {
            let mut pv = store.GetValue(key).ok()?;
            let s = pv.to_string();
            let _ = PropVariantClear(&mut pv);
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        }
    }

    pub fn mute_capture(record: impl FnOnce(&str) -> bool) -> Option<bool> {
        with_com(|| unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let device = enumerator
                .GetDefaultAudioEndpoint(eCapture, eCommunications)
                .or_else(|_| enumerator.GetDefaultAudioEndpoint(eCapture, eConsole))
                .ok()?;
            let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).ok()?;
            if volume.GetMute().ok()?.as_bool() {
                return Some(false);
            }
            let raw = device.GetId().ok()?;
            let id = raw.to_string().ok();
            CoTaskMemFree(Some(raw.0.cast()));
            if !record(&id?) {
                return None;
            }
            volume.SetMute(true, std::ptr::null()).ok()?;
            Some(true)
        })
    }

    pub fn restore_capture(id: &str) -> Option<()> {
        with_com(|| unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let wide: Vec<_> = id.encode_utf16().chain(Some(0)).collect();
            let device = match enumerator.GetDevice(PCWSTR(wide.as_ptr())) {
                Ok(device) => device,
                Err(err) if err.code() == HRESULT(0x80070490_u32 as i32) => return Some(()),
                Err(_) => return None,
            };
            if device.cast::<IMMEndpoint>().ok()?.GetDataFlow().ok()? != eCapture {
                return None;
            }
            let volume: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None).ok()?;
            volume.SetMute(false, std::ptr::null()).ok()
        })
    }

    pub fn list_render_devices() -> Vec<AudioDevice> {
        with_com(|| unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let def_id = enumerator
                .GetDefaultAudioEndpoint(eRender, eConsole)
                .ok()
                .and_then(|d| {
                    let pw = d.GetId().ok()?;
                    let s = pw.to_string().ok();
                    CoTaskMemFree(Some(pw.0.cast()));
                    s
                });
            let coll = enumerator
                .EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)
                .ok()?;
            let count = coll.GetCount().ok()?;
            let mut out = Vec::new();
            for i in 0..count {
                let Ok(dev) = coll.Item(i) else { continue };
                let Ok(pw) = dev.GetId() else { continue };
                let id = pw.to_string().unwrap_or_default();
                CoTaskMemFree(Some(pw.0.cast()));
                if id.is_empty() {
                    continue;
                }
                let name = dev
                    .OpenPropertyStore(STGM_READ)
                    .ok()
                    .and_then(|st| read_device_name(&st))
                    .unwrap_or_else(|| "Speaker".to_string());
                let is_default = def_id.as_deref() == Some(id.as_str());
                out.push(AudioDevice {
                    id,
                    name,
                    is_default,
                });
            }
            Some(out)
        })
        .unwrap_or_default()
    }

    pub fn set_default_endpoint(device_id: &str) -> bool {
        let wide: Vec<u16> = device_id.encode_utf16().chain(Some(0)).collect();
        with_com(|| unsafe {
            let policy: IPolicyConfig =
                CoCreateInstance(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL).ok()?;
            let pc = PCWSTR(wide.as_ptr());
            let ok1 = policy.set_default_endpoint(pc, eConsole).is_ok();
            let ok2 = policy.set_default_endpoint(pc, eMultimedia).is_ok();
            let _ = policy.set_default_endpoint(pc, eCommunications);
            Some(ok1 || ok2)
        })
        .unwrap_or(false)
    }

    /// Geser volume master Windows secara relatif (mis. +4.0 atau -4.0 persen).
    pub fn adjust_master_volume(delta_pct: f32) -> Option<(u8, bool)> {
        with_com(|| unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
            let dev = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
            let ep: IAudioEndpointVolume = dev.Activate(CLSCTX_ALL, None).ok()?;
            let cur = ep.GetMasterVolumeLevelScalar().ok()?;
            let next = (cur + delta_pct / 100.0).clamp(0.0, 1.0);
            if ep.GetMute().ok().is_some_and(|m| m.as_bool()) && delta_pct > 0.0 {
                let _ = ep.SetMute(false, std::ptr::null());
            }
            ep.SetMasterVolumeLevelScalar(next, std::ptr::null()).ok()?;
            let muted = ep.GetMute().ok().is_some_and(|m| m.as_bool()) || next <= 0.005;
            Some(((next * 100.0).round() as u8, muted))
        })
    }

    pub fn is_bluetooth_device_id(id: &str) -> bool {
        let upper = id.to_ascii_uppercase();
        upper.contains("BTHENUM") || upper.contains("BTHHFENUM") || upper.contains("BLUETOOTH")
    }
}

#[cfg(not(windows))]
mod imp {
    use super::AudioDevice;
    pub fn list_render_devices() -> Vec<AudioDevice> {
        Vec::new()
    }
    pub fn set_default_endpoint(_device_id: &str) -> bool {
        false
    }
    pub fn adjust_master_volume(_delta_pct: f32) -> Option<(u8, bool)> {
        None
    }
    pub fn is_bluetooth_device_id(_id: &str) -> bool {
        false
    }
}

#[cfg(windows)]
pub use imp::{mute_capture, restore_capture};

pub fn list_render_devices() -> Vec<AudioDevice> {
    imp::list_render_devices()
}

#[cfg(windows)]
pub(crate) fn read_device_name(
    store: &windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore,
) -> Option<String> {
    imp::read_device_name(store)
}

pub fn set_default_device(device_id: &str) -> bool {
    imp::set_default_endpoint(device_id)
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn cycle_output() -> Option<String> {
    let devs = list_render_devices();
    if devs.len() < 2 {
        return None;
    }
    let cur = devs.iter().position(|d| d.is_default).unwrap_or(0);
    let next = &devs[(cur + 1) % devs.len()];
    if set_default_device(&next.id) {
        Some(next.name.clone())
    } else {
        None
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn adjust_master_volume(delta_pct: f32) -> Option<(u8, bool)> {
    imp::adjust_master_volume(delta_pct)
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn is_bluetooth_name_or_id(id_or_name: &str) -> bool {
    let low = id_or_name.to_ascii_lowercase();
    imp::is_bluetooth_device_id(id_or_name)
        || low.contains("bluetooth")
        || low.contains("tws")
        || low.contains("airpods")
        || low.contains("buds")
        || low.contains("headset")
        || low.contains("earbuds")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_bluetooth_endpoints() {
        assert!(is_bluetooth_name_or_id(
            "Headphones (WF-1000XM5 Stereo Bluetooth)"
        ));
        assert!(is_bluetooth_name_or_id("{0.0.0.00000000}.{abc}-BTHENUM"));
        assert!(!is_bluetooth_name_or_id(
            "Speakers (Realtek High Definition Audio)"
        ));
    }
}
