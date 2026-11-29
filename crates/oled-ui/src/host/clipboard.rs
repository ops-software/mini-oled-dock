//! The system clipboard behind EventCx::clipboard (K1a.8, KA2): read only on an explicit paste, written only on copy or
//! cut; no listener. OpenClipboard is retried 3 times 10 ms apart (another process may hold it for a moment), always
//! for the window's own HWND: a window not made yet (a null handle) neither reads nor writes. Files travel as CF_HDROP
//! (a DROPFILES header and the paths) with the "Preferred DropEffect" format beside it, as File Explorer puts them;
//! the format's bytes are made and read by the pure functions below.

use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::sync::OnceLock;

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::Globalization::{MultiByteToWideChar, CP_ACP, MULTI_BYTE_TO_WIDE_CHAR_FLAGS};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, GetClipboardSequenceNumber, IsClipboardFormatAvailable,
    OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Ole::{CF_HDROP, CF_UNICODETEXT};

use crate::cx::{ClipFiles, Clipboard, DropEffect};

/// DROPFILES (shlobj_core.h): pFiles, pt.x, pt.y, fNC, fWide, each 4 bytes.
pub(crate) const DROPFILES_LEN: usize = 20;
/// DROPEFFECT_COPY, DROPEFFECT_MOVE and DROPEFFECT_LINK (oleidl.h).
pub(crate) const EFFECT_COPY: u32 = 1;
pub(crate) const EFFECT_MOVE: u32 = 2;
pub(crate) const EFFECT_LINK: u32 = 4;

/// CF_HDROP's bytes for `paths` (UTF-16, without NUL): the header with fWide set, each path and its NUL, then the NUL
/// that ends the list.
pub(crate) fn encode_hdrop(paths: &[Vec<u16>]) -> Vec<u8> {
    let units: usize = paths.iter().map(|p| p.len() + 1).sum::<usize>() + 1;
    let mut out = Vec::with_capacity(DROPFILES_LEN + units * 2);
    out.extend_from_slice(&(DROPFILES_LEN as u32).to_le_bytes());
    out.extend_from_slice(&[0; 12]);
    out.extend_from_slice(&1u32.to_le_bytes());
    for p in paths {
        for u in p.iter().chain(std::iter::once(&0)) {
            out.extend_from_slice(&u.to_le_bytes());
        }
    }
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// The paths of CF_HDROP's bytes, wide or (fWide 0) in the ANSI code page through `ansi`. None when the header is
/// short or points outside the bytes; the list ends at its empty entry or at the end of the bytes.
pub(crate) fn decode_hdrop(bytes: &[u8], ansi: &dyn Fn(&[u8]) -> Vec<u16>) -> Option<Vec<Vec<u16>>> {
    let word = |at: usize| bytes.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let start = usize::try_from(word(0)?).ok()?;
    let wide = word(16)? != 0;
    if start < DROPFILES_LEN || start > bytes.len() {
        return None;
    }
    let body = &bytes[start..];
    let mut out = Vec::new();
    if wide {
        let units: Vec<u16> = body.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        for p in units.split(|u| *u == 0) {
            if p.is_empty() {
                break;
            }
            out.push(p.to_vec());
        }
    } else {
        for p in body.split(|b| *b == 0) {
            if p.is_empty() {
                break;
            }
            out.push(ansi(p));
        }
    }
    Some(out)
}

/// The drop effect a "Preferred DropEffect" value asks for: a move only when it allows a move and no copy.
pub(crate) fn effect_of(v: u32) -> DropEffect {
    if v & EFFECT_MOVE != 0 && v & EFFECT_COPY == 0 {
        DropEffect::Move
    } else {
        DropEffect::Copy
    }
}

/// The value File Explorer writes for each effect: copy or link for a copy, move for a cut.
pub(crate) fn effect_value(e: DropEffect) -> u32 {
    match e {
        DropEffect::Copy => EFFECT_COPY | EFFECT_LINK,
        DropEffect::Move => EFFECT_MOVE,
    }
}

/// The registered "Preferred DropEffect" format; 0 when it cannot be registered.
fn preferred_format() -> u32 {
    static FORMAT: OnceLock<u32> = OnceLock::new();
    // SAFETY: the name is a static NUL-terminated wide string.
    *FORMAT.get_or_init(|| unsafe { RegisterClipboardFormatW(windows::core::w!("Preferred DropEffect")) })
}

/// ANSI bytes as UTF-16 through the system's ANSI code page.
fn ansi_units(b: &[u8]) -> Vec<u16> {
    let none = MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0);
    // SAFETY: both calls read `b` and write at most the buffer they are given.
    unsafe {
        let n = MultiByteToWideChar(CP_ACP, none, b, None);
        let mut out = vec![0u16; usize::try_from(n).unwrap_or(0)];
        let m = MultiByteToWideChar(CP_ACP, none, b, Some(&mut out));
        out.truncate(usize::try_from(m).unwrap_or(0));
        out
    }
}

/// The bytes of a clipboard handle's global memory, copied out.
///
/// SAFETY: the clipboard is open and `h` is a handle it returned for this call.
unsafe fn global_bytes(h: HANDLE) -> Option<Vec<u8>> {
    let mem = HGLOBAL(h.0);
    // SAFETY: locked and unlocked here, read within its size.
    unsafe {
        let p = GlobalLock(mem) as *const u8;
        if p.is_null() {
            return None;
        }
        let bytes = std::slice::from_raw_parts(p, GlobalSize(mem)).to_vec();
        let _ = GlobalUnlock(mem);
        Some(bytes)
    }
}

/// One format's bytes into the open clipboard; the memory is freed here when the clipboard does not take it.
///
/// SAFETY: the clipboard is open and was emptied for this window.
unsafe fn put(format: u32, bytes: &[u8]) -> bool {
    // SAFETY: the memory is ours until SetClipboardData takes it.
    unsafe {
        let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, bytes.len()) else { return false };
        let p = GlobalLock(mem) as *mut u8;
        if p.is_null() {
            let _ = GlobalFree(Some(mem));
            return false;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), p, bytes.len());
        let _ = GlobalUnlock(mem);
        if SetClipboardData(format, Some(HANDLE(mem.0))).is_err() {
            let _ = GlobalFree(Some(mem));
            return false;
        }
    }
    true
}

/// The Windows clipboard, opened for the window `hwnd`.
pub(crate) struct SysClipboard {
    pub(crate) hwnd: HWND,
}

/// The clipboard opened for one operation; closed on drop.
struct Open;

impl Open {
    fn new(hwnd: HWND) -> Option<Open> {
        for attempt in 0..3 {
            // SAFETY: our window as the owner; closed by Drop.
            if unsafe { OpenClipboard(Some(hwnd)) }.is_ok() {
                return Some(Open);
            }
            if attempt < 2 {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
        }
        None
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: this thread opened the clipboard in Open::new.
        let _ = unsafe { CloseClipboard() };
    }
}

/// UTF-16 units up to the first NUL (or the end).
pub(crate) fn until_nul(units: &[u16]) -> &[u16] {
    &units[..units.iter().position(|u| *u == 0).unwrap_or(units.len())]
}

/// A string as the NUL-terminated UTF-16 that CF_UNICODETEXT holds.
pub(crate) fn wide_nul(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

impl Clipboard for SysClipboard {
    fn text(&mut self) -> Option<String> {
        let _open = Open::new(self.hwnd)?;
        // SAFETY: the clipboard is open; the handle belongs to the clipboard and is only locked for the copy below.
        let h = unsafe { GetClipboardData(CF_UNICODETEXT.0.into()) }.ok()?;
        let mem = HGLOBAL(h.0);
        // SAFETY: `mem` is the clipboard's global memory; locked and unlocked here, read within its size.
        unsafe {
            let p = GlobalLock(mem) as *const u16;
            if p.is_null() {
                return None;
            }
            let units = std::slice::from_raw_parts(p, GlobalSize(mem) / 2);
            let s = String::from_utf16_lossy(until_nul(units));
            let _ = GlobalUnlock(mem);
            Some(s)
        }
    }

    fn set_text(&mut self, s: &str) -> bool {
        let wide = wide_nul(s);
        let Some(_open) = Open::new(self.hwnd) else { return false };
        // SAFETY: the clipboard is open; the memory is ours until SetClipboardData takes it, freed here otherwise.
        unsafe {
            if EmptyClipboard().is_err() {
                return false;
            }
            let Ok(mem) = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2) else { return false };
            let p = GlobalLock(mem) as *mut u16;
            if p.is_null() {
                let _ = GlobalFree(Some(mem));
                return false;
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
            let _ = GlobalUnlock(mem);
            if SetClipboardData(CF_UNICODETEXT.0.into(), Some(HANDLE(mem.0))).is_err() {
                let _ = GlobalFree(Some(mem));
                return false;
            }
        }
        true
    }

    fn has_files(&mut self) -> bool {
        // SAFETY: no precondition; the clipboard need not be open.
        unsafe { IsClipboardFormatAvailable(CF_HDROP.0.into()) }.is_ok()
    }

    fn files(&mut self) -> Option<ClipFiles> {
        if self.hwnd.is_invalid() {
            return None;
        }
        let _open = Open::new(self.hwnd)?;
        // SAFETY: the clipboard is open; each handle is read only within this call.
        let (drop, effect) = unsafe {
            let drop = global_bytes(GetClipboardData(CF_HDROP.0.into()).ok()?)?;
            let format = preferred_format();
            let effect = (format != 0)
                .then(|| GetClipboardData(format).ok())
                .flatten()
                .and_then(|h| global_bytes(h))
                .and_then(|b| b.get(..4).map(|w| u32::from_le_bytes([w[0], w[1], w[2], w[3]])));
            (drop, effect)
        };
        let paths = decode_hdrop(&drop, &ansi_units)?;
        if paths.is_empty() {
            return None;
        }
        let paths = paths.into_iter().map(|u| PathBuf::from(OsString::from_wide(&u))).collect();
        Some(ClipFiles { paths, effect: effect.map_or(DropEffect::Copy, effect_of) })
    }

    fn set_files(&mut self, paths: &[PathBuf], effect: DropEffect) -> bool {
        let wide: Vec<Vec<u16>> = paths.iter().map(|p| p.as_os_str().encode_wide().collect()).collect();
        if wide.is_empty() || wide.iter().any(|w| w.is_empty() || w.contains(&0)) || self.hwnd.is_invalid() {
            return false;
        }
        let format = preferred_format();
        if format == 0 {
            return false;
        }
        let Some(_open) = Open::new(self.hwnd) else { return false };
        // SAFETY: the clipboard is open for our window; put frees what the clipboard does not take.
        unsafe {
            if EmptyClipboard().is_err() {
                return false;
            }
            if !put(CF_HDROP.0.into(), &encode_hdrop(&wide)) || !put(format, &effect_value(effect).to_le_bytes()) {
                // Half a cut would paste as a copy: nothing stays.
                let _ = EmptyClipboard();
                return false;
            }
        }
        true
    }

    fn sequence(&mut self) -> u32 {
        // SAFETY: no precondition.
        unsafe { GetClipboardSequenceNumber() }
    }

    fn clear_if(&mut self, seq: u32) -> bool {
        if self.hwnd.is_invalid() {
            return false;
        }
        let Some(_open) = Open::new(self.hwnd) else { return false };
        // SAFETY: the clipboard is open for our window: nobody else changes it before it is closed.
        unsafe { GetClipboardSequenceNumber() == seq && EmptyClipboard().is_ok() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_text_round_trips_as_utf16() {
        let w = wide_nul("Hello w\u{f6}rld \u{1F600}");
        assert_eq!(w.last(), Some(&0));
        assert_eq!(String::from_utf16_lossy(until_nul(&w)), "Hello w\u{f6}rld \u{1F600}");
        assert_eq!(until_nul(&[0x61, 0, 0x62]), &[0x61]);
        assert_eq!(until_nul(&[0x61, 0x62]), &[0x61, 0x62], "no NUL: the whole buffer");
    }

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn no_ansi(_: &[u8]) -> Vec<u16> {
        panic!("a wide list is not read as ANSI")
    }

    #[test]
    fn hdrop_round_trips_wide_paths() {
        let paths = vec![w(r"C:\made-up\notes.txt"), w("D:\\f\u{f6}lder \u{1F600}"), w(r"\\server\share\plan.pdf")];
        let bytes = encode_hdrop(&paths);
        assert_eq!(&bytes[..4], &20u32.to_le_bytes(), "pFiles: right after the header");
        assert_eq!(&bytes[16..20], &1u32.to_le_bytes(), "fWide");
        assert_eq!(&bytes[bytes.len() - 4..], &[0, 0, 0, 0], "the last path's NUL and the list's");
        assert_eq!(decode_hdrop(&bytes, &no_ansi), Some(paths));
        assert_eq!(decode_hdrop(&encode_hdrop(&[]), &no_ansi), Some(Vec::new()), "an empty list");
    }

    #[test]
    fn hdrop_reads_what_other_programs_write() {
        // An ANSI list (fWide 0), a header with room after it, and a list cut short at the end of the bytes.
        let mut ansi = vec![0u8; 24];
        ansi[0] = 24;
        ansi.extend_from_slice(b"C:\\a.txt\0C:\\b.txt\0\0");
        let as_units = |b: &[u8]| b.iter().map(|&c| u16::from(c)).collect::<Vec<u16>>();
        assert_eq!(decode_hdrop(&ansi, &as_units), Some(vec![w(r"C:\a.txt"), w(r"C:\b.txt")]));
        let mut cut = encode_hdrop(&[w(r"C:\a.txt"), w(r"C:\b.txt")]);
        cut.truncate(cut.len() - 4);
        assert_eq!(decode_hdrop(&cut, &no_ansi), Some(vec![w(r"C:\a.txt"), w(r"C:\b.txt")]), "no final NUL");
        let mut odd = encode_hdrop(&[w(r"C:\a.txt")]);
        odd.push(0x41);
        assert_eq!(decode_hdrop(&odd, &no_ansi), Some(vec![w(r"C:\a.txt")]), "an odd trailing byte");
    }

    #[test]
    fn hdrop_refuses_a_broken_header() {
        assert_eq!(decode_hdrop(&[], &no_ansi), None, "no header");
        assert_eq!(decode_hdrop(&[20, 0, 0, 0, 0, 0], &no_ansi), None, "a short header");
        let mut inside = encode_hdrop(&[w(r"C:\a.txt")]);
        inside[0] = 8;
        assert_eq!(decode_hdrop(&inside, &no_ansi), None, "pFiles inside the header");
        let mut past = encode_hdrop(&[w(r"C:\a.txt")]);
        past[1] = 0x10;
        assert_eq!(decode_hdrop(&past, &no_ansi), None, "pFiles past the end");
    }

    #[test]
    fn drop_effects_read_and_written_as_file_explorer_does() {
        assert_eq!(effect_of(EFFECT_MOVE), DropEffect::Move, "a cut");
        assert_eq!(effect_of(EFFECT_COPY | EFFECT_LINK), DropEffect::Copy, "a copy");
        assert_eq!(effect_of(EFFECT_COPY | EFFECT_MOVE), DropEffect::Copy, "either: the safe one");
        assert_eq!(effect_of(0), DropEffect::Copy);
        assert_eq!(effect_of(EFFECT_LINK), DropEffect::Copy);
        assert_eq!(effect_value(DropEffect::Move), 2);
        assert_eq!(effect_value(DropEffect::Copy), 5);
        for e in [DropEffect::Copy, DropEffect::Move] {
            assert_eq!(effect_of(effect_value(e)), e);
        }
    }
}
