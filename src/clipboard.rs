use std::ptr;

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber,
    IsClipboardFormatAvailable, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock,
};
use windows::Win32::System::Ole::CF_UNICODETEXT;
use windows::core::w;
use zeroize::Zeroizing;

struct ClipboardGuard;

impl ClipboardGuard {
    fn open(hwnd: HWND) -> Result<Self, String> {
        // SAFETY: `hwnd` is a valid top-level window handle owned by this thread.
        unsafe {
            OpenClipboard(Some(hwnd)).map_err(|e| format!("OpenClipboard failed: {e}"))?;
        }
        Ok(Self)
    }
}

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        // SAFETY: Matches a successful `OpenClipboard` call in `Self::open`.
        unsafe {
            let _ = CloseClipboard();
        }
    }
}

struct OwnedGlobal(Option<HGLOBAL>);

impl OwnedGlobal {
    fn into_raw(mut self) -> HGLOBAL {
        self.0.take().unwrap_or(HGLOBAL(ptr::null_mut()))
    }
}

impl Drop for OwnedGlobal {
    fn drop(&mut self) {
        if let Some(h) = self.0.take() {
            // SAFETY: Ownership was not transferred to the clipboard; free the allocation.
            unsafe {
                let _ = GlobalFree(Some(h));
            }
        }
    }
}

pub fn sequence_number() -> u32 {
    // SAFETY: Process-wide read-only sequence query.
    unsafe { GetClipboardSequenceNumber() }
}

pub fn has_exclude_monitor_format() -> bool {
    // SAFETY: Static NUL-terminated UTF-16 format name query.
    unsafe {
        let fmt = RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing"));
        fmt != 0 && IsClipboardFormatAvailable(fmt).is_ok()
    }
}

pub fn read_unicode_text(hwnd: HWND) -> Option<Zeroizing<String>> {
    let _guard = ClipboardGuard::open(hwnd).ok()?;
    // SAFETY: Clipboard is open for the duration of `_guard`.
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT.0 as u32).is_err() {
            return None;
        }
        let handle = GetClipboardData(CF_UNICODETEXT.0 as u32).ok()?;
        let hglobal = HGLOBAL(handle.0);
        let byte_size = GlobalSize(hglobal);
        if byte_size < 2 {
            return None;
        }
        let locked = GlobalLock(hglobal);
        if locked.is_null() {
            return None;
        }
        let max_units = byte_size / 2;
        let slice = std::slice::from_raw_parts(locked.cast::<u16>(), max_units);
        let len = slice.iter().position(|&c| c == 0).unwrap_or(max_units);
        let mut units = Zeroizing::new(Vec::with_capacity(len));
        units.extend_from_slice(&slice[..len]);
        let _ = GlobalUnlock(hglobal);
        Some(Zeroizing::new(String::from_utf16_lossy(&units)))
    }
}

pub fn write_unicode_text(hwnd: HWND, text: &str) -> Result<u32, String> {
    let mut wide = Zeroizing::new(Vec::with_capacity(text.len() + 1));
    wide.extend(text.encode_utf16());
    wide.push(0);
    let byte_len = wide.len() * std::mem::size_of::<u16>();

    // SAFETY: Allocates moveable memory sized to `wide`, copies UTF-16 bytes, then transfers ownership
    // to the Windows clipboard only if `SetClipboardData` succeeds.
    unsafe {
        let hglobal =
            GlobalAlloc(GMEM_MOVEABLE, byte_len).map_err(|e| format!("GlobalAlloc failed: {e}"))?;
        let owned = OwnedGlobal(Some(hglobal));
        let dest = GlobalLock(hglobal);
        if dest.is_null() {
            return Err(String::from("GlobalLock failed"));
        }
        ptr::copy_nonoverlapping(wide.as_ptr().cast::<u8>(), dest.cast::<u8>(), byte_len);
        let _ = GlobalUnlock(hglobal);

        let _guard = ClipboardGuard::open(hwnd)?;
        EmptyClipboard().map_err(|e| format!("EmptyClipboard failed: {e}"))?;
        let raw = owned.0.ok_or_else(|| String::from("missing allocation"))?;
        SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(raw.0)))
            .map_err(|e| format!("SetClipboardData failed: {e}"))?;
        let _ = owned.into_raw();
        drop(_guard);
        Ok(GetClipboardSequenceNumber())
    }
}

/// Clears the clipboard only if its sequence number still matches `expected_seq`.
pub fn clear_if_sequence_matches(hwnd: HWND, expected_seq: u32) -> Result<bool, String> {
    if sequence_number() != expected_seq {
        return Ok(false);
    }
    let _guard = ClipboardGuard::open(hwnd)?;
    if sequence_number() != expected_seq {
        return Ok(false);
    }
    // SAFETY: Clipboard is open and sequence still belongs to the tracked secret.
    unsafe {
        EmptyClipboard().map_err(|e| format!("EmptyClipboard failed: {e}"))?;
    }
    Ok(true)
}
