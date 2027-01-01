use super::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, GetCapture, ReleaseCapture, SetCapture,
};

#[link(name = "winmm")]
extern "system" {
    fn timeBeginPeriod(ms: u32) -> u32;
    fn timeEndPeriod(ms: u32) -> u32;
}

#[derive(Clone, Copy)]
struct Group {
    main: RECT,
    panel: RECT,
    anchor: POINT,
    last: POINT,
    native: bool,
    precision: bool,
}
thread_local! {
    static GROUP:Cell<Option<Group>>=const{Cell::new(None)};
    static CANDIDATE:Cell<Option<RECT>>=const{Cell::new(None)};
}
pub fn active() -> bool {
    GROUP.get().is_some()
}
pub fn native() -> bool {
    GROUP.get().is_some_and(|g| g.native)
}
unsafe fn down() -> bool {
    GetAsyncKeyState(1) < 0
}
unsafe fn foreground(o: HWND, h: HWND) -> bool {
    let fg = GetForegroundWindow();
    fg == o || fg == h
}
unsafe fn eligible(o: HWND, h: HWND) -> bool {
    !o.is_null()
        && IsWindowVisible(o) != 0
        && IsWindowVisible(h) != 0
        && IsIconic(o) == 0
        && IsZoomed(o) == 0
}
unsafe fn snapshot(o: HWND, h: HWND, anchor: POINT, native: bool) -> Option<Group> {
    let (mut main, mut panel) = (RECT::default(), RECT::default());
    if !eligible(o, h) || GetWindowRect(o, &mut main) == 0 || GetWindowRect(h, &mut panel) == 0 {
        return None;
    }
    Some(Group {
        main,
        panel,
        anchor,
        last: anchor,
        native,
        precision: false,
    })
}
pub unsafe fn start(o: HWND, h: HWND, pt: POINT) -> bool {
    if active() || GetAsyncKeyState(16) < 0 {
        return false;
    }
    let Some(g) = snapshot(o, h, pt, false) else {
        return false;
    };
    SetCapture(h);
    if GetCapture() != h {
        return false;
    }
    GROUP.set(Some(g));
    true
}
// Only take over a real title-bar translation, never a resize, snap restore,
// keyboard move, or Shift-drag. Leave the native loop alone if uncertain.
pub unsafe fn consider(o: HWND, h: HWND, event: u32) {
    if event == EVENT_SYSTEM_MOVESIZESTART {
        CANDIDATE.set(None);
        if !eligible(o, h) || !foreground(o, h) || !down() || GetAsyncKeyState(16) < 0 {
            return;
        }
        let mut pt = POINT::default();
        let mut r = RECT::default();
        if GetCursorPos(&mut pt) == 0 || GetWindowRect(o, &mut r) == 0 {
            return;
        }
        let dpi = GetDpiForWindow(o) as i32;
        if pt.x >= r.left && pt.x < r.right && pt.y >= r.top && pt.y < r.top + 48 * dpi / 96 {
            CANDIDATE.set(Some(r));
        }
        return;
    }
    if event != EVENT_OBJECT_LOCATIONCHANGE {
        CANDIDATE.set(None);
        return;
    }
    let Some(first) = CANDIDATE.take() else {
        return;
    };
    let mut pt = POINT::default();
    if GetCursorPos(&mut pt) == 0 || !down() || !foreground(o, h) || GetAsyncKeyState(16) < 0 {
        return;
    }
    let Some(mut g) = snapshot(o, h, pt, true) else {
        return;
    };
    match translation(first, g.main) {
        None => return,
        Some((0, 0)) => {
            CANDIDATE.set(Some(first));
            return;
        }
        _ => {}
    }
    let mut gui = GUITHREADINFO::default();
    gui.cbSize = std::mem::size_of::<GUITHREADINFO>() as _;
    let tid = GetWindowThreadProcessId(o, nil());
    if GetGUIThreadInfo(tid, &mut gui) == 0
        || gui.hwndMoveSize != o
        || gui.flags & GUI_INMOVESIZE == 0
    {
        return;
    }
    // Only the external, right-docked panel needs paired dragging.
    if g.panel.left < g.main.right - (g.panel.right - g.panel.left) / 2 {
        return;
    }
    // Anchor both surfaces to the current owner, even when the panel is a frame behind.
    let f = content_frame(o, g.main, ((GetDpiForWindow(o) + 48) / 96) as i32);
    g.panel.left = f.right + GAP_PX;
    g.panel.top = f.top;
    if SendMessageTimeoutW(
        o,
        WM_CANCELMODE,
        0,
        0,
        SMTO_ABORTIFHUNG | SMTO_BLOCK,
        60,
        nil(),
    ) == 0
    {
        return;
    }
    if !down() || !foreground(o, h) || !eligible(o, h) {
        return;
    }
    if !place(o, h, g, pt) {
        return;
    }
    g.precision = timeBeginPeriod(1) == 0;
    GROUP.set(Some(g));
}
unsafe fn place(o: HWND, h: HWND, g: Group, pt: POINT) -> bool {
    let dx = pt.x - g.anchor.x;
    let dy = pt.y - g.anchor.y;
    let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
    let mut batch = BeginDeferWindowPos(2);
    for (window, r) in [(o, g.main), (h, g.panel)] {
        if batch.is_null() {
            return false;
        }
        batch = DeferWindowPos(batch, window, nil(), r.left + dx, r.top + dy, 0, 0, flags);
    }
    !batch.is_null() && EndDeferWindowPos(batch) != 0
}
pub unsafe fn step(o: HWND, h: HWND, pt: POINT) {
    let Some(mut g) = GROUP.get() else { return };
    if g.last.x == pt.x && g.last.y == pt.y {
        return;
    }
    if !eligible(o, h) || !place(o, h, g, pt) {
        stop(h);
        return;
    }
    g.last = pt;
    if active() {
        GROUP.set(Some(g));
    }
}
pub unsafe fn poll(o: HWND, h: HWND) {
    let mut pt = POINT::default();
    if !foreground(o, h)
        || !eligible(o, h)
        || GetAsyncKeyState(27) < 0
        || GetCursorPos(&mut pt) == 0
    {
        stop(h);
        return;
    }
    step(o, h, pt);
    if !down() {
        stop(h);
    }
}
pub unsafe fn stop(h: HWND) {
    if let Some(g) = GROUP.take() {
        if g.precision {
            timeEndPeriod(1);
        }
        if !g.native && GetCapture() == h {
            ReleaseCapture();
        }
        finish_motion(h);
        PostMessageW(h, RELAYOUT, 0, 0);
    }
}

fn translation(a: RECT, b: RECT) -> Option<(i32, i32)> {
    let delta = (b.left - a.left, b.top - a.top);
    (delta == (b.right - a.right, b.bottom - a.bottom)).then_some(delta)
}

#[test]
fn only_pure_motion_is_grouped() {
    let r = RECT {
        left: 40,
        top: 20,
        right: 940,
        bottom: 720,
    };
    assert_eq!(translation(r, r), Some((0, 0)));
    for dx in [-320, -42, 42, 320] {
        let moved = RECT {
            left: r.left + dx,
            right: r.right + dx,
            top: r.top + 5,
            bottom: r.bottom + 5,
        };
        assert_eq!(translation(r, moved), Some((dx, 5)));
        assert_eq!(
            translation(
                r,
                RECT {
                    bottom: moved.bottom + 1,
                    ..moved
                }
            ),
            None
        );
        assert_eq!(
            translation(
                r,
                RECT {
                    right: moved.right - 1,
                    ..moved
                }
            ),
            None
        );
    }
}
