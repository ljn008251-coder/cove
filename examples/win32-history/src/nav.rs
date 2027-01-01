use super::*;
use panel::color;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;

// Match the dimensions and zoom used by Cove's renderNavRail and ui.Split.
#[derive(Default)]
pub(super) struct Navigation {
    history: RailButton,
    workspace: RailButton,
    font_size: i32,
    sidebar_width: f32,
}

impl Navigation {
    pub fn configure(&mut self, prefs: &V) {
        self.font_size = prefs["font_size"].as_i64().unwrap_or(14).clamp(11, 18) as i32;
        self.sidebar_width = prefs["sidebar"]["width"]
            .as_f64()
            .filter(|x| *x > 0.)
            .unwrap_or(260.) as f32;
    }

    pub unsafe fn create(&mut self, owner: HWND, panel: HWND) {
        self.history.create(owner, panel, false);
        self.workspace.create(owner, panel, true);
    }

    pub fn attached(&self) -> bool {
        !self.history.window.is_null()
    }

    pub unsafe fn track(&mut self, msg: &MSG) {
        self.history.track(msg);
        self.workspace.track(msg);
    }

    pub unsafe fn redraw(&self) {
        self.history.redraw();
        self.workspace.redraw();
    }

    pub unsafe fn hide(&self) {
        self.history.hide();
        self.workspace.hide();
    }

    unsafe fn scale(&self, owner: HWND) -> f32 {
        GetDpiForWindow(owner) as f32 / 96.0 * self.font_size as f32 / 13.0
    }

    // Route the workspace selection to Cove's own control, including when
    // history was opened from another page or with the native sidebar folded.
    unsafe fn click(&self, owner: HWND, x: f32, y: f32) {
        let surface = FindWindowExW(owner, nil(), w("MyGoSurface").as_ptr(), nil());
        if surface.is_null() || IsWindowVisible(surface) == 0 {
            return;
        }
        let scale = self.scale(owner);
        let pos = (x * scale).round() as isize | (((y * scale).round() as isize) << 16);
        PostMessageW(surface, WM_LBUTTONDOWN, 1, pos);
        PostMessageW(surface, WM_LBUTTONUP, 0, pos);
    }

    pub unsafe fn select_workspace(&self, owner: HWND) {
        self.click(owner, 24., 64.);
    }

    // The native title bar is drawn on one MyGo surface. The persisted
    // "hidden" value can lag behind it. Only click the show-sidebar icon
    // when its three neutral vertical strokes are actually present. The
    // coloured Cove logo at the same position is a window drag handle.
    pub unsafe fn ensure_sidebar(&self, owner: HWND) {
        let scale = self.scale(owner);
        let mut pt = POINT {
            x: (61. * scale).round() as i32,
            y: (20. * scale).round() as i32,
        };
        let surface = FindWindowExW(owner, nil(), w("MyGoSurface").as_ptr(), nil());
        if surface.is_null()
            || ClientToScreen(surface, &mut pt) == 0
            || WindowFromPoint(pt) != surface
        {
            return;
        }
        let width = (18. * scale).round() as i32;
        if WindowFromPoint(POINT {
            x: pt.x + width - 1,
            y: pt.y,
        }) != surface
        {
            return;
        }
        let screen = GetDC(nil());
        if screen.is_null() {
            return;
        }
        let dc = CreateCompatibleDC(screen);
        let bmp = CreateCompatibleBitmap(screen, width, 1);
        let old = SelectObject(dc, bmp);
        let copied = BitBlt(dc, 0, 0, width, 1, screen, pt.x, pt.y, SRCCOPY) != 0;
        ReleaseDC(nil(), screen);
        let folded = copied && is_sidebar_icon((0..width).map(|x| GetPixel(dc, x, 0)));
        SelectObject(dc, old);
        DeleteObject(bmp);
        DeleteDC(dc);
        if folded {
            self.click(owner, 70., 20.);
        }
    }

    pub unsafe fn other_page_clicked(&self, owner: HWND) -> bool {
        let mut pt = POINT::default();
        let mut client = RECT::default();
        if GetCursorPos(&mut pt) == 0
            || ScreenToClient(owner, &mut pt) == 0
            || GetClientRect(owner, &mut client) == 0
        {
            return false;
        }
        let scale = self.scale(owner);
        let y = pt.y as f32 / scale;
        let bottom = (client.bottom - pt.y) as f32 / scale;
        let x = pt.x as f32 / scale;
        let collapse =
            (x - (48. + self.sidebar_width - 22.)).abs() <= 14.0 && (6.0..34.0).contains(&y);
        collapse
            || (7.0..41.0).contains(&x)
                && ((1..=3).any(|slot| (47.0..81.0).contains(&(y - slot as f32 * 41.0)))
                    || (12.0..46.0).contains(&bottom))
    }

    pub unsafe fn position(&self, owner: HWND, history: bool) {
        if !self.attached() || IsIconic(owner) != 0 || IsWindowVisible(owner) == 0 {
            return;
        }
        let mut origin = POINT::default();
        if ClientToScreen(owner, &mut origin) == 0 {
            return;
        }
        let scale = self.scale(owner);
        self.history.position(origin, scale, 4);
        if history {
            self.workspace.position(origin, scale, 0);
        } else {
            self.workspace.hide();
        }
    }

    pub unsafe fn bounds(&self, owner: HWND) -> Option<RECT> {
        let mut client = RECT::default();
        let mut origin = POINT::default();
        if GetClientRect(owner, &mut client) == 0 || ClientToScreen(owner, &mut origin) == 0 {
            return None;
        }
        Some(self.sidebar_rect(origin, client, self.scale(owner)))
    }

    fn sidebar_rect(&self, origin: POINT, client: RECT, scale: f32) -> RECT {
        let px = |n: f32| (n * scale).round() as i32;
        let width = px(48.0 + self.sidebar_width).min(client.right - px(40.0));
        RECT {
            left: origin.x + px(48.0),
            top: origin.y + px(40.0),
            right: origin.x + width,
            bottom: origin.y + client.bottom,
        }
    }
}

fn is_sidebar_icon(mut pixels: impl Iterator<Item = u32>) -> bool {
    let Some(bg) = pixels.next() else {
        return false;
    };
    let mut bars = 0;
    let mut prev = false;
    for c in pixels {
        if c == u32::MAX
            || (c & 255).abs_diff((c >> 16) & 255) > 10
            || (c & 255).abs_diff((c >> 8) & 255) > 10
        {
            return false;
        }
        let ink = (c & 255).abs_diff(bg & 255) > 35;
        if ink && !prev {
            bars += 1;
        }
        prev = ink;
    }
    bars == 3 && !prev
}

#[test]
fn only_expand_a_visible_sidebar_control() {
    for (bg, ink) in [(0x0e0e0e, 0x8c8c8c), (0xf8f8f8, 0x747474)] {
        assert!(is_sidebar_icon(
            [bg, bg, ink, ink, bg, ink, bg, bg, ink, bg].into_iter()
        ));
        assert!(!is_sidebar_icon(
            [bg, ink, bg, 0xd1cd30, bg, ink, bg].into_iter()
        ));
        assert!(!is_sidebar_icon([bg; 10].into_iter()));
    }
}

#[test]
fn history_follows_workspace_split() {
    let mut nav = Navigation::default();
    let client = RECT {
        right: 1600,
        bottom: 950,
        ..Default::default()
    };
    let origin = POINT { x: -1700, y: 52 };
    for (font, width, dpi) in [(14, 260, 144), (13, 300, 96), (16, 320, 192)] {
        nav.configure(&serde_json::json!({"font_size":font, "sidebar":{"width":width}}));
        let scale = dpi as f32 / 96.0 * nav.font_size as f32 / 13.0;
        let area = nav.sidebar_rect(origin, client, scale);
        assert_eq!(area.left, origin.x + (48.0 * scale).round() as i32);
        assert_eq!(
            area.right,
            origin.x + ((48 + width) as f32 * scale).round() as i32
        );
        assert_eq!(area.top, origin.y + (40.0 * scale).round() as i32);
        assert_eq!(area.bottom, origin.y + client.bottom);
    }
}

#[derive(Default)]
struct RailButton {
    window: HWND,
    button: HWND,
    tooltip: HWND,
    hovered: bool,
}

impl RailButton {
    unsafe fn create(&mut self, owner: HWND, panel: HWND, workspace: bool) {
        if owner.is_null() {
            return;
        }
        let inst = GetModuleHandleW(nil());
        let class = w(if workspace {
            "CoveHistoryBack"
        } else {
            "CoveHistoryNav"
        });
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(nav_proc),
            hInstance: inst,
            hCursor: LoadCursorW(nil(), IDC_HAND),
            lpszClassName: class.as_ptr(),
            ..Default::default()
        });
        self.window = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class.as_ptr(),
            nil(),
            WS_POPUP | WS_CLIPCHILDREN,
            0,
            0,
            0,
            0,
            owner,
            nil(),
            inst,
            nil(),
        );
        if self.window.is_null() {
            return;
        }
        disable_transition(self.window, 1);
        SetWindowLongPtrW(self.window, GWLP_USERDATA, panel as _);
        let label = w(if workspace { "会话" } else { "历史会话" });
        self.button = CreateWindowExW(
            0,
            w("BUTTON").as_ptr(),
            label.as_ptr(),
            WS_CHILD | WS_VISIBLE | WS_TABSTOP | BS_OWNERDRAW as u32,
            0,
            0,
            0,
            0,
            self.window,
            if workspace { 2 as _ } else { 1 as _ },
            inst,
            nil(),
        );
        if self.button.is_null() {
            DestroyWindow(self.window);
            self.window = nil();
            return;
        }
        let hint = w("CoveHistoryHint");
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: Some(hint_proc),
            hInstance: inst,
            lpszClassName: hint.as_ptr(),
            ..Default::default()
        });
        self.tooltip = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT,
            hint.as_ptr(),
            label.as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            self.window,
            nil(),
            inst,
            nil(),
        );
        disable_transition(self.tooltip, 1);
    }

    pub unsafe fn redraw(&self) {
        if !self.button.is_null() {
            InvalidateRect(self.button, nil(), 0);
        }
        if !self.tooltip.is_null() && IsWindowVisible(self.tooltip) != 0 {
            ShowWindow(self.tooltip, SW_HIDE);
        }
    }

    pub unsafe fn hide(&self) {
        if !self.window.is_null() {
            ShowWindow(self.window, SW_HIDE);
        }
    }

    unsafe fn position(&self, origin: POINT, scale: f32, slot: i32) {
        if self.window.is_null() {
            return;
        }
        let px = |n: i32| (n as f32 * scale).round() as i32;
        let size = px(34);
        let x = origin.x + px(7);
        let y = origin.y + px(40 + 7 + slot * (34 + 7));
        let mut previous = RECT::default();
        GetWindowRect(self.window, &mut previous);
        if previous.left == x
            && previous.top == y
            && previous.right - x == size
            && IsWindowVisible(self.window) != 0
        {
            return;
        }
        SetWindowPos(
            self.window,
            nil(),
            x,
            y,
            size,
            size,
            SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_SHOWWINDOW,
        );
        if previous.right - previous.left != size {
            MoveWindow(self.button, 0, 0, size, size, 1);
        }
        if IsWindowVisible(self.tooltip) != 0 {
            ShowWindow(self.tooltip, SW_HIDE);
        }
    }

    unsafe fn show_hint(&self) {
        let mut mouse = POINT::default();
        GetCursorPos(&mut mouse);
        if self.tooltip.is_null() || WindowFromPoint(mouse) != self.button {
            return;
        }
        let mut r = RECT::default();
        GetWindowRect(self.button, &mut r);
        let px = |n| (n * (r.right - r.left) + 17) / 34;
        let (width, height) = (
            px(if GetDlgCtrlID(self.button) == 2 {
                40
            } else {
                64
            }),
            px(24),
        );
        let mask = dock_region(width, height, px(5));
        if !mask.is_null() && SetWindowRgn(self.tooltip, mask, 0) == 0 {
            DeleteObject(mask);
        }
        SetWindowPos(
            self.tooltip,
            HWND_TOP,
            r.right + px(8),
            (r.top + r.bottom - height) / 2,
            width,
            height,
            SWP_NOACTIVATE | SWP_SHOWWINDOW,
        );
    }

    pub unsafe fn track(&mut self, msg: &MSG) {
        if msg.hwnd != self.button || self.button.is_null() {
            return;
        }
        match msg.message {
            WM_MOUSEMOVE if !self.hovered => {
                let mut event = TRACKMOUSEEVENT {
                    cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as _,
                    dwFlags: TME_LEAVE | TME_HOVER,
                    hwndTrack: self.button,
                    dwHoverTime: 350,
                };
                self.hovered = TrackMouseEvent(&mut event) != 0;
            }
            WM_MOUSELEAVE => self.hovered = false,
            WM_MOUSEHOVER => return self.show_hint(),
            WM_LBUTTONDOWN => self.hovered = false,
            _ => return,
        }
        self.redraw();
    }
}

unsafe extern "system" fn hint_proc(h: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    if msg != WM_PAINT {
        return DefWindowProcW(h, msg, wp, lp);
    }
    let mut ps = PAINTSTRUCT::default();
    let dc = BeginPaint(h, &mut ps);
    let mut r = RECT::default();
    GetClientRect(h, &mut r);
    let bg = CreateSolidBrush(color(0xe9e9e9, 0x141414));
    FillRect(dc, &r, bg);
    DeleteObject(bg);
    let font = CreateFontW(
        -r.bottom / 2,
        0,
        0,
        0,
        400,
        0,
        0,
        0,
        1,
        0,
        0,
        5,
        0,
        w("Microsoft YaHei UI").as_ptr(),
    );
    let old = SelectObject(dc, font);
    SetTextColor(dc, color(0x141414, 0xffffff));
    SetBkMode(dc, TRANSPARENT as _);
    let mut label = [0u16; 16];
    GetWindowTextW(h, label.as_mut_ptr(), label.len() as i32);
    DrawTextW(
        dc,
        label.as_mut_ptr(),
        -1,
        &mut r,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE,
    );
    SelectObject(dc, old);
    DeleteObject(font);
    EndPaint(h, &ps);
    0
}

unsafe extern "system" fn nav_proc(h: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    let side = GetWindowLongPtrW(h, GWLP_USERDATA) as HWND;
    match msg {
        WM_SETCURSOR => {
            SetCursor(LoadCursorW(nil(), IDC_HAND));
            1
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE as _,
        WM_ERASEBKGND => 1,
        WM_COMMAND if wp & 0xffff == 1 && wp >> 16 == BN_CLICKED as usize => {
            PostMessageW(side, TOGGLE_HISTORY, 0, 0);
            0
        }
        WM_COMMAND if wp & 0xffff == 2 && wp >> 16 == BN_CLICKED as usize => {
            PostMessageW(side, SHOW_SESSIONS, 0, 0);
            0
        }
        WM_DRAWITEM if lp != 0 => {
            let item = &*(lp as *const DRAWITEMSTRUCT);
            let mut mouse = POINT::default();
            GetCursorPos(&mut mouse);
            draw(
                item,
                item.CtlID == 1 && IsWindowVisible(side) != 0,
                WindowFromPoint(mouse) == item.hwndItem,
            );
            1
        }
        _ => DefWindowProcW(h, msg, wp, lp),
    }
}

unsafe fn draw(item: &DRAWITEMSTRUCT, active: bool, hot: bool) {
    let size = item.rcItem.right;
    if size <= 0 {
        return;
    }
    let pressed = item.itemState & ODS_SELECTED != 0;
    let background = if pressed {
        color(0x303030, 0xdcdcdc)
    } else if active {
        color(0x232323, 0xe6e6e6)
    } else if hot {
        color(0x1b1b1b, 0xeeeeee)
    } else {
        color(0x0e0e0e, 0xf8f8f8)
    };
    let ink = if active || hot {
        color(0xe9e9e9, 0x141414)
    } else {
        color(0x8c8c8c, 0x747474)
    };

    // Draw at 4x for a smooth, round-ended line icon even on fractional DPI.
    let n = size * 4;
    let dc = CreateCompatibleDC(item.hDC);
    let bitmap = CreateCompatibleBitmap(item.hDC, n, n);
    let old_bitmap = SelectObject(dc, bitmap);
    let stage = CreateSolidBrush(color(0x0e0e0e, 0xf8f8f8));
    let bounds = RECT {
        left: 0,
        top: 0,
        right: n,
        bottom: n,
    };
    FillRect(dc, &bounds, stage);
    let bg = CreateSolidBrush(background);
    let old_bg = SelectObject(dc, bg);
    let old_pen = SelectObject(dc, GetStockObject(NULL_PEN));
    let diameter = n * 16 / 34;
    RoundRect(dc, 0, 0, n + 1, n + 1, diameter, diameter);
    let unit = n as f32 / 34.0 * (if pressed { 15.0 } else { 16.0 }) / 24.0;
    let at = |x: f32| (n as f32 * 0.5 + (x - 12.0) * unit).round() as i32;
    let pen = CreatePen(PS_SOLID, (2.0 * unit).round() as i32, ink);
    SelectObject(dc, pen);
    if item.CtlID == 2 {
        let hollow = SelectObject(dc, GetStockObject(HOLLOW_BRUSH));
        let corner = (4. * unit).round() as i32;
        RoundRect(dc, at(2.), at(2.), at(22.), at(18.), corner, corner);
        SelectObject(dc, hollow);
        let cut = RECT {
            left: at(0.),
            top: at(15.),
            right: at(8.),
            bottom: at(20.),
        };
        FillRect(dc, &cut, bg);
        MoveToEx(dc, at(2.), at(14.), nil());
        LineTo(dc, at(2.), at(22.));
        LineTo(dc, at(6.), at(18.));
        LineTo(dc, at(9.), at(18.));
    } else {
        SetArcDirection(dc, AD_CLOCKWISE);
        Arc(
            dc,
            at(3.),
            at(3.),
            at(21.),
            at(21.),
            at(3.5),
            at(9.),
            at(4.),
            at(17.),
        );
        MoveToEx(dc, at(3.), at(4.), nil());
        LineTo(dc, at(3.), at(9.));
        LineTo(dc, at(8.), at(9.));
        MoveToEx(dc, at(12.), at(7.), nil());
        LineTo(dc, at(12.), at(12.));
        LineTo(dc, at(15.5), at(14.));
    }
    let previous = SetStretchBltMode(item.hDC, HALFTONE);
    SetBrushOrgEx(item.hDC, 0, 0, nil());
    StretchBlt(item.hDC, 0, 0, size, size, dc, 0, 0, n, n, SRCCOPY);
    SetStretchBltMode(item.hDC, previous);
    SelectObject(dc, old_pen);
    SelectObject(dc, old_bg);
    SelectObject(dc, old_bitmap);
    DeleteObject(pen);
    DeleteObject(bg);
    DeleteObject(stage);
    DeleteObject(bitmap);
    DeleteDC(dc);
}
