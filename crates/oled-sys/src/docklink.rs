//! The dock's window as the suite apps reach it: whether a dock runs, and a request that it open its Settings on a page
//! (the apps' "accent colour" item opens Appearance). Posts only: never SendMessage and never a wait, so a dock that
//! hangs never holds an app. The numbers repeat the dock's own (its msg.rs; a dock test pins them to these).
//!
//! The dock is the first top-level window of the dock's class whose process runs the dock.exe beside this exe (the
//! same file, `ident::same_image`): a window another program registered under that common class name is never posted
//! to, and an app that is not part of an installed suite finds no dock.

use std::path::Path;

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, FindWindowExW, GetWindowThreadProcessId, PostMessageW, WM_APP,
};

/// The class of the dock's bar window.
pub const DOCK_WINDOW_CLASS: &str = "DockWindow";
/// The dock's image, beside the apps in an installed suite.
pub const DOCK_EXE: &str = "dock.exe";
/// To the dock window: open the Settings window, or bring the open one to the front. wParam = a page value, lParam = 0.
pub const WM_DOCK_OPEN_SETTINGS: u32 = WM_APP + 40;
/// wParam of `WM_DOCK_OPEN_SETTINGS`: Settings as it opens by itself.
pub const SETTINGS_PAGE_AS_IT_IS: usize = 0;
/// wParam of `WM_DOCK_OPEN_SETTINGS`: the Launcher page.
pub const SETTINGS_PAGE_LAUNCHER: usize = 1;
/// wParam of `WM_DOCK_OPEN_SETTINGS`: the Appearance page.
pub const SETTINGS_PAGE_APPEARANCE: usize = 2;

/// Windows of the dock's class looked at, at most (another program's windows of that name come first in Z order).
const MAX_WINDOWS: usize = 8;

/// A page of the dock's Settings window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsPage {
    AsItIs,
    Launcher,
    Appearance,
}

impl SettingsPage {
    /// The wParam that names this page.
    pub const fn wparam(self) -> usize {
        match self {
            SettingsPage::AsItIs => SETTINGS_PAGE_AS_IT_IS,
            SettingsPage::Launcher => SETTINGS_PAGE_LAUNCHER,
            SettingsPage::Appearance => SETTINGS_PAGE_APPEARANCE,
        }
    }
}

/// True when the dock of this suite runs. A few system calls and no wait: for a menu being opened, not for every frame.
pub fn dock_running() -> bool {
    dock_window().is_some()
}

/// Asks the dock of this suite to open its Settings on `page`, and lets it come to the front. True once the request is
/// posted; false without a dock or when the post fails. The dock answers on its own thread later.
pub fn open_dock_settings(page: SettingsPage) -> bool {
    dock_window().is_some_and(|(hwnd, pid)| post_open(hwnd, pid, page))
}

/// The dock window and its process id: the dock.exe beside this exe.
fn dock_window() -> Option<(HWND, u32)> {
    let image = std::env::current_exe().ok()?.with_file_name(DOCK_EXE);
    find_window(DOCK_WINDOW_CLASS, &image)
}

/// The first top-level window of `class` whose process runs `image`, with that process's id.
fn find_window(class: &str, image: &Path) -> Option<(HWND, u32)> {
    let class = HSTRING::from(class);
    let mut prev: Option<HWND> = None;
    for _ in 0..MAX_WINDOWS {
        // SAFETY: `class` is NUL-terminated and lives for the call; `prev` is a window found by the previous call.
        let Ok(hwnd) = (unsafe { FindWindowExW(None, prev, &class, PCWSTR::null()) }) else { break };
        prev = Some(hwnd);
        let mut pid = 0u32;
        // SAFETY: `pid` is writable; a window that is gone gives 0.
        unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
        if pid != 0 && crate::pipe::image_of_pid(pid).is_some_and(|own| crate::ident::same_image(&own, image)) {
            return Some((hwnd, pid));
        }
    }
    None
}

/// Lets process `pid` take the foreground (this app is in front when its menu item is chosen) and posts the request.
fn post_open(hwnd: HWND, pid: u32, page: SettingsPage) -> bool {
    // SAFETY: plain call; refused (and ignored) when this process may not give the foreground away.
    let _ = unsafe { AllowSetForegroundWindow(pid) };
    // SAFETY: posting to a window by handle; nothing is passed by pointer. A window that is gone fails the post.
    unsafe { PostMessageW(Some(hwnd), WM_DOCK_OPEN_SETTINGS, WPARAM(page.wparam()), LPARAM(0)) }.is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::LRESULT;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, PeekMessageW, UnregisterClassW, MSG, PM_REMOVE,
        WINDOW_EX_STYLE, WS_POPUP,
    };

    #[test]
    fn the_numbers() {
        assert_eq!(WM_DOCK_OPEN_SETTINGS, 0x8000 + 40);
        assert_eq!(DOCK_WINDOW_CLASS, "DockWindow");
        assert_eq!(DOCK_EXE, "dock.exe");
        let pages = [SettingsPage::AsItIs, SettingsPage::Launcher, SettingsPage::Appearance];
        assert_eq!(pages.map(SettingsPage::wparam), [0, 1, 2]);
    }

    /// WNDCLASSW (winuser.h), declared here: the windows crate puts it behind its GDI feature.
    #[repr(C)]
    struct WndClass {
        style: u32,
        wnd_proc: Option<unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT>,
        cls_extra: i32,
        wnd_extra: i32,
        instance: *mut std::ffi::c_void,
        icon: *mut std::ffi::c_void,
        cursor: *mut std::ffi::c_void,
        background: *mut std::ffi::c_void,
        menu_name: *const u16,
        class_name: *const u16,
    }

    #[link(name = "user32")]
    extern "system" {
        fn RegisterClassW(wc: *const WndClass) -> u16;
    }

    unsafe extern "system" fn window_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        // SAFETY: the arguments Windows passed to this window procedure.
        unsafe { DefWindowProcW(h, m, w, l) }
    }

    /// A hidden top-level window of this test (a class with a random name, never shown, never focused) stands in for
    /// the dock: it is found only for the image its process runs, and the request lands in its queue with the page.
    #[test]
    fn finds_only_the_dock_image_and_posts_the_page() {
        let class_name = format!("OledDockLinkTest{}", crate::pipe::nonce());
        let class = HSTRING::from(class_name.as_str());
        let null = std::ptr::null_mut();
        let wc = WndClass {
            style: 0,
            wnd_proc: Some(window_proc),
            cls_extra: 0,
            wnd_extra: 0,
            instance: null,
            icon: null,
            cursor: null,
            background: null,
            menu_name: std::ptr::null(),
            class_name: class.as_ptr(),
        };
        // SAFETY: `wc` is a WNDCLASSW and the class name it points to lives for the call.
        assert_ne!(unsafe { RegisterClassW(&wc) }, 0);
        // SAFETY: a registered class; WS_POPUP without WS_VISIBLE is never shown; no parameters by pointer.
        let hwnd = unsafe {
            CreateWindowExW(WINDOW_EX_STYLE(0), &class, PCWSTR::null(), WS_POPUP, 0, 0, 0, 0, None, None, None, None)
        }
        .unwrap();
        let exe = std::env::current_exe().unwrap();
        let found = find_window(&class_name, &exe);
        let elsewhere = find_window(&class_name, &exe.with_file_name(DOCK_EXE));
        let unknown = find_window(&format!("{class_name}x"), &exe);
        let posted = found.is_some_and(|(h, pid)| post_open(h, pid, SettingsPage::Appearance));
        let mut m = MSG::default();
        // SAFETY: `m` is writable; the window is this thread's.
        let got = unsafe { PeekMessageW(&mut m, Some(hwnd), WM_DOCK_OPEN_SETTINGS, WM_DOCK_OPEN_SETTINGS, PM_REMOVE) }
            .as_bool()
            .then_some((m.wParam.0, m.lParam.0));
        // SAFETY: this thread's window and class, destroyed once.
        unsafe {
            let _ = DestroyWindow(hwnd);
            let _ = UnregisterClassW(&class, None);
        }
        let gone = post_open(hwnd, std::process::id(), SettingsPage::Launcher);
        assert_eq!(found, Some((hwnd, std::process::id())));
        assert_eq!(elsewhere, None, "a window whose process runs another image is not the dock");
        assert_eq!(unknown, None);
        assert!(posted);
        assert_eq!(got, Some((SETTINGS_PAGE_APPEARANCE, 0)));
        assert!(!gone, "a window that is gone takes no post");
    }

    /// A test exe has no dock.exe beside it, so no dock is found and nothing is posted (the dock on this PC included).
    #[test]
    fn no_dock_beside_a_test() {
        let beside = std::env::current_exe().unwrap().with_file_name(DOCK_EXE);
        if beside.exists() {
            return;
        }
        assert!(!dock_running());
        assert!(!open_dock_settings(SettingsPage::Appearance));
    }
}
