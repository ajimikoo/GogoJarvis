//! Telemetri Hardware Monitor ringan (CPU, RAM, GPU, Network, Wi-Fi SSID).
//!
//! Tidak menjalankan thread atau polling di latar belakang: pembacaan hanya
//! dipanggil saat halaman Hardware Monitor Smart Stack sedang terbuka di layar.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

#[derive(Debug, Clone, PartialEq)]
pub struct HwSnapshot {
    pub cpu_pct: u8,
    pub ram_pct: u8,
    pub ram_used_gb: f32,
    pub ram_total_gb: f32,
    pub gpu_pct: Option<u8>,
    pub net_down_bps: u64,
    pub net_up_bps: u64,
    pub net_label: String,
}

impl Default for HwSnapshot {
    fn default() -> Self {
        Self {
            cpu_pct: 0,
            ram_pct: 0,
            ram_used_gb: 0.0,
            ram_total_gb: 0.0,
            gpu_pct: None,
            net_down_bps: 0,
            net_up_bps: 0,
            net_label: "Offline".into(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CpuTimes {
    pub idle: u64,
    pub kernel: u64,
    pub user: u64,
}

pub fn cpu_usage_pct(prev: CpuTimes, cur: CpuTimes) -> u8 {
    let idle = cur.idle.saturating_sub(prev.idle);
    let kernel = cur.kernel.saturating_sub(prev.kernel);
    let user = cur.user.saturating_sub(prev.user);
    let total = kernel.saturating_add(user);
    if total == 0 {
        return 0;
    }
    let busy = total.saturating_sub(idle);
    ((busy as f64 / total as f64) * 100.0)
        .round()
        .clamp(0.0, 100.0) as u8
}

pub fn format_rate(bytes_per_sec: u64) -> String {
    let kb = bytes_per_sec as f64 / 1024.0;
    if kb >= 1024.0 {
        format!("{:.1} MB/s", kb / 1024.0)
    } else if kb >= 10.0 || bytes_per_sec == 0 {
        format!("{} KB/s", kb.round() as u64)
    } else {
        format!("{kb:.1} KB/s")
    }
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::mem::{size_of, zeroed};
    use std::ptr;
    use windows_sys::Win32::Foundation::{FILETIME, HANDLE, NO_ERROR};
    use windows_sys::Win32::NetworkManagement::IpHelper::{
        FreeMibTable, GetIfTable2, MIB_IF_ROW2, MIB_IF_TABLE2,
    };
    use windows_sys::Win32::NetworkManagement::Ndis::MediaConnectStateConnected;
    use windows_sys::Win32::NetworkManagement::WiFi::{
        wlan_interface_state_connected, wlan_intf_opcode_current_connection, WlanCloseHandle,
        WlanEnumInterfaces, WlanFreeMemory, WlanOpenHandle, WlanQueryInterface,
        WLAN_CONNECTION_ATTRIBUTES, WLAN_INTERFACE_INFO_LIST,
    };
    use windows_sys::Win32::System::Performance::{
        PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
        PdhOpenQueryW, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE,
    };
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows_sys::Win32::System::Threading::GetSystemTimes;

    fn filetime_u64(ft: FILETIME) -> u64 {
        (u64::from(ft.dwHighDateTime) << 32) | u64::from(ft.dwLowDateTime)
    }

    pub fn read_cpu_times() -> Option<CpuTimes> {
        let mut idle = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: 0,
        };
        let mut kernel = idle;
        let mut user = idle;
        // SAFETY: pointer out FILETIME valid pada stack thread ini.
        let ok = unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) };
        (ok != 0).then(|| CpuTimes {
            idle: filetime_u64(idle),
            kernel: filetime_u64(kernel),
            user: filetime_u64(user),
        })
    }

    pub fn read_ram() -> (u8, f32, f32) {
        let mut mem: MEMORYSTATUSEX = unsafe { zeroed() };
        mem.dwLength = size_of::<MEMORYSTATUSEX>() as u32;
        // SAFETY: `dwLength` diisi sesuai ukuran struct `MEMORYSTATUSEX`.
        if unsafe { GlobalMemoryStatusEx(&mut mem) } == 0 || mem.ullTotalPhys == 0 {
            return (0, 0.0, 0.0);
        }
        let gib = 1024_f64 * 1024.0 * 1024.0;
        let total = mem.ullTotalPhys as f64 / gib;
        let used = mem.ullTotalPhys.saturating_sub(mem.ullAvailPhys) as f64 / gib;
        (mem.dwMemoryLoad.min(100) as u8, used as f32, total as f32)
    }

    pub fn read_network() -> (u64, u64, bool, bool) {
        let mut table_ptr: *mut MIB_IF_TABLE2 = ptr::null_mut();
        // SAFETY: `table_ptr` diisi oleh IP Helper dan dibebaskan dengan `FreeMibTable`.
        if unsafe { GetIfTable2(&mut table_ptr) } != NO_ERROR || table_ptr.is_null() {
            return (0, 0, false, false);
        }
        let (mut rx, mut tx, mut has_eth, mut has_wifi) = (0_u64, 0_u64, false, false);
        // SAFETY: `table_ptr` valid dan `Table` berjumlah `NumEntries`.
        unsafe {
            let count = (*table_ptr).NumEntries as usize;
            let rows_ptr = (*table_ptr).Table.as_ptr() as *const MIB_IF_ROW2;
            let rows = std::slice::from_raw_parts(rows_ptr, count);
            for row in rows {
                if row.MediaConnectState != MediaConnectStateConnected {
                    continue;
                }
                // Abaikan antarmuka loopback (24) dan tunnel (131) agar trafik tidak ganda.
                if row.Type == 24 || row.Type == 131 {
                    continue;
                }
                if row.Type == 6 {
                    has_eth = true;
                } else if row.Type == 71 {
                    has_wifi = true;
                }
                rx = rx.saturating_add(row.InOctets);
                tx = tx.saturating_add(row.OutOctets);
            }
            FreeMibTable(table_ptr.cast());
        }
        (rx, tx, has_eth, has_wifi)
    }

    pub fn read_wifi_status() -> (bool, Option<String>) {
        let mut ver = 0_u32;
        let mut handle: HANDLE = unsafe { zeroed() };
        // SAFETY: membuka client WLAN singkat dan langsung ditutup sebelum return.
        if unsafe { WlanOpenHandle(2, ptr::null(), &mut ver, &mut handle) } != 0 {
            return (false, None);
        }
        let mut list_ptr: *mut WLAN_INTERFACE_INFO_LIST = ptr::null_mut();
        let mut wifi_connected = false;
        let mut found = None;
        // SAFETY: pointer list WLAN dibaca sesuai `dwNumberOfItems` lalu `WlanFreeMemory`.
        unsafe {
            if WlanEnumInterfaces(handle, ptr::null(), &mut list_ptr) == 0 && !list_ptr.is_null() {
                let count = (*list_ptr).dwNumberOfItems as usize;
                let ifaces = std::slice::from_raw_parts((*list_ptr).InterfaceInfo.as_ptr(), count);
                for info in ifaces {
                    if info.isState != wlan_interface_state_connected {
                        continue;
                    }
                    wifi_connected = true;
                    let mut size = 0_u32;
                    let mut pdata: *mut std::ffi::c_void = ptr::null_mut();
                    let rc = WlanQueryInterface(
                        handle,
                        &info.InterfaceGuid,
                        wlan_intf_opcode_current_connection,
                        ptr::null(),
                        &mut size,
                        &mut pdata,
                        ptr::null_mut(),
                    );
                    if rc == 0 && !pdata.is_null() {
                        let attrs = &*(pdata as *const WLAN_CONNECTION_ATTRIBUTES);
                        let ssid = &attrs.wlanAssociationAttributes.dot11Ssid;
                        let len = (ssid.uSSIDLength as usize).min(ssid.ucSSID.len());
                        let name = String::from_utf8_lossy(&ssid.ucSSID[..len])
                            .trim()
                            .to_string();
                        WlanFreeMemory(pdata.cast());
                        if !name.is_empty() {
                            found = Some(name);
                            break;
                        }
                    }
                }
                WlanFreeMemory(list_ptr.cast());
            }
            WlanCloseHandle(handle, ptr::null());
        }
        (wifi_connected, found)
    }

    pub struct GpuQuery {
        query: isize,
        counter: isize,
        primed: bool,
    }

    impl GpuQuery {
        pub fn new() -> Option<Self> {
            let mut query: isize = 0;
            // SAFETY: query PDH lokal dengan counter bahasa Inggris standar Windows.
            if unsafe { PdhOpenQueryW(ptr::null(), 0, &mut query) } != 0 {
                return None;
            }
            let path: Vec<u16> = "\\GPU Engine(*)\\Utilization Percentage\0"
                .encode_utf16()
                .collect();
            let mut counter: isize = 0;
            // SAFETY: `query` valid dan string wide path berakhiran NUL.
            if unsafe { PdhAddEnglishCounterW(query, path.as_ptr(), 0, &mut counter) } != 0 {
                unsafe {
                    PdhCloseQuery(query);
                }
                return None;
            }
            unsafe {
                PdhCollectQueryData(query);
            }
            Some(Self {
                query,
                counter,
                primed: true,
            })
        }

        pub fn sample(&mut self) -> Option<u8> {
            // SAFETY: query dan counter PDH aktif sepanjang hidup `GpuQuery`.
            unsafe {
                if PdhCollectQueryData(self.query) != 0 {
                    return None;
                }
                if !self.primed {
                    self.primed = true;
                    return None;
                }
                let mut buf_size = 0_u32;
                let mut count = 0_u32;
                let _ = PdhGetFormattedCounterArrayW(
                    self.counter,
                    PDH_FMT_DOUBLE,
                    &mut buf_size,
                    &mut count,
                    ptr::null_mut(),
                );
                if buf_size == 0 || count == 0 {
                    return Some(0);
                }
                let mut buf = vec![0_u8; buf_size as usize];
                let items_ptr = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
                let rc = PdhGetFormattedCounterArrayW(
                    self.counter,
                    PDH_FMT_DOUBLE,
                    &mut buf_size,
                    &mut count,
                    items_ptr,
                );
                if rc != 0 {
                    return None;
                }
                let items = std::slice::from_raw_parts(items_ptr, count as usize);
                let mut sum = 0.0_f64;
                for item in items {
                    if item.FmtValue.CStatus == 0 {
                        let v = item.FmtValue.Anonymous.doubleValue;
                        if v.is_finite() && v > 0.0 {
                            sum += v;
                        }
                    }
                }
                Some(sum.round().clamp(0.0, 100.0) as u8)
            }
        }
    }

    impl Drop for GpuQuery {
        fn drop(&mut self) {
            // SAFETY: menutup query PDH saat halaman Hardware Monitor ditutup.
            unsafe {
                PdhCloseQuery(self.query);
            }
        }
    }
}

pub struct HwSampler {
    last_cpu: Option<CpuTimes>,
    last_net: Option<(Instant, u64, u64)>,
    #[cfg(windows)]
    gpu: Option<imp::GpuQuery>,
}

impl Default for HwSampler {
    fn default() -> Self {
        Self::new()
    }
}

impl HwSampler {
    pub fn new() -> Self {
        Self {
            last_cpu: None,
            last_net: None,
            #[cfg(windows)]
            gpu: None,
        }
    }

    /// Lepas seluruh state dan handle PDH ketika halaman Hardware Monitor tidak dibuka.
    pub fn reset(&mut self) {
        self.last_cpu = None;
        self.last_net = None;
        #[cfg(windows)]
        {
            self.gpu = None;
        }
    }

    #[cfg(windows)]
    pub fn sample(&mut self) -> HwSnapshot {
        let now = Instant::now();
        let cpu_pct = match (self.last_cpu, imp::read_cpu_times()) {
            (Some(prev), Some(cur)) => {
                self.last_cpu = Some(cur);
                cpu_usage_pct(prev, cur)
            }
            (_, Some(cur)) => {
                self.last_cpu = Some(cur);
                0
            }
            _ => 0,
        };
        let (ram_pct, ram_used_gb, ram_total_gb) = imp::read_ram();
        if self.gpu.is_none() {
            self.gpu = imp::GpuQuery::new();
        }
        let gpu_pct = self.gpu.as_mut().and_then(imp::GpuQuery::sample);

        let (rx, tx, has_eth, has_wifi) = imp::read_network();
        let (net_down_bps, net_up_bps) = match self.last_net {
            Some((prev_t, prev_rx, prev_tx)) => {
                let dt = now.saturating_duration_since(prev_t).as_secs_f64();
                self.last_net = Some((now, rx, tx));
                if dt > 0.05 {
                    let down = (rx.saturating_sub(prev_rx) as f64 / dt).round() as u64;
                    let up = (tx.saturating_sub(prev_tx) as f64 / dt).round() as u64;
                    (down, up)
                } else {
                    (0, 0)
                }
            }
            None => {
                self.last_net = Some((now, rx, tx));
                (0, 0)
            }
        };
        let (wifi_connected, wifi_ssid) = imp::read_wifi_status();
        let net_label = if let Some(ssid) = wifi_ssid {
            ssid
        } else if wifi_connected || has_wifi {
            "Wi-Fi".into()
        } else if has_eth {
            "Ethernet".into()
        } else if rx > 0 || tx > 0 {
            "Online".into()
        } else {
            "Offline".into()
        };
        HwSnapshot {
            cpu_pct,
            ram_pct,
            ram_used_gb,
            ram_total_gb,
            gpu_pct,
            net_down_bps,
            net_up_bps,
            net_label,
        }
    }

    #[cfg(not(windows))]
    pub fn sample(&mut self) -> HwSnapshot {
        HwSnapshot::default()
    }
}

/// Wrapper non-blocking agar pembacaan PDH GPU dan WLAN tidak pernah menahan thread UI.
pub struct AsyncHwSampler {
    inner: Arc<Mutex<HwSampler>>,
    latest: Arc<Mutex<Option<HwSnapshot>>>,
    in_flight: Arc<AtomicBool>,
}

impl Default for AsyncHwSampler {
    fn default() -> Self {
        Self::new()
    }
}

impl AsyncHwSampler {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(HwSampler::new())),
            latest: Arc::new(Mutex::new(None)),
            in_flight: Arc::new(AtomicBool::new(false)),
        }
    }

    pub fn request_sample(&self) {
        if self
            .in_flight
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let inner = Arc::clone(&self.inner);
        let latest = Arc::clone(&self.latest);
        let in_flight = Arc::clone(&self.in_flight);
        let spawned = std::thread::Builder::new()
            .name("hw-monitor".into())
            .spawn(move || {
                if let Ok(mut sampler) = inner.lock() {
                    let snap = sampler.sample();
                    if let Ok(mut slot) = latest.lock() {
                        *slot = Some(snap);
                    }
                }
                in_flight.store(false, Ordering::Release);
            });
        if spawned.is_err() {
            self.in_flight.store(false, Ordering::Release);
        }
    }

    pub fn take_latest(&self) -> Option<HwSnapshot> {
        self.latest.try_lock().ok().and_then(|mut s| s.take())
    }

    pub fn reset_baselines(&self) {
        if let Ok(mut s) = self.inner.try_lock() {
            s.last_cpu = None;
            s.last_net = None;
        }
        if let Ok(mut slot) = self.latest.try_lock() {
            *slot = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cpu_delta_percentage_clamps_and_handles_zero() {
        let a = CpuTimes {
            idle: 100,
            kernel: 200,
            user: 100,
        };
        assert_eq!(cpu_usage_pct(a, a), 0);
        let b = CpuTimes {
            idle: 150,
            kernel: 250,
            user: 250,
        };
        // total delta = 50 kernel + 150 user = 200; idle = 50 -> busy = 150 -> 75%.
        assert_eq!(cpu_usage_pct(a, b), 75);
    }

    #[test]
    fn network_rate_formats_kb_and_mb_cleanly() {
        assert_eq!(format_rate(0), "0 KB/s");
        assert_eq!(format_rate(1536), "1.5 KB/s");
        assert_eq!(format_rate(256 * 1024), "256 KB/s");
        assert_eq!(format_rate(3 * 1024 * 1024), "3.0 MB/s");
    }

    #[test]
    fn sampler_reset_clears_baselines() {
        let mut s = HwSampler::new();
        s.last_cpu = Some(CpuTimes {
            idle: 1,
            kernel: 2,
            user: 3,
        });
        s.reset();
        assert!(s.last_cpu.is_none());
        assert!(s.last_net.is_none());
    }
}
