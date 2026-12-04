//! Log dan catatan crash di `%LOCALAPPDATA%\id.gogojarvis.app\logs\`:
//! - `jarvis.log`: log biasa (info/warn/error), dipotong saat lebih dari 2 MB;
//! - `crash.log`: panic Rust dan crash native (mis. instruksi CPU yang tidak didukung),
//!   lengkap dengan info CPU supaya penyebabnya bisa dilacak dari PC lain.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

static LOG_DIR: OnceLock<PathBuf> = OnceLock::new();
static LOGGER: FileLogger = FileLogger {
    file: Mutex::new(None),
};
const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;

pub fn dir() -> Option<&'static Path> {
    LOG_DIR.get().map(PathBuf::as_path)
}

struct FileLogger {
    file: Mutex<Option<fs::File>>,
}

impl log::Log for FileLogger {
    fn enabled(&self, m: &log::Metadata) -> bool {
        // Pustaka lain (tract, reqwest, tao) cukup dicatat kalau ada masalah.
        m.level() <= log::Level::Warn || m.target().starts_with("gogojarvis")
    }

    fn log(&self, r: &log::Record) {
        if !self.enabled(r.metadata()) || r.level() > log::Level::Info {
            return;
        }
        let line = format!(
            "{} {:<5} {}: {}\n",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
            r.level(),
            r.target(),
            r.args()
        );
        if let Some(f) = self.file.lock().unwrap().as_mut() {
            let _ = f.write_all(line.as_bytes());
        }
        if cfg!(debug_assertions) {
            eprint!("{line}");
        }
    }

    fn flush(&self) {
        if let Some(f) = self.file.lock().unwrap().as_mut() {
            let _ = f.flush();
        }
    }
}

/// Info CPU yang menentukan apakah whisper.cpp bisa jalan (AVX2/AVX-512).
pub fn cpu_info() -> String {
    #[cfg(target_arch = "x86_64")]
    {
        let f = |name: &str, on: bool| format!("{name}={}", if on { "ya" } else { "tidak" });
        [
            f("avx", is_x86_feature_detected!("avx")),
            f("avx2", is_x86_feature_detected!("avx2")),
            f("fma", is_x86_feature_detected!("fma")),
            f("f16c", is_x86_feature_detected!("f16c")),
            f("avx512f", is_x86_feature_detected!("avx512f")),
        ]
        .join(" ")
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        std::env::consts::ARCH.to_string()
    }
}

fn append_crash(text: &str) {
    let Some(dir) = dir() else { return };
    if let Ok(mut f) = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("crash.log"))
    {
        let _ = writeln!(
            f,
            "=== {} · GogoJarvis {} · {} · CPU: {}\n{text}\n",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            cpu_info()
        );
    }
}

/// Pasang logger, panic hook, dan penangkap crash native. Panggil paling awal.
pub fn init(dir: PathBuf) {
    let _ = fs::create_dir_all(&dir);
    let log_path = dir.join("jarvis.log");
    if fs::metadata(&log_path)
        .map(|m| m.len() > MAX_LOG_BYTES)
        .unwrap_or(false)
    {
        let _ = fs::rename(&log_path, dir.join("jarvis.old.log"));
    }
    let _ = LOG_DIR.set(dir);
    *LOGGER.file.lock().unwrap() = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .ok();
    if log::set_logger(&LOGGER).is_ok() {
        log::set_max_level(log::LevelFilter::Info);
    }

    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        crate::dock::restore_taskbar_emergency();
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("tanpa nama");
        let text = format!(
            "PANIC di thread '{name}': {info}\n{}",
            std::backtrace::Backtrace::force_capture()
        );
        log::error!("{text}");
        append_crash(&text);
        crate::meeting::recover_mic();
        default_hook(info);
    }));

    native::install(self::dir().expect("LOG_DIR baru diisi"));
    log::info!(
        "GogoJarvis {} mulai · CPU: {}",
        env!("CARGO_PKG_VERSION"),
        cpu_info()
    );
}

#[cfg(windows)]
mod native {
    use std::path::Path;
    use std::sync::OnceLock;
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, WriteFile, FILE_APPEND_DATA, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ,
        FILE_SHARE_WRITE, OPEN_ALWAYS,
    };
    use windows_sys::Win32::System::Diagnostics::Debug::{
        SetUnhandledExceptionFilter, EXCEPTION_POINTERS,
    };

    const EXCEPTION_CONTINUE_SEARCH: i32 = 0;

    /// Disiapkan sekali saat startup agar crash handler tidak perlu alokasi heap.
    static CRASH_PATH_UTF16: OnceLock<Vec<u16>> = OnceLock::new();
    static CRASH_HEADER: OnceLock<String> = OnceLock::new();

    fn describe(code: u32) -> &'static str {
        match code {
            0xC000_001D => "instruksi CPU tidak didukung (biasanya build memakai AVX-512/AVX2 yang tidak dimiliki CPU ini)",
            0xC000_0005 => "akses memori tidak sah",
            0xC000_00FD => "stack overflow",
            0xC000_0409 => "stack buffer overrun / abort",
            _ => "crash native",
        }
    }

    struct StackBuf {
        buf: [u8; 512],
        len: usize,
    }

    impl StackBuf {
        fn new() -> Self {
            Self {
                buf: [0; 512],
                len: 0,
            }
        }

        fn push_bytes(&mut self, bytes: &[u8]) {
            let n = bytes.len().min(self.buf.len() - self.len);
            self.buf[self.len..self.len + n].copy_from_slice(&bytes[..n]);
            self.len += n;
        }

        fn push_hex(&mut self, mut val: u64, digits: usize) {
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            let mut tmp = [b'0'; 16];
            let digits = digits.min(16);
            for i in (0..digits).rev() {
                tmp[i] = HEX[(val & 0xF) as usize];
                val >>= 4;
            }
            self.push_bytes(&tmp[..digits]);
        }
    }

    unsafe extern "system" fn on_crash(info: *const EXCEPTION_POINTERS) -> i32 {
        // SAFETY: tanpa alokasi heap, tanpa mutex, tanpa chrono — aman saat heap/stack rusak.
        crate::dock::restore_taskbar_emergency();
        let (code, addr) = unsafe {
            if info.is_null() || (*info).ExceptionRecord.is_null() {
                (0u32, 0u64)
            } else {
                let rec = (*info).ExceptionRecord;
                ((*rec).ExceptionCode as u32, (*rec).ExceptionAddress as u64)
            }
        };
        let Some(path) = CRASH_PATH_UTF16.get() else {
            return EXCEPTION_CONTINUE_SEARCH;
        };
        let mut msg = StackBuf::new();
        if let Some(header) = CRASH_HEADER.get() {
            msg.push_bytes(header.as_bytes());
        }
        msg.push_bytes(b"CRASH 0x");
        msg.push_hex(code as u64, 8);
        msg.push_bytes(b" di alamat 0x");
        msg.push_hex(addr, 16);
        msg.push_bytes(b": ");
        msg.push_bytes(describe(code).as_bytes());
        msg.push_bytes(b"\n\n");

        unsafe {
            let handle = CreateFileW(
                path.as_ptr(),
                FILE_APPEND_DATA,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null(),
                OPEN_ALWAYS,
                FILE_ATTRIBUTE_NORMAL,
                std::ptr::null_mut(),
            );
            if handle != INVALID_HANDLE_VALUE {
                let mut written = 0u32;
                let _ = WriteFile(
                    handle,
                    msg.buf.as_ptr(),
                    msg.len as u32,
                    &mut written,
                    std::ptr::null_mut(),
                );
                let _ = CloseHandle(handle);
            }
        }
        EXCEPTION_CONTINUE_SEARCH
    }

    pub fn install(dir: &Path) {
        let mut wide: Vec<u16> = dir
            .join("crash.log")
            .as_os_str()
            .to_string_lossy()
            .encode_utf16()
            .collect();
        wide.push(0);
        let _ = CRASH_PATH_UTF16.set(wide);
        let _ = CRASH_HEADER.set(format!(
            "=== NATIVE CRASH · GogoJarvis {} · {} · CPU: {}\n",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            super::cpu_info()
        ));
        // SAFETY: fungsi filter bertanda tangan sesuai yang diminta Windows.
        unsafe {
            SetUnhandledExceptionFilter(Some(on_crash));
        }
    }
}

#[cfg(not(windows))]
mod native {
    use std::path::Path;
    pub fn install(_dir: &Path) {}
}
