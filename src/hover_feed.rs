//! UI-thread side of the drag hover: reads the `WM_DOCK_MOUSE` messages of the low-level mouse hook (`mouse_hook`),
//! feeds them to the `drag_hover` state machine (pure, tested) and runs the action it returns: a check timer while the
//! pointer rests on an app button, and the activation of that button's window once the dwell has elapsed.
//!
//! UI thread only. The hook callback does no work of its own; everything here runs in the message loop.

use std::cell::RefCell;

use windows::Win32::Foundation::{HWND, POINT, RECT};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{GetWindowRect, KillTimer, SetTimer};

use crate::drag_hover::{HoverAction, HoverState};
use crate::mouse_hook::{decode, take_move, MouseEvent};
use crate::{hwnd, log};

/// Timer id of the hover check (plain `SetTimer` with a callback: it needs no arm in `wnd_proc`).
const TIMER_DRAG_HOVER: usize = 45;
/// Period of the check while the pointer is on a button.
const CHECK_MS: u32 = 50;

thread_local! {
    static HOVER: RefCell<HoverState<usize>> = RefCell::new(HoverState::new());
}

/// true while the left button is physically down.
fn left_button_down() -> bool {
    // SAFETY: no preconditions; the high bit means "pressed".
    unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000 != 0 }
}

/// `r` contains `p` (right and bottom edges excluded, like `PtInRect`).
fn rect_contains(r: &RECT, p: POINT) -> bool {
    p.x >= r.left && p.x < r.right && p.y >= r.top && p.y < r.bottom
}

/// true if the screen point `p` is inside the bar window.
fn in_dock(p: POINT) -> bool {
    let mut r = RECT::default();
    // SAFETY: our own window; `r` is valid and writable.
    unsafe { GetWindowRect(hwnd(), &mut r) }.is_ok() && rect_contains(&r, p)
}

/// `WM_DOCK_MOUSE` (wParam, lParam as posted by the hook).
pub fn on_message(wp: usize, lp: isize) {
    let act = match decode(wp, lp) {
        Some(MouseEvent::Down(p)) => {
            let inside = in_dock(p);
            HOVER.with(|h| h.borrow_mut().press(inside))
        }
        Some(MouseEvent::Move) => {
            let target = crate::ui::drag_app_at(take_move());
            HOVER.with(|h| h.borrow_mut().over(target, crate::ui::tick_ms()))
        }
        Some(MouseEvent::Up) => HOVER.with(|h| h.borrow_mut().release()),
        None => return,
    };
    apply(act);
}

fn apply(act: HoverAction<usize>) {
    let h = hwnd();
    match act {
        HoverAction::None => {}
        // SAFETY: our own window and timer id; the callback only runs on this (UI) thread.
        HoverAction::Arm(_) => unsafe {
            if SetTimer(Some(h), TIMER_DRAG_HOVER, CHECK_MS, Some(on_timer)) == 0 {
                log!("drag hover: SetTimer failed");
            }
        },
        // SAFETY: as above; fails harmlessly if the timer does not exist.
        HoverAction::Disarm => {
            let _ = unsafe { KillTimer(Some(h), TIMER_DRAG_HOVER) };
        }
        HoverAction::Activate(i) => {
            // SAFETY: as above. The window comes to the front once per hover.
            let _ = unsafe { KillTimer(Some(h), TIMER_DRAG_HOVER) };
            crate::ui::drag_activate_app(i);
        }
    }
}

/// Dwell check. The release may have gone unseen (the hook's post can fail): the real button state decides.
unsafe extern "system" fn on_timer(_: HWND, _: u32, _: usize, _: u32) {
    let act = HOVER.with(|h| {
        let mut h = h.borrow_mut();
        if left_button_down() {
            h.tick(crate::ui::tick_ms())
        } else {
            h.release()
        }
    });
    apply(act);
}

/// Drops the hover state and its timer (before the window is destroyed).
pub fn stop() {
    let act = HOVER.with(|h| h.borrow_mut().release());
    apply(act);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_contains_excludes_right_and_bottom_edges() {
        let r = RECT { left: 100, top: 50, right: 300, bottom: 90 };
        assert!(rect_contains(&r, POINT { x: 100, y: 50 }));
        assert!(rect_contains(&r, POINT { x: 299, y: 89 }));
        assert!(!rect_contains(&r, POINT { x: 300, y: 60 }));
        assert!(!rect_contains(&r, POINT { x: 150, y: 90 }));
        assert!(!rect_contains(&r, POINT { x: 99, y: 60 }));
    }
}
