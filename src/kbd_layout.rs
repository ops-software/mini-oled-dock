//! Keyboard layout indicator: HKL -> short label ("IT", "EN") and full name for the tooltip.
//!
//! The mapping is pure (testable without Windows): the LANGID is the LOW word of the HKL; the
//! high word is the device/layout id (e.g. 0xF0xx for IME or alternative layouts) and is ignored.
//! The primary language (low 10 bits of the LANGID) selects the label, so every sublanguage of
//! English ("EN-US", "EN-GB", ...) shows "EN".
//! THREADING: `foreground_hkl` and `full_name` do not send messages and are safe on the UI thread.

use std::cell::Cell;

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Globalization::{GetLocaleInfoEx, LCIDToLocaleName, LOCALE_SLOCALIZEDDISPLAYNAME};
use windows::Win32::UI::Controls::{
    InitCommonControlsEx, ICC_WIN95_CLASSES, INITCOMMONCONTROLSEX, TOOLTIPS_CLASSW, TTF_ABSOLUTE, TTF_TRACK,
    TTM_ADDTOOLW, TTM_GETBUBBLESIZE, TTM_TRACKACTIVATE, TTM_TRACKPOSITION, TTM_UPDATETIPTEXTW, TTS_ALWAYSTIP,
    TTS_NOPREFIX, TTTOOLINFOW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, GetForegroundWindow, GetWindowThreadProcessId, SendMessageW, CW_USEDEFAULT, WINDOW_STYLE,
    WS_EX_TOPMOST, WS_POPUP,
};

/// Label shown when the language is not in the table.
pub const UNKNOWN_LABEL: &str = "??";

/// LANGID = low word of the HKL.
pub fn langid_of(hkl: isize) -> u16 {
    (hkl as usize & 0xFFFF) as u16
}

/// ISO 639-1 label (uppercase, 2 letters) of a LANGID; `UNKNOWN_LABEL` when not known.
pub fn label_for_langid(langid: u16) -> &'static str {
    let primary = langid & 0x3FF;
    match primary {
        0x01 => "AR",
        0x02 => "BG",
        0x03 => "CA",
        0x04 => "ZH",
        0x05 => "CS",
        0x06 => "DA",
        0x07 => "DE",
        0x08 => "EL",
        0x09 => "EN",
        0x0a => "ES",
        0x0b => "FI",
        0x0c => "FR",
        0x0d => "HE",
        0x0e => "HU",
        0x0f => "IS",
        0x10 => "IT",
        0x11 => "JA",
        0x12 => "KO",
        0x13 => "NL",
        0x14 => "NO",
        0x15 => "PL",
        0x16 => "PT",
        0x18 => "RO",
        0x19 => "RU",
        // Croatian / Bosnian / Serbian share the primary id: the sublanguage tells them apart.
        0x1a => match langid {
            0x041a | 0x101a => "HR",
            0x141a | 0x201a | 0x781a => "BS",
            _ => "SR",
        },
        0x1b => "SK",
        0x1c => "SQ",
        0x1d => "SV",
        0x1e => "TH",
        0x1f => "TR",
        0x22 => "UK",
        0x23 => "BE",
        0x24 => "SL",
        0x25 => "ET",
        0x26 => "LV",
        0x27 => "LT",
        0x29 => "FA",
        0x2a => "VI",
        0x2b => "HY",
        0x2d => "EU",
        0x36 => "AF",
        0x39 => "HI",
        0x3e => "MS",
        _ => UNKNOWN_LABEL,
    }
}

/// Short label of an HKL value.
pub fn label_for_hkl(hkl: isize) -> &'static str {
    label_for_langid(langid_of(hkl))
}

/// HKL of the foreground window's thread (0 when there is no foreground window).
pub fn foreground_hkl() -> isize {
    // SAFETY: plain queries; a null/invalid window yields tid 0, which returns the caller's layout.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return 0;
        }
        let tid = GetWindowThreadProcessId(hwnd, None);
        GetKeyboardLayout(tid).0 as isize
    }
}

/// Localized display name of the layout language ("Italian (Italy)") for the tooltip.
pub fn full_name(hkl: isize) -> Option<String> {
    let langid = u32::from(langid_of(hkl));
    // LOCALE_NAME_MAX_LENGTH
    let mut name = [0u16; 85];
    // SAFETY: `name` is a valid writable buffer; the returned length includes the terminator.
    let n = unsafe { LCIDToLocaleName(langid, Some(&mut name), 0) };
    if n <= 1 {
        return None;
    }
    let mut out = [0u16; 128];
    // SAFETY: `name` is nul-terminated (n > 1); `out` is a valid writable buffer.
    let m = unsafe { GetLocaleInfoEx(PCWSTR(name.as_ptr()), LOCALE_SLOCALIZEDDISPLAYNAME, Some(&mut out)) };
    if m <= 1 {
        return None;
    }
    Some(String::from_utf16_lossy(&out[..(m as usize - 1).min(out.len())]))
}

// ------------------------------------------------------------------ tooltip

thread_local! {
    /// (tooltip window, owner window) as isize; (0, 0) = not created. UI thread only.
    static TIP: Cell<(isize, isize)> = const { Cell::new((0, 0)) };
}

/// Gap (px) between the module and the tooltip.
const TIP_GAP: i32 = 6;

/// Top-left of a tooltip of `w` x `h` centred on `item`: above it for a bottom bar, below it for a top bar.
pub fn tip_origin(item: RECT, bar_top: bool, w: i32, h: i32) -> (i32, i32) {
    let x = (item.left + item.right - w) / 2;
    let y = if bar_top { item.bottom + TIP_GAP } else { item.top - TIP_GAP - h };
    (x, y)
}

fn tool_info(owner: HWND, text: &mut [u16]) -> TTTOOLINFOW {
    TTTOOLINFOW {
        cbSize: std::mem::size_of::<TTTOOLINFOW>() as u32,
        uFlags: TTF_TRACK | TTF_ABSOLUTE,
        hwnd: owner,
        uId: 1,
        lpszText: PWSTR(text.as_mut_ptr()),
        ..Default::default()
    }
}

/// Shows (creating it on first use) a tracking tooltip with `text` next to `item` (screen px).
pub fn tip_show(owner: HWND, item: RECT, bar_top: bool, text: &str) {
    let mut wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let (cur, _) = TIP.get();
    let tip = if cur != 0 {
        HWND(cur as *mut std::ffi::c_void)
    } else {
        // SAFETY: plain window creation on the UI thread; the tooltip is owned by the dock window, which outlives it.
        let created = unsafe {
            let icc = INITCOMMONCONTROLSEX {
                dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_WIN95_CLASSES,
            };
            let _ = InitCommonControlsEx(&icc);
            CreateWindowExW(
                WS_EX_TOPMOST,
                TOOLTIPS_CLASSW,
                PCWSTR::null(),
                WINDOW_STYLE(WS_POPUP.0 | TTS_NOPREFIX | TTS_ALWAYSTIP),
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                Some(owner),
                None,
                None,
                None,
            )
        };
        let Ok(t) = created else { return };
        let ti = tool_info(owner, &mut wide);
        // SAFETY: `ti` and the text it points at live for the call; the tooltip copies the text.
        unsafe { SendMessageW(t, TTM_ADDTOOLW, Some(WPARAM(0)), Some(LPARAM(&ti as *const _ as isize))) };
        TIP.set((t.0 as isize, owner.0 as isize));
        t
    };
    let ti = tool_info(owner, &mut wide);
    let lp = LPARAM(&ti as *const _ as isize);
    // SAFETY: `ti` and `wide` live for these calls; `tip` is our own tooltip window on this thread.
    let size = unsafe {
        SendMessageW(tip, TTM_UPDATETIPTEXTW, Some(WPARAM(0)), Some(lp));
        SendMessageW(tip, TTM_TRACKACTIVATE, Some(WPARAM(1)), Some(lp));
        SendMessageW(tip, TTM_GETBUBBLESIZE, Some(WPARAM(0)), Some(lp)).0
    };
    let (w, h) = ((size & 0xFFFF) as i32, ((size >> 16) & 0xFFFF) as i32);
    let (x, y) = tip_origin(item, bar_top, w, h);
    let pos = (x & 0xFFFF) as isize | ((y as isize) << 16);
    // SAFETY: as above.
    unsafe { SendMessageW(tip, TTM_TRACKPOSITION, Some(WPARAM(0)), Some(LPARAM(pos))) };
}

/// Hides the tooltip (no-op when it was never shown).
pub fn tip_hide() {
    let (tip, owner) = TIP.get();
    if tip == 0 {
        return;
    }
    let mut none = [0u16; 1];
    let ti = tool_info(HWND(owner as *mut std::ffi::c_void), &mut none);
    // SAFETY: `ti` lives for the call; `tip` is our own tooltip window on this thread.
    unsafe {
        SendMessageW(
            HWND(tip as *mut std::ffi::c_void),
            TTM_TRACKACTIVATE,
            Some(WPARAM(0)),
            Some(LPARAM(&ti as *const _ as isize)),
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn langid_is_low_word() {
        assert_eq!(langid_of(0x0410_0410), 0x0410);
        assert_eq!(langid_of(0xF001_0409u32 as i32 as isize), 0x0409);
    }

    #[test]
    fn italian_and_english() {
        assert_eq!(label_for_hkl(0x0410_0410), "IT");
        assert_eq!(label_for_hkl(0x0409_0409), "EN"); // en-US
        assert_eq!(label_for_hkl(0x0809_0809), "EN"); // en-GB
    }

    #[test]
    fn german_french_spanish() {
        assert_eq!(label_for_langid(0x0407), "DE");
        assert_eq!(label_for_langid(0x0807), "DE"); // de-CH
        assert_eq!(label_for_langid(0x040c), "FR");
        assert_eq!(label_for_langid(0x0c0a), "ES");
    }

    #[test]
    fn device_id_does_not_change_language() {
        // Same language, different device/layout id in the high word.
        assert_eq!(label_for_hkl(0xF0A0_0410), "IT");
        assert_eq!(label_for_hkl(0x0001_0409), "EN");
    }

    #[test]
    fn serbo_croatian_family() {
        assert_eq!(label_for_langid(0x041a), "HR");
        assert_eq!(label_for_langid(0x081a), "SR");
        assert_eq!(label_for_langid(0x141a), "BS");
    }

    #[test]
    fn unknown_falls_back() {
        assert_eq!(label_for_langid(0x0000), UNKNOWN_LABEL);
        assert_eq!(label_for_langid(0x03ff), UNKNOWN_LABEL);
        assert_eq!(label_for_hkl(0), UNKNOWN_LABEL);
    }

    #[test]
    fn tooltip_sits_above_a_bottom_bar_and_below_a_top_bar() {
        let item = RECT { left: 100, top: 500, right: 140, bottom: 540 };
        // Centred on the module: (100 + 140 - 80) / 2 = 80.
        assert_eq!(tip_origin(item, false, 80, 24), (80, 500 - TIP_GAP - 24));
        assert_eq!(tip_origin(item, true, 80, 24), (80, 540 + TIP_GAP));
    }

    #[test]
    fn labels_are_two_uppercase_letters() {
        for id in 0u16..0x400 {
            let l = label_for_langid(id);
            assert!(
                l == UNKNOWN_LABEL || (l.len() == 2 && l.chars().all(|c| c.is_ascii_uppercase())),
                "{id:#x} -> {l}"
            );
        }
    }
}
