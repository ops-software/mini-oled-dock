//! Low-level mouse hook (WH_MOUSE_LL) that feeds `drag_hover`: the left button pressed, the pointer moving with it
//! held, the left button released. It replaces an OLE drop target, which the dock (always elevated) cannot get
//! while Explorer is not: UIPI blocks the drag, an LL hook is not subject to it.
//!
//! Same model as the keyboard hook (`hook`): a dedicated thread installs the hook and only pumps messages. The
//! callback does no I/O and no heavy work (LL hook timeout): it never swallows an event, drops the ones injected
//! by other programs, and forwards `WM_DOCK_MOUSE` to the dock window, where the UI thread runs the logic.
//!  * a left press and its release are always posted (release only if the press was seen);
//!  * moves are posted only while the left button is down, and coalesced: while one is pending the callback just
//!    stores the newest position, which the UI reads with `take_move`.
//!
//! If the hook cannot be installed the dock logs it and runs without the feature.

use std::sync::atomic::Ordering::Relaxed;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::Duration;

use windows::Win32::Foundation::{LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{
    GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_TIME_CRITICAL,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetMessageW, PeekMessageW, PostMessageW, PostThreadMessageW, SetWindowsHookExW,
    UnhookWindowsHookEx, HC_ACTION, HHOOK, LLMHF_INJECTED, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE, WH_MOUSE_LL,
    WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_QUIT,
};

use crate::msg::WM_DOCK_MOUSE;
use crate::{hwnd, log};

/// `wParam` of `WM_DOCK_MOUSE`.
const KIND_DOWN: usize = 1;
const KIND_MOVE: usize = 2;
const KIND_UP: usize = 3;

/// How long `stop` waits for the hook thread to remove the hook.
const STOP_WAIT: Duration = Duration::from_secs(2);

/// What the UI thread reads out of a `WM_DOCK_MOUSE`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MouseEvent {
    /// Left button pressed at this screen point.
    Down(POINT),
    /// The pointer moved with the left button down; read the newest point with `take_move`.
    Move,
    /// Left button released.
    Up,
}

/// The raw handle of the installed hook (0 = none). Touched by the hook thread only.
static HOOK_RAW: AtomicIsize = AtomicIsize::new(0);
/// The left button is down (as the callback saw it, injected events excepted).
static BUTTON_DOWN: AtomicBool = AtomicBool::new(false);
/// A `KIND_MOVE` post is on its way to the UI thread.
static MOVE_PENDING: AtomicBool = AtomicBool::new(false);
/// The newest pointer position seen with the button down, `pack`ed.
static LATEST: AtomicU32 = AtomicU32::new(0);

/// Screen point -> 32 bits (x low, y high, 16 bits each: screen coordinates, negative ones included, fit).
fn pack(p: POINT) -> u32 {
    (p.x as i16 as u16 as u32) | ((p.y as i16 as u16 as u32) << 16)
}

fn unpack(v: u32) -> POINT {
    POINT { x: (v & 0xFFFF) as u16 as i16 as i32, y: (v >> 16) as u16 as i16 as i32 }
}

/// Reads a `WM_DOCK_MOUSE` (`wparam`, `lparam`). None for a kind this module never posts.
pub fn decode(wparam: usize, lparam: isize) -> Option<MouseEvent> {
    match wparam {
        KIND_DOWN => Some(MouseEvent::Down(unpack(lparam as u32))),
        KIND_MOVE => Some(MouseEvent::Move),
        KIND_UP => Some(MouseEvent::Up),
        _ => None,
    }
}

/// UI thread, on a `MouseEvent::Move`: lets the callback post the next move and returns the newest position.
pub fn take_move() -> POINT {
    MOVE_PENDING.store(false, Relaxed);
    unpack(LATEST.load(Relaxed))
}

fn post(kind: usize, lparam: u32) -> bool {
    let h = hwnd();
    if h.0.is_null() {
        return false; // without this check PostMessageW(NULL) would post to the hook thread
    }
    // SAFETY: PostMessageW is thread-safe; if the window is gone it merely fails.
    unsafe { PostMessageW(Some(h), WM_DOCK_MOUSE, WPARAM(kind), LPARAM(lparam as isize)) }.is_ok()
}

unsafe extern "system" fn ll_mouse_proc(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        // SAFETY: for HC_ACTION in a WH_MOUSE_LL hook, lparam points to a valid MSLLHOOKSTRUCT.
        let m = unsafe { &*(lp.0 as *const MSLLHOOKSTRUCT) };
        if m.flags & LLMHF_INJECTED == 0 {
            match wp.0 as u32 {
                WM_LBUTTONDOWN => {
                    BUTTON_DOWN.store(true, Relaxed);
                    post(KIND_DOWN, pack(m.pt));
                }
                WM_MOUSEMOVE if BUTTON_DOWN.load(Relaxed) => {
                    LATEST.store(pack(m.pt), Relaxed);
                    if !MOVE_PENDING.swap(true, Relaxed) && !post(KIND_MOVE, 0) {
                        MOVE_PENDING.store(false, Relaxed);
                    }
                }
                WM_LBUTTONUP if BUTTON_DOWN.swap(false, Relaxed) => {
                    post(KIND_UP, 0);
                }
                _ => {}
            }
        }
    }
    // SAFETY: passes the event on unchanged; the hook never swallows a mouse event.
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

fn set_hook() -> Result<isize, String> {
    // SAFETY: no preconditions.
    let module = unsafe { GetModuleHandleW(None) }.map_err(|e| format!("GetModuleHandleW: {e}"))?;
    // SAFETY: the callback is `extern "system"` and lives for the whole process; thread id 0 = global. It must be
    // called from the `mouse-hook` thread, which is also the one serving the callback.
    let h = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(ll_mouse_proc), Some(module.into()), 0) }
        .map_err(|e| format!("SetWindowsHookExW: {e}"))?;
    Ok(h.0 as isize)
}

fn uninstall() {
    let raw = HOOK_RAW.swap(0, Relaxed);
    if raw == 0 {
        return;
    }
    // SAFETY: `raw` is the HHOOK returned by SetWindowsHookExW, removed once (swap) by the thread that installed it.
    match unsafe { UnhookWindowsHookEx(HHOOK(raw as *mut _)) } {
        Ok(()) => log!("mouse hook removed"),
        Err(e) => log!("mouse hook: UnhookWindowsHookEx failed: {e}"),
    }
}

/// The running hook thread.
pub struct MouseHook {
    tid: u32,
    done: Receiver<()>,
    join: JoinHandle<()>,
}

/// Starts the `mouse-hook` thread and waits for the installation result. Call it after the dock window exists
/// (the callback posts to `hwnd()`). On Err the caller logs and goes on without the feature.
pub fn start() -> Result<MouseHook, String> {
    let (ready_tx, ready_rx) = mpsc::channel::<Result<u32, String>>();
    let (done_tx, done_rx) = mpsc::channel::<()>();
    let join = std::thread::Builder::new()
        .name("mouse-hook".into())
        .spawn(move || thread_main(ready_tx, done_tx))
        .map_err(|e| format!("starting mouse hook thread: {e}"))?;
    match ready_rx.recv() {
        Ok(Ok(tid)) => Ok(MouseHook { tid, done: done_rx, join }),
        Ok(Err(e)) => {
            let _ = join.join();
            Err(e)
        }
        Err(_) => Err("the mouse hook thread ended before installing the hook".into()),
    }
}

/// Body of the thread: installs the hook and runs ONLY the message loop.
fn thread_main(ready: Sender<Result<u32, String>>, done: Sender<()>) {
    let mut msg = MSG::default();
    // SAFETY: `msg` is valid and writable. PM_NOREMOVE on an empty queue only creates the thread's message queue,
    // so the PostThreadMessageW(WM_QUIT) of `stop` cannot fail.
    let _ = unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE) };
    // The callback must answer within LowLevelHooksTimeout even with the CPU saturated.
    // SAFETY: GetCurrentThread returns an always-valid pseudo-handle.
    let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };
    match set_hook() {
        Ok(raw) => {
            HOOK_RAW.store(raw, Relaxed);
            log!("low-level mouse hook installed (dedicated thread)");
            // SAFETY: no preconditions.
            let _ = ready.send(Ok(unsafe { GetCurrentThreadId() }));
        }
        Err(e) => {
            let _ = ready.send(Err(e));
            let _ = done.send(());
            return;
        }
    }
    loop {
        // SAFETY: `msg` is valid and writable; filter None = all messages of the thread.
        if unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 <= 0 {
            break; // WM_QUIT (0) or error (-1)
        }
        // SAFETY: `msg` just filled by GetMessageW (the thread has no windows: forwarding is harmless).
        unsafe { DispatchMessageW(&msg) };
    }
    uninstall();
    BUTTON_DOWN.store(false, Relaxed);
    MOVE_PENDING.store(false, Relaxed);
    let _ = done.send(());
}

/// Removes the hook: asks the thread to quit and waits for it (bounded). Before the dock window is destroyed.
pub fn stop(h: MouseHook) {
    // SAFETY: PostThreadMessageW is thread-safe; if the thread already ended it merely fails.
    let _ = unsafe { PostThreadMessageW(h.tid, WM_QUIT, WPARAM(0), LPARAM(0)) };
    match h.done.recv_timeout(STOP_WAIT) {
        Ok(()) | Err(mpsc::RecvTimeoutError::Disconnected) => {
            let _ = h.join.join();
        }
        Err(mpsc::RecvTimeoutError::Timeout) => log!("mouse hook: the thread did not end in time"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pack_roundtrips_screen_points() {
        for (x, y) in [(0, 0), (1919, 1079), (-1920, 0), (0, -1080), (-1, -1), (32767, -32768), (3840, 2160)] {
            assert_eq!(unpack(pack(POINT { x, y })), POINT { x, y });
        }
    }

    #[test]
    fn decode_reads_the_three_kinds() {
        let p = POINT { x: -300, y: 420 };
        assert_eq!(decode(KIND_DOWN, pack(p) as isize), Some(MouseEvent::Down(p)));
        assert_eq!(decode(KIND_MOVE, 0), Some(MouseEvent::Move));
        assert_eq!(decode(KIND_UP, 0), Some(MouseEvent::Up));
        assert_eq!(decode(0, 0), None);
        assert_eq!(decode(99, 0), None);
    }

    #[test]
    fn take_move_returns_the_newest_point_and_rearms_the_post() {
        LATEST.store(pack(POINT { x: 10, y: 20 }), Relaxed);
        MOVE_PENDING.store(true, Relaxed);
        assert_eq!(take_move(), POINT { x: 10, y: 20 });
        assert!(!MOVE_PENDING.load(Relaxed));
    }
}
