//! Clipboard sementara untuk dikte. Semua format disalin sebelum clipboard diubah.

use std::sync::Mutex;
use std::time::Duration;
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Memory::GMEM_MOVEABLE as DUPLICATE_MOVEABLE;
use windows::Win32::System::Ole::{OleDuplicateData, CLIPBOARD_FORMAT};
use windows_sys::Win32::Foundation::{GetLastError, GlobalFree, SetLastError, HWND};
use windows_sys::Win32::Graphics::Gdi::{DeleteEnhMetaFile, DeleteMetaFile, DeleteObject};
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
    GetClipboardSequenceNumber, OpenClipboard, SetClipboardData, METAFILEPICT,
};
use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, GetForegroundWindow, HWND_MESSAGE,
};

static PASTE_LOCK: Mutex<()> = Mutex::new(());

struct Owner(HWND);

impl Owner {
    fn new() -> Result<Self, String> {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        // SAFETY: standard Windows class, a private message-only window on this thread.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        if hwnd.is_null() {
            return Err(crate::i18n::tr("clip_prepare"));
        }
        Ok(Self(hwnd))
    }

    fn open(&self, attempts: u32) -> Result<Open, String> {
        for _ in 0..attempts {
            // SAFETY: this thread owns the window for the entire transaction.
            if unsafe { OpenClipboard(self.0) } != 0 {
                return Ok(Open);
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Err(crate::i18n::tr("clip_busy"))
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        // SAFETY: created on this thread and no longer used.
        unsafe {
            DestroyWindow(self.0);
        }
    }
}

struct Open;
impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: paired with a successful OpenClipboard on this thread.
        unsafe {
            CloseClipboard();
        }
    }
}

struct Format {
    id: u32,
    handle: *mut std::ffi::c_void,
}

impl Drop for Format {
    fn drop(&mut self) {
        if self.handle.is_null() {
            return;
        }
        // SAFETY: OleDuplicateData returned an owned handle of this clipboard format.
        unsafe {
            match self.id {
                2 | 9 => {
                    DeleteObject(self.handle);
                }
                14 => {
                    DeleteEnhMetaFile(self.handle);
                }
                3 => {
                    let picture = GlobalLock(self.handle) as *const METAFILEPICT;
                    if !picture.is_null() {
                        DeleteMetaFile((*picture).hMF);
                        GlobalUnlock(self.handle);
                    }
                    GlobalFree(self.handle);
                }
                _ => {
                    GlobalFree(self.handle);
                }
            }
        }
    }
}

fn snapshot(_open: &Open) -> Result<Vec<Format>, String> {
    let mut formats = Vec::new();
    let mut id = 0;
    loop {
        // SAFETY: clipboard is locked while enumerating and materializing delayed formats.
        unsafe {
            SetLastError(0);
            id = EnumClipboardFormats(id);
            if id == 0 {
                return if GetLastError() == 0 {
                    Ok(formats)
                } else {
                    Err(crate::i18n::tr("clip_read_format"))
                };
            }
            // Owner-display/private GDI handles cannot be duplicated generically.
            if matches!(id, 0x80 | 0x82 | 0x83 | 0x8e) || (0x200..=0x3ff).contains(&id) {
                return Err(crate::i18n::tr("clip_format_unsafe"));
            }
            let original = GetClipboardData(id);
            if original.is_null() {
                return Err(crate::i18n::tr("clip_save"));
            }
            let copy = OleDuplicateData(
                HANDLE(original),
                CLIPBOARD_FORMAT(id as u16),
                DUPLICATE_MOVEABLE,
            );
            if copy.is_invalid() {
                return Err(crate::i18n::tr("clip_copy_format"));
            }
            formats.push(Format { id, handle: copy.0 });
        }
    }
}

fn text_format(text: &str) -> Result<Format, String> {
    let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    // SAFETY: allocate and fill a movable UTF-16 buffer owned by Format until transferred.
    unsafe {
        let handle = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2);
        if handle.is_null() {
            return Err(crate::i18n::tr("clip_alloc"));
        }
        let data = Format { id: 13, handle };
        let ptr = GlobalLock(handle) as *mut u16;
        if ptr.is_null() {
            return Err(crate::i18n::tr("clip_lock"));
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
        GlobalUnlock(handle);
        Ok(data)
    }
}

fn put(format: &mut Format, _open: &Open) -> Result<(), String> {
    // SAFETY: transfer ownership only after Windows accepts the valid format handle.
    if unsafe { SetClipboardData(format.id, format.handle) }.is_null() {
        return Err(crate::i18n::tr("clip_write_format"));
    }
    format.handle = std::ptr::null_mut();
    Ok(())
}

pub fn paste(text: &str, alive: impl Fn() -> bool) -> Result<bool, String> {
    let _serial = PASTE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if text.trim().is_empty() || !alive() {
        return Ok(false);
    }
    let owner = Owner::new()?;
    let mut temporary = text_format(text.trim())?;
    let opened = owner.open(10)?;
    let mut previous = snapshot(&opened)?;
    if !alive() {
        return Ok(false);
    }
    // SAFETY: clipboard is open and every original format has an owned duplicate.
    if unsafe { EmptyClipboard() } == 0 {
        return Err(crate::i18n::tr("clip_temp"));
    }
    let written = put(&mut temporary, &opened);
    if written.is_ok() {
        // SAFETY: clipboard is still open; mark temporary speech as private.
        unsafe {
            super::set_dword_format("CanIncludeInClipboardHistory", 0);
            super::set_dword_format("CanUploadToCloudClipboard", 0);
        }
    }
    let sequence = unsafe { GetClipboardSequenceNumber() };
    let target = unsafe { GetForegroundWindow() };
    drop(opened);

    let result = written.and_then(|()| {
        std::thread::sleep(Duration::from_millis(40));
        if !alive() {
            return Ok(false);
        }
        if unsafe { GetClipboardSequenceNumber() } != sequence
            || unsafe { GetForegroundWindow() } != target
        {
            return Err(crate::i18n::tr("clip_paste_cancelled"));
        }
        if !super::send_ctrl_v() {
            return Err(crate::i18n::tr("clip_send_paste"));
        }
        std::thread::sleep(Duration::from_millis(700));
        Ok(true)
    });

    let opened = owner
        .open(100)
        .map_err(|e| crate::i18n::trf("clip_restore_failed", &[("detail", &e)]))?;
    // A user copy made during dictation always wins, even if the text happens to match.
    if unsafe { GetClipboardSequenceNumber() } == sequence {
        if unsafe { EmptyClipboard() } == 0 {
            return Err(crate::i18n::tr("clip_restore"));
        }
        let mut failed = false;
        for format in &mut previous {
            failed |= put(format, &opened).is_err();
        }
        if failed {
            return Err(crate::i18n::tr("clip_restore_partial"));
        }
    }
    result
}
