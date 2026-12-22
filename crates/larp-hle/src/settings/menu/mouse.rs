//! The pointer on the menu: its tabs, rows, arrows and tracks. Nothing is
//! captured and the cursor is left alone; the primary button is only read
//! while the menu is open.

use windows_sys::Win32::Foundation::{POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::ScreenToClient;
use windows_sys::Win32::UI::WindowsAndMessaging as wm;

use larp_gpu::overlay::sheet::{Hit, along, hit};

use super::{CONFIRM, State, act_on, commit, entries, mnk, select, set_part, step, view_top};

#[derive(Default)]
pub(super) struct Mouse {
    /// The button was up since the menu opened: a press from before the
    /// menu does nothing in it.
    ready: bool,
    down: bool,
    /// The row in view whose track is held.
    drag: Option<usize>,
}

/// The pointer in parts of the client area, while this process has the focus.
fn cursor() -> Option<[f32; 2]> {
    let mut pid = 0;
    let mut point = POINT::default();
    let mut rect = RECT::default();
    // SAFETY: query only the foreground client of this process. All output
    // pointers refer to stack storage valid for the duration of each call.
    unsafe {
        let hwnd = wm::GetForegroundWindow();
        if hwnd.is_null()
            || wm::GetWindowThreadProcessId(hwnd, &mut pid) == 0
            || pid != std::process::id()
            || wm::GetClientRect(hwnd, &mut rect) == 0
            || rect.right <= 0
            || rect.bottom <= 0
            || wm::GetCursorPos(&mut point) == 0
            || ScreenToClient(hwnd, &mut point) == 0
        {
            return None;
        }
    }
    Some([point.x as f32 / rect.right as f32, point.y as f32 / rect.bottom as f32])
}

/// Reads the pointer; whether the menu changed.
pub(super) fn poll(s: &mut State) -> bool {
    // Without the keyboard and mouse the cursor stays hidden in the game.
    if !mnk::enabled() {
        return false;
    }
    // Read the held bit of the primary button, never the press latch.
    let down = mnk::os_button_down(1);
    let mouse = &mut s.menu.mouse;
    let pressed = down && !mouse.down && mouse.ready;
    mouse.down = down;
    mouse.ready |= !down;
    if !down {
        return mouse.drag.take().is_some();
    }
    if let Some(slot) = mouse.drag {
        return cursor().and_then(|[x, _]| along(slot, x)).is_some_and(|part| set_part(s, part));
    }
    if !pressed {
        return false;
    }
    let Some(on) = cursor().and_then(hit) else { return false };
    press(s, on);
    true
}

/// A press on `on`, whose row counts from the first in view.
pub(super) fn press(s: &mut State, on: Hit) {
    let row = |s: &State, slot: usize| (view_top(s) + slot).min(entries(s).len().saturating_sub(1));
    match on {
        Hit::Tab(page) => {
            commit(s);
            s.menu.to_page(page);
        }
        Hit::Back => {
            commit(s);
            s.menu.group = None;
        }
        Hit::Row(slot) => {
            let at = row(s, slot);
            select(s, at);
            if entries(s).get(at).is_some_and(|e| !e.has_values()) {
                act_on(s, CONFIRM);
            }
        }
        Hit::Less(slot) | Hit::More(slot) => {
            let at = row(s, slot);
            select(s, at);
            step(s, if matches!(on, Hit::More(_)) { 1 } else { -1 });
        }
        Hit::Track(slot, part) => {
            let at = row(s, slot);
            select(s, at);
            s.menu.mouse.drag = Some(slot);
            set_part(s, part);
        }
    }
}
