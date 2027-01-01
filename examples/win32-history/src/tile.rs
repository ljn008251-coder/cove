use super::*;

#[derive(Clone, Copy)]
pub struct Split {
    original: WINDOWPLACEMENT,
    placed: RECT,
    work: RECT,
    requested: i32,
}
fn close(a: RECT, b: RECT) -> bool {
    [
        (a.left, b.left),
        (a.right, b.right),
        (a.top, b.top),
        (a.bottom, b.bottom),
    ]
    .iter()
    .all(|(x, y)| (x - y).abs() <= 2)
}
unsafe fn monitor(h: HWND) -> Option<MONITORINFO> {
    let mut m = MONITORINFO::default();
    m.cbSize = std::mem::size_of::<MONITORINFO>() as _;
    (GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut m) != 0).then_some(m)
}
fn available(work: RECT, requested: i32, min_main: i32) -> i32 {
    let total = (work.right - work.left).max(1);
    requested.min((total - min_main).max(total / 4)).max(1)
}
unsafe fn normal(h: HWND, mut wp: WINDOWPLACEMENT) -> bool {
    wp.showCmd = SW_SHOWNOACTIVATE as _;
    wp.flags = 0;
    SetWindowPlacement(h, &wp) != 0 && IsZoomed(h) == 0
}
impl App {
    // MyGo always expands the client area to rcWork while WS_MAXIMIZE is set.
    // Tile a restored window instead. Never change system-wide work area.
    pub unsafe fn tile(&self, r: &mut RECT, desired: i32, edge: i32) -> i32 {
        let o = self.owner;
        let Some(m) = monitor(o) else { return desired };
        let work = m.rcWork;
        let width = available(work, desired, self.dp(680));
        let state = self.split.get();
        let original = if IsZoomed(o) != 0 {
            if let Some(prev) = state {
                // A second maximize on the tiled window toggles back to the saved size.
                self.split.set(None);
                normal(o, prev.original);
                GetWindowRect(o, r);
                return desired;
            }
            let mut saved = WINDOWPLACEMENT::default();
            saved.length = std::mem::size_of::<WINDOWPLACEMENT>() as _;
            if GetWindowPlacement(o, &mut saved) == 0 {
                return desired;
            }
            let mut wp = saved;
            let dx = m.rcMonitor.left - work.left;
            let dy = m.rcMonitor.top - work.top;
            wp.rcNormalPosition = RECT {
                left: work.left + dx,
                top: work.top + dy,
                right: work.right - width + dx,
                bottom: work.bottom + dy,
            };
            if !normal(o, wp) {
                return desired;
            }
            GetWindowRect(o, r);
            saved
        } else if let Some(prev) = state {
            if !close(*r, prev.placed) && close(prev.work, work) && self.sizing.get().is_none() {
                let f = content_frame(o, *r, edge);
                if (f.top - work.top).abs() <= 3
                    && (f.bottom - work.bottom).abs() <= 3
                    && (f.left - work.left).abs() <= 4
                {
                    // A restored tiled window can be adjusted slightly by the shell.
                } else {
                    self.split.set(None);
                    return desired;
                }
            }
            if close(*r, prev.placed) && close(prev.work, work) && prev.requested == desired {
                return (work.right - content_frame(o, *r, edge).right).max(1);
            }
            prev.original
        } else {
            return desired;
        };
        let frame = content_frame(o, *r, edge);
        let left = work.left - (frame.left - r.left - edge).max(0);
        let top = work.top - (frame.top - r.top);
        let right = work.right - width + (r.right - frame.right);
        let bottom = work.bottom + (r.bottom - frame.bottom);
        if SetWindowPos(
            o,
            nil(),
            left,
            top,
            right - left,
            bottom - top,
            SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE,
        ) == 0
        {
            self.split.set(None);
            return desired;
        }
        GetWindowRect(o, r);
        self.split.set(Some(Split {
            original,
            placed: *r,
            work,
            requested: desired,
        }));
        (work.right - content_frame(o, *r, edge).right).max(1)
    }
    pub unsafe fn release_tile(&self) {
        let Some(s) = self.split.take() else { return };
        let o = self.owner;
        if IsWindow(o) == 0 || IsWindowVisible(o) == 0 {
            return;
        }
        let mut r = RECT::default();
        GetWindowRect(o, &mut r);
        let mut wp = s.original;
        if IsIconic(o) != 0 {
            wp.flags |= WPF_RESTORETOMAXIMIZED;
            wp.showCmd = SW_SHOWMINNOACTIVE as _;
        } else if !close(r, s.placed) {
            return;
        }
        SetWindowPlacement(o, &wp);
    }
}
#[test]
fn reserve_space() {
    let work = RECT {
        left: -2560,
        top: 0,
        right: 0,
        bottom: 1528,
    };
    assert_eq!(available(work, 531, 1020), 531);
    assert_eq!(available(work, 681, 1020), 681);
    assert_eq!(available(work, 2000, 1020), 1540);
}
