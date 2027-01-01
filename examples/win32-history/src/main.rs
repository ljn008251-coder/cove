#![windows_subsystem = "windows"]
mod continuation;
mod record_menu;
use cove_sidecar::{client, read, s, source, title, valid_id};
mod files;
mod glyph;
mod markdown;
mod nav;
mod pages;
mod paired;
mod panel;
mod quota;
mod rows;
mod tile;
mod watch;
use serde_json::Value as V;
use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    ptr::null_mut as nil,
};
use windows_sys::Win32::{
    Foundation::*,
    Graphics::{Dwm::*, Gdi::*},
    System::LibraryLoader::GetModuleHandleW,
    UI::{Accessibility::*, Controls::*, HiDpi::*, WindowsAndMessaging::*},
};

use std::cell::Cell;
const RELAYOUT: u32 = WM_APP + 2;
const TOGGLE_HISTORY: u32 = WM_APP + 12;
const SHOW_SESSIONS: u32 = WM_APP + 13;
const DISMISS_HISTORY: u32 = WM_APP + 14;
const CHECK_SIDEBAR: usize = 5;
const CHECK_POPUP: usize = 6;
thread_local! {
 static PAIR: Cell<(HWND,HWND)>=const{Cell::new((nil(),nil()))};
 static SYNCING: Cell<bool>=const{Cell::new(false)};
 static LAST_MOVE: Cell<Option<(RECT,i32,i32)>>=const{Cell::new(None)};
 static MOVING: Cell<bool>=const{Cell::new(false)};

}
// DWM can reuse the existing surface when only its origin changes.
unsafe fn translate(side: HWND, x: i32, y: i32) -> bool {
    SetWindowPos(
        side,
        nil(),
        x,
        y,
        0,
        0,
        SWP_NOSIZE
            | SWP_NOZORDER
            | SWP_NOOWNERZORDER
            | SWP_NOACTIVATE
            | SWP_NOSENDCHANGING
            | SWP_NOREDRAW,
    ) != 0
}
unsafe fn track_motion(owner: HWND, side: HWND) -> bool {
    let Some((prev, x, y)) = LAST_MOVE.get() else {
        return false;
    };
    let mut now = RECT::default();
    if GetWindowRect(owner, &mut now) == 0
        || IsIconic(owner) != 0
        || IsZoomed(owner) != 0
        || IsWindowVisible(owner) == 0
        || IsWindowVisible(side) == 0
    {
        return false;
    }
    let dx = now.left - prev.left;
    let dy = now.top - prev.top;
    if dx != now.right - prev.right || dy != now.bottom - prev.bottom {
        return false;
    }
    if dx == 0 && dy == 0 {
        return true;
    }
    if !translate(side, x + dx, y + dy) {
        return false;
    }
    LAST_MOVE.set(Some((now, x + dx, y + dy)));
    true
}
unsafe fn finish_motion(side: HWND) {
    KillTimer(side, 3);
    LAST_MOVE.set(None);
    if MOVING.replace(false) {
        InvalidateRect(side, nil(), 0);
    }
}
unsafe extern "system" fn changed(
    _: HWINEVENTHOOK,
    event: u32,
    h: HWND,
    obj: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    let (owner, side) = PAIR.get();
    if event == EVENT_SYSTEM_CAPTUREEND {
        if IsChild(owner, h) != 0 {
            SetTimer(side, CHECK_POPUP, 40, None);
        }
        return;
    }
    if event == EVENT_SYSTEM_CAPTURESTART {
        if IsChild(owner, h) != 0 && IsWindowVisible(side) != 0 {
            let app = GetWindowLongPtrW(side, GWLP_USERDATA) as *const App;
            if !app.is_null() && (*app).nav.other_page_clicked(owner) {
                PostMessageW(side, DISMISS_HISTORY, 0, 0);
            }
        }
        return;
    }
    if h != owner || obj != 0 || child != 0 || SYNCING.replace(true) {
        return;
    }
    if paired::active() {
        if event == EVENT_SYSTEM_MINIMIZESTART {
            paired::stop(side);
        }
        SYNCING.set(false);
        return;
    }
    paired::consider(owner, side, event);
    if paired::active() {
        SYNCING.set(false);
        return;
    }
    if event == EVENT_SYSTEM_MINIMIZESTART {
        finish_motion(side);
        SYNCING.set(false);
        return;
    }
    if event == EVENT_SYSTEM_MOVESIZESTART {
        LAST_MOVE.set(None);
        MOVING.set(true);
        SetTimer(side, 3, 250, None);
    } else if event == EVENT_SYSTEM_MOVESIZEEND {
        finish_motion(side);
    }
    // OUTOFCONTEXT delivers on our own message thread. Avoid another queue round trip.
    if !MOVING.get() || !track_motion(owner, side) {
        SendMessageW(side, RELAYOUT, 0, 0);
    }

    SYNCING.set(false);
}

// Keep the native owned popup in the same show/hide cycle as its owner.
// Without this the shell animates the owner alone while the popup snaps in.
unsafe fn set_border(h: HWND, c: u32) -> bool {
    !h.is_null() && DwmSetWindowAttribute(h, DWMWA_BORDER_COLOR as _, &c as *const _ as _, 4) == 0
}
unsafe fn disable_transition(h: HWND, disabled: i32) -> bool {
    !h.is_null()
        && DwmSetWindowAttribute(
            h,
            DWMWA_TRANSITIONS_FORCEDISABLED as _,
            &disabled as *const _ as _,
            4,
        ) == 0
}
// Use synchronous client coordinates during live resize. The compositor's
// extended frame can still refer to a previous presentation.
unsafe fn content_frame(owner: HWND, raw: RECT, edge: i32) -> RECT {
    let mut info = WINDOWINFO::default();
    info.cbSize = std::mem::size_of::<WINDOWINFO>() as _;
    if GetWindowInfo(owner, &mut info) != 0 && info.dwStyle & WS_THICKFRAME != 0 {
        let c = info.rcClient;
        if c.right > c.left && c.bottom > c.top {
            return RECT {
                left: c.left,
                top: info.rcWindow.top,
                right: c.right + edge,
                bottom: c.bottom + edge,
            };
        }
    }
    visible(owner, raw)
}

unsafe fn watch(owner: HWND, side: HWND) -> HWINEVENTHOOK {
    let mut pid = 0;
    if owner.is_null() || GetWindowThreadProcessId(owner, &mut pid) == 0 {
        return nil();
    }
    PAIR.set((owner, side));
    SetWinEventHook(
        EVENT_OBJECT_LOCATIONCHANGE,
        EVENT_OBJECT_LOCATIONCHANGE,
        nil(),
        Some(changed),
        pid,
        0,
        WINEVENT_OUTOFCONTEXT,
    )
}
unsafe fn visible(h: HWND, raw: RECT) -> RECT {
    let mut frame = RECT::default();
    if DwmGetWindowAttribute(
        h,
        DWMWA_EXTENDED_FRAME_BOUNDS as _,
        &mut frame as *mut _ as _,
        std::mem::size_of::<RECT>() as _,
    ) == 0
        && frame.right > frame.left
        && frame.bottom > frame.top
    {
        frame
    } else {
        raw
    }
}
fn aligned(owner: RECT, raw: RECT, frame: RECT, width: i32) -> RECT {
    let left = owner.right - (frame.left - raw.left);
    RECT {
        left,
        top: owner.top - (frame.top - raw.top),
        right: left + width,
        bottom: owner.bottom + (raw.bottom - frame.bottom),
    }
}
fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}
// The Windows frame bounds include a translucent resize border. Cover that
// border and the rounded ends, while leaving the host's controls unobstructed.
const GAP_PX: i32 = 0;
unsafe fn dock_region(width: i32, height: i32, radius: i32) -> HRGN {
    let r = radius.min(width / 2).min(height / 2);
    CreateRoundRectRgn(0, 0, width + 1, height + 1, r * 2, r * 2)
}
struct App {
    collapsed: bool,
    nav: nav::Navigation,
    quota: quota::Quota,
    width_file: PathBuf,
    split: Cell<Option<tile::Split>>,
    sizing: Cell<Option<(i32, i32, i32)>>,
    preferences: PathBuf,
    region_size: Cell<(i32, i32, i32)>,
    panel: panel::Panel,
    popup: Option<record_menu::Popup>,
    hint: Option<record_menu::Layer>,
    root: PathBuf,
    files: PathBuf,
    related: files::Files,
    items: Vec<V>,
    pins: BTreeSet<String>,
    groups: Vec<String>,
    rows: Vec<usize>,
    owner: HWND,
    ctrl: [HWND; 8],
    brush: HBRUSH,
    width: i32,
    scale: i32,
    view: bool,
}
impl App {
    unsafe fn dark_mode(&self) -> bool {
        use windows_sys::Win32::System::Registry::*;
        let Ok(prefs) = read(&self.preferences) else {
            return panel::DARK.get();
        };
        match prefs["theme_mode"].as_i64() {
            Some(1) => false,
            Some(2) => true,
            _ => {
                let mut light = 0u32;
                let mut len = 4u32;
                RegGetValueW(
                    HKEY_CURRENT_USER,
                    w(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize").as_ptr(),
                    w("AppsUseLightTheme").as_ptr(),
                    RRF_RT_REG_DWORD,
                    nil(),
                    &mut light as *mut _ as _,
                    &mut len,
                );
                light == 0
            }
        }
    }
    unsafe fn sync_palette(&mut self, h: HWND) {
        let dark = self.dark_mode();
        if panel::DARK.replace(dark) == dark {
            return;
        }
        record_menu::dismiss(self, h);
        self.hint = None;
        let old = self.brush;
        self.brush = CreateSolidBrush(panel::color(0x141414, 0xffffff));
        SetClassLongPtrW(h, GCLP_HBRBACKGROUND, self.brush as _);
        DeleteObject(old);
        DeleteObject(self.panel.search_bg);
        self.panel.search_bg = CreateSolidBrush(panel::color(0x191919, 0xffffff));
        set_border(self.owner, panel::border());
        self.nav.redraw();
        DwmSetWindowAttribute(h, 20, &(dark as i32) as *const _ as _, 4);
        if self.view {
            self.render_reader(true);
        }
        RedrawWindow(h, nil(), nil(), RDW_INVALIDATE | RDW_ALLCHILDREN);
    }
    fn load(config: &Path, owner: HWND) -> Result<Self, String> {
        let c = read(config)?;
        let width_file = config.with_file_name("cove-history-width.json");
        let width = read(&width_file)
            .ok()
            .and_then(|v| v["width"].as_i64())
            .or_else(|| c["width"].as_i64())
            .unwrap_or(354)
            .clamp(290, 800) as i32;
        let root = PathBuf::from(s(&c, "history"));
        let mut items = read(&root.join("index.json"))?
            .as_array()
            .ok_or("index")?
            .clone();
        let mut groups = BTreeSet::new();
        let mut pins = BTreeSet::new();
        let dirs = read(&config.with_file_name("cove-history-workdirs.json")).unwrap_or(V::Null);
        let activity =
            read(&config.with_file_name("cove-history-activity.json")).unwrap_or(V::Null);
        for t in &mut items {
            if let Some(stamp) = activity[s(t, "id")].as_str() {
                t["_activity"] = V::String(stamp.to_owned());
            }
            let dir = dirs[s(t, "id")]
                .as_str()
                .unwrap_or(s(t, "imported_dir"))
                .to_owned();
            t["_dir"] = V::String(if dir.is_empty() {
                "未记录目录".into()
            } else {
                dir
            });
            let id = s(t, "id");
            if !valid_id(id) {
                return Err("id".into());
            }
            groups.insert(client(t).into());
            if t["pinned"] == true {
                pins.insert(id.into());
            }
        }
        if root.join("pins.json").exists() {
            pins =
                serde_json::from_value(read(&root.join("pins.json"))?).map_err(|e| e.to_string())?
        }
        Ok(Self {
            collapsed: false,
            nav: Default::default(),
            quota: Default::default(),
            preferences: PathBuf::from(s(&c, "profile")).join("cove/preferences.json"),
            panel: Default::default(),
            popup: None,
            hint: None,
            root,
            related: Default::default(),
            files: PathBuf::from(s(&c, "files")),
            items,
            pins,
            groups: groups.into_iter().collect(),
            rows: vec![],
            owner,
            ctrl: [nil(); 8],
            brush: nil(),
            width,
            width_file,
            split: Cell::new(None),
            sizing: Cell::new(None),
            scale: 100,
            view: false,
            region_size: Cell::new((0, 0, 0)),
        })
    }
    fn document(&self, i: usize) -> Result<V, String> {
        cove_sidecar::document(&self.root, &self.preferences, &self.items[i])
    }
    fn transcript(&self, i: usize) -> Result<String, String> {
        let x = self.document(i)?;
        let mut r = String::new();
        for m in x["messages"].as_array().ok_or("messages")? {
            r.push_str(if m["is_user"] == true {
                "你\r\n"
            } else {
                "助手\r\n"
            });
            r.push_str(
                &s(m, "text")
                    .replace("\r\n", "\n")
                    .replace('\n', "\r\n")
                    .replace(
                        "file:///archive-attachments/",
                        &format!("{}/", self.files.display()),
                    ),
            );
            r.push_str("\r\n\r\n")
        }
        Ok(r)
    }
    fn folder(&self, i: usize) -> Option<PathBuf> {
        let f = s(&self.items[i], "folder");
        if f.is_empty() || !f.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
            return None;
        }
        let p = self.files.join("DSH").join(f);
        p.is_dir().then_some(p)
    }
    // Only the free vertical edge resizes. A maximized owner anchors the right edge.
    unsafe fn width_grip(&self, h: HWND, x: i32) -> bool {
        if self.nav.attached() {
            return false;
        }
        let mut r = RECT::default();
        GetClientRect(h, &mut r);
        let grip = self.dp(6).max(5);
        if self.split.get().is_some() || (!self.owner.is_null() && IsZoomed(self.owner) != 0) {
            x >= 0 && x < grip
        } else {
            x >= r.right - grip && x < r.right
        }
    }
    unsafe fn dock(&self, h: HWND) {
        if self.owner.is_null() {
            return;
        }
        if IsWindow(self.owner) == 0 {
            PostMessageW(h, WM_CLOSE, 0, 0);
            return;
        }
        if IsIconic(self.owner) != 0 || IsWindowVisible(self.owner) == 0 {
            self.nav.hide();
            if IsIconic(self.owner) == 0 && IsWindowVisible(h) != 0 {
                ShowWindow(h, SW_HIDE);
            }
            return;
        }
        self.nav.position(self.owner, !self.collapsed);
        if self.collapsed {
            if IsWindowVisible(h) != 0 {
                ShowWindow(h, SW_HIDE);
            }
            return;
        }
        if self.nav.attached() {
            if let Some(target) = self.nav.bounds(self.owner) {
                let width = target.right - target.left;
                let height = target.bottom - target.top;
                if width > 0 && height > 0 {
                    SetWindowPos(
                        h,
                        nil(),
                        target.left,
                        target.top,
                        width,
                        height,
                        SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
                    );
                    self.quota.apply(self.owner, h);
                    self.quota.wake();
                }
            }
            return;
        }
        let mut r = RECT::default();
        GetWindowRect(self.owner, &mut r);
        let mut a = RECT::default();
        if GetWindowRect(h, &mut a) == 0 {
            return;
        }
        let edge = self.dp(1).max(1);
        if r.left <= -31900 && r.top <= -31900 {
            return;
        }
        let want = self.width * self.scale / 100;
        let width = if IsZoomed(self.owner) != 0 || self.split.get().is_some() {
            self.tile(&mut r, want, edge)
        } else {
            want
        };
        let zoomed = IsZoomed(self.owner) != 0;
        if zoomed {
            ShowWindow(h, SW_HIDE);
            return;
        }
        let mut owner_frame = content_frame(self.owner, r, edge);
        owner_frame.right += GAP_PX;
        let side_frame = a;
        let target = aligned(owner_frame, a, side_frame, width);
        let (x, y, height) = (target.left, target.top, target.bottom - target.top);
        if height <= 0 {
            return;
        }
        let shown = IsWindowVisible(h) != 0;
        if shown && a.right - a.left == width && a.bottom - a.top == height {
            if (a.left != x || a.top != y) && !translate(h, x, y) {
                LAST_MOVE.set(None);
                return;
            }
        } else {
            let flags = SWP_NOACTIVATE
                | SWP_NOZORDER
                | SWP_NOOWNERZORDER
                | if shown { 0 } else { SWP_SHOWWINDOW };
            if SetWindowPos(h, nil(), x, y, width, height, flags) == 0 {
                LAST_MOVE.set(None);
                return;
            }
        }
        if MOVING.get() && !zoomed {
            LAST_MOVE.set(Some((r, x, y)));
        } else {
            LAST_MOVE.set(None);
        }
        let radius = self.dp(8);
        if self.region_size.get() != (width, height, radius) {
            let shape = dock_region(width, height, radius);
            if !shape.is_null() {
                if SetWindowRgn(h, shape, 1) != 0 {
                    self.region_size.set((width, height, radius));
                } else {
                    DeleteObject(shape);
                }
            }
        }
    }
}
unsafe fn warn(msg: &str) {
    MessageBoxW(
        nil(),
        w(msg).as_ptr(),
        w("Cove 历史记录").as_ptr(),
        MB_ICONWARNING,
    );
}
unsafe extern "system" fn proc(h: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    let p = GetWindowLongPtrW(h, GWLP_USERDATA) as *mut App;
    if !p.is_null() {
        if record_menu::input(p, h, msg, wp, lp) {
            return 0;
        }
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
            GetCapture, ReleaseCapture, SetCapture,
        };
        if paired::active() && !paired::native() {
            match msg {
                WM_MOUSEMOVE | WM_LBUTTONUP => {
                    let mut pt = POINT {
                        x: lp as i16 as i32,
                        y: (lp >> 16) as i16 as i32,
                    };
                    ClientToScreen(h, &mut pt);
                    paired::step((*p).owner, h, pt);
                    if msg == WM_LBUTTONUP {
                        paired::stop(h);
                    }
                    return 0;
                }
                WM_CANCELMODE | WM_CAPTURECHANGED => {
                    paired::stop(h);
                    return 0;
                }
                WM_KEYDOWN if wp == 27 => {
                    paired::stop(h);
                    return 0;
                }
                _ => {}
            }
        }
        match msg {
            TOGGLE_HISTORY | SHOW_SESSIONS | DISMISS_HISTORY => {
                let app = &mut *p;
                if app.owner.is_null() || !app.nav.attached() {
                    PostMessageW(h, WM_CLOSE, 0, 0);
                    return 0;
                }
                app.collapsed = msg != TOGGLE_HISTORY || !app.collapsed;
                KillTimer(h, CHECK_SIDEBAR);
                LAST_MOVE.set(None);
                if app.collapsed {
                    ShowWindow(h, SW_HIDE);
                } else {
                    if !app.quota.open() {
                        app.nav.select_workspace(app.owner);
                    }
                    if !app.view && (app.panel.local_pending || app.panel.metadata_pending) {
                        app.refresh();
                        let mut r = RECT::default();
                        GetClientRect(h, &mut r);
                        app.panel.scroll = app.panel.scroll.min(app.maxscroll(r.bottom));
                    }
                }
                if msg != DISMISS_HISTORY {
                    // Wait for Cove's native workspace to finish switching pages.
                    SetTimer(h, CHECK_SIDEBAR, 90, None);
                }
                app.dock(h);
                app.nav.redraw();
                return 0;
            }
            WM_MOVE => {
                (*p).nav.position((*p).owner, !(*p).collapsed);
                return 0;
            }
            quota::CHANGED => {
                if !(*p).collapsed {
                    (*p).quota.apply((*p).owner, h);
                }
                return 0;
            }
            WM_MOUSEACTIVATE if (*p).quota.open() => {
                // Outside clicks over history should dismiss the native popup.
                let surface = FindWindowExW((*p).owner, nil(), w("MyGoSurface").as_ptr(), nil());
                if !surface.is_null() {
                    PostMessageW(surface, WM_KEYDOWN, 27, 1);
                    PostMessageW(surface, WM_KEYUP, 27, 0xc0000001);
                    return MA_NOACTIVATEANDEAT as _;
                }
            }
            WM_SETCURSOR if lp & 65535 == HTCLIENT as isize => {
                let mut pt = POINT::default();
                GetCursorPos(&mut pt);
                ScreenToClient(h, &mut pt);
                if (*p).sizing.get().is_some()
                    || ((*p).panel.drag.is_none() && (*p).width_grip(h, pt.x))
                {
                    SetCursor(LoadCursorW(nil(), IDC_SIZEWE));
                    return 1;
                }
                if (*p).view && (*p).popup.is_none() {
                    let mut r = RECT::default();
                    GetClientRect(h, &mut r);
                    if (*p).footer_help(r.right, r.bottom, pt.x, pt.y).is_some() {
                        SetCursor(LoadCursorW(nil(), IDC_HAND));
                        return 1;
                    }
                }
            }
            WM_LBUTTONDOWN if (*p).width_grip(h, lp as i16 as i32) => {
                let mut pt = POINT {
                    x: lp as i16 as i32,
                    y: 0,
                };
                ClientToScreen(h, &mut pt);
                let dir = if (*p).split.get().is_some()
                    || (!(*p).owner.is_null() && IsZoomed((*p).owner) != 0)
                {
                    -1
                } else {
                    1
                };
                (*p).sizing.set(Some((pt.x, (*p).width, dir)));
                SetCapture(h);
                SetCursor(LoadCursorW(nil(), IDC_SIZEWE));
                return 0;
            }
            WM_MOUSEMOVE if (*p).sizing.get().is_some() => {
                if wp & 1 == 0 {
                    return 0;
                }
                let (origin, base, dir) = (*p).sizing.get().unwrap();
                let mut pt = POINT {
                    x: lp as i16 as i32,
                    y: 0,
                };
                ClientToScreen(h, &mut pt);
                let scale = (*p).scale.max(1);
                let mut max_width = 800;
                let mut r = RECT::default();
                let mut m = MONITORINFO::default();
                m.cbSize = std::mem::size_of::<MONITORINFO>() as _;
                if GetWindowRect(h, &mut r) != 0
                    && GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut m) != 0
                {
                    let free = if dir > 0 {
                        m.rcWork.right - r.left
                    } else {
                        r.right - m.rcWork.left
                    };
                    let free = if dir < 0 { free - (*p).dp(680) } else { free };
                    max_width = (free * 100 / scale).clamp(base, 800);
                }
                let next = (base + dir * (pt.x - origin) * 100 / scale).clamp(290, max_width);
                if next != (*p).width {
                    (*p).width = next;
                    (*p).dock(h);
                }
                return 0;
            }
            WM_LBUTTONUP | WM_CAPTURECHANGED | WM_CANCELMODE if (*p).sizing.get().is_some() => {
                let (_, base, _) = (*p).sizing.take().unwrap();
                if GetCapture() == h {
                    ReleaseCapture();
                }
                if base != (*p).width {
                    let _ = fs::write(
                        &(*p).width_file,
                        serde_json::json!({"width":(*p).width}).to_string(),
                    );
                }
                return 0;
            }
            WM_CONTEXTMENU if wp == h as usize || lp == -1 && wp == (*p).ctrl[4] as usize => {
                record_menu::show(p, h, lp, false);
                return 0;
            }
            record_menu::SHOW_FILES => {
                record_menu::show(p, h, -1, true);
                return 0;
            }
            WM_PAINT | WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEWHEEL
            | WM_KEYDOWN | 0x2a3 | WM_CAPTURECHANGED => {
                (*p).action(h, msg, wp, lp);
                return 0;
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED => {
                SetTimer(h, watch::CHANGE, 85, None);
                return 0;
            }
            WM_ERASEBKGND => return 1,
            WM_SIZE => {
                (*p).layout(h);
                if (*p).view {
                    SetTimer(h, watch::REFLOW, 130, None);
                }
                return 0;
            }
            WM_NCLBUTTONDOWN if wp == HTCAPTION as usize && !(*p).owner.is_null() => {
                PostMessageW((*p).owner, WM_NCLBUTTONDOWN, wp, lp);
                return 0;
            }
            WM_TIMER if wp == CHECK_POPUP => {
                KillTimer(h, CHECK_POPUP);
                (*p).quota.wake();
                return 0;
            }
            WM_TIMER if wp == CHECK_SIDEBAR => {
                KillTimer(h, CHECK_SIDEBAR);
                if !(*p).quota.open() {
                    (*p).nav.ensure_sidebar((*p).owner);
                }
                return 0;
            }
            RELAYOUT | WM_TIMER if paired::active() => return 0,
            RELAYOUT | WM_TIMER => {
                if msg == WM_TIMER
                    && wp == 3
                    && windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState(1) >= 0
                {
                    finish_motion(h);
                }
                (*p).dock(h);
                return 0;
            }
            WM_NOTIFY
                if lp != 0
                    && (*(lp as *const NMHDR)).code == 0x70b
                    && (*(lp as *const NMHDR)).hwndFrom == (*p).ctrl[4] =>
            {
                let link = &*(lp as *const files::Link);
                if link.msg == WM_LBUTTONUP {
                    if let Some(id) = files::target((*p).ctrl[4], link) {
                        PostMessageW(h, WM_APP + 10, id, 0);
                    }
                }
                return 0;
            }
            x if x == WM_APP + 10 => {
                (*p).related.open(wp);
                return 0;
            }
            WM_COMMAND => {
                if lp != 0 {
                    PostMessageW(h, WM_APP + 1, wp, lp);
                }
                return 0;
            }
            x if x == WM_APP + 1 => {
                if wp & 65535 == 4 && (wp >> 16) as u32 == EN_VSCROLL {
                    (*p).redraw(h);
                }
                if wp & 65535 == 1 {
                    let a = &mut *p;
                    match (wp >> 16) as u32 {
                        EN_CHANGE => {
                            a.panel.scroll = 0;
                            a.panel.folds = [false; 2];
                            a.refresh();
                            a.layout(h);
                        }
                        EN_KILLFOCUS => {
                            a.panel.editing = false;
                            a.layout(h);
                        }
                        EN_SETFOCUS => {
                            a.panel.editing = true;
                            a.redraw(h);
                        }
                        _ => {}
                    }
                }
                return 0;
            }
            WM_CTLCOLORSTATIC | WM_CTLCOLOREDIT => {
                SetTextColor(wp as _, panel::color(0xe9e9e9, 0x141414));
                if lp as HWND == (*p).ctrl[1] {
                    SetBkColor(wp as _, panel::color(0x191919, 0xffffff));
                    return (*p).panel.search_bg as _;
                }
                SetBkColor(wp as _, panel::color(0x141414, 0xffffff));
                return (*p).brush as _;
            }
            WM_DESTROY => {
                paired::stop(h);
                PostQuitMessage(0);
                return 0;
            }
            _ => {}
        }
    }
    DefWindowProcW(h, msg, wp, lp)
}
fn main() {
    unsafe {
        let args: Vec<_> = std::env::args().collect();
        let owner = args
            .get(2)
            .and_then(|x| x.parse::<usize>().ok())
            .unwrap_or(0) as HWND;
        let mut a = match App::load(
            Path::new(args.get(1).map_or("demo/cove.json", String::as_str)),
            owner,
        ) {
            Ok(v) => v,
            Err(e) => {
                warn(&e);
                return;
            }
        };
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let dpi = GetDpiForWindow(owner);
        a.scale = (if dpi > 0 { dpi } else { GetDpiForSystem() }) as i32 * 100 / 96;
        let inst = GetModuleHandleW(nil());
        let class = w("CoveRustHistory");
        panel::DARK.set(a.dark_mode());
        a.brush = CreateSolidBrush(panel::color(0x141414, 0xffffff));
        a.collapsed = !owner.is_null();
        a.init_panel();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: inst,
            hbrBackground: a.brush,
            hCursor: LoadCursorW(nil(), IDC_ARROW),
            lpszClassName: class.as_ptr(),
            ..Default::default()
        };
        RegisterClassW(&wc);
        let h = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class.as_ptr(),
            w("Cove  ·  历史记录").as_ptr(),
            WS_POPUP | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            a.width * a.scale / 100,
            760,
            owner,
            nil(),
            inst,
            nil(),
        );
        if h.is_null() {
            return;
        }
        let border_set = set_border(owner, panel::border());
        let paired = disable_transition(owner, 1);
        disable_transition(h, 1);
        DwmSetWindowAttribute(h, 20, &(panel::DARK.get() as i32) as *const _ as _, 4);
        for (i, st) in [
            (1u32, ES_AUTOHSCROLL as u32),
            (
                4u32,
                ES_READONLY as u32 | ES_MULTILINE as u32 | ES_AUTOVSCROLL as u32,
            ),
        ] {
            let c = CreateWindowExW(
                0,
                w(if i == 4 { markdown::class() } else { "EDIT" }).as_ptr(),
                nil(),
                WS_CHILD | WS_TABSTOP | st,
                0,
                0,
                0,
                0,
                h,
                i as usize as _,
                inst,
                nil(),
            );
            a.ctrl[i as usize] = c;
            SendMessageW(c, WM_SETFONT, a.panel.fonts[0] as _, 1);
        }
        SetWindowLongPtrW(h, GWLP_USERDATA, &mut a as *mut _ as _);
        a.nav.create(owner, h);
        a.collapsed = a.nav.attached();
        if a.collapsed {
            a.quota.attach(owner, h);
            a.open_history_tab();
        } else {
            a.refresh();
        }
        a.layout(h);

        if !a.nav.attached() && !owner.is_null() && IsZoomed(owner) == 0 && IsIconic(owner) == 0 {
            let mut r = RECT::default();
            GetWindowRect(owner, &mut r);
            let mut m = MONITORINFO::default();
            m.cbSize = std::mem::size_of::<MONITORINFO>() as _;
            if GetMonitorInfoW(MonitorFromWindow(owner, MONITOR_DEFAULTTONEAREST), &mut m) != 0 {
                let free = m.rcWork.right - r.left - a.width * a.scale / 100 - GAP_PX;
                if free > 680 * a.scale / 100 && free < r.right - r.left {
                    SetWindowPos(
                        owner,
                        nil(),
                        0,
                        0,
                        free,
                        r.bottom - r.top,
                        SWP_NOMOVE | SWP_NOACTIVATE | SWP_NOZORDER,
                    );
                }
            }
        }
        a.dock(h);
        if !a.collapsed
            && (owner.is_null() || (IsIconic(owner) == 0 && IsWindowVisible(owner) != 0))
        {
            ShowWindow(h, SW_SHOWNA);
        }
        let hook = watch(owner, h);
        let mut process = 0;
        GetWindowThreadProcessId(owner, &mut process);
        // MyGo captures its own surface on pointer down. Observe only this
        // Cove process so its other navigation pages can dismiss the list.
        let navigation = if process != 0 && a.nav.attached() {
            SetWinEventHook(
                EVENT_SYSTEM_CAPTURESTART,
                EVENT_SYSTEM_CAPTUREEND,
                nil(),
                Some(changed),
                process,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        } else {
            nil()
        };
        let minimize = if process == 0 {
            nil()
        } else {
            SetWinEventHook(
                EVENT_SYSTEM_MINIMIZESTART,
                EVENT_SYSTEM_MINIMIZEEND,
                nil(),
                Some(changed),
                process,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        };
        let motion = if process == 0 {
            nil()
        } else {
            SetWinEventHook(
                EVENT_SYSTEM_MOVESIZESTART,
                EVENT_SYSTEM_MOVESIZEEND,
                nil(),
                Some(changed),
                process,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        };
        let mut watcher = watch::Watch::new(&a, h);
        if !owner.is_null() && hook.is_null() {
            SetTimer(h, 1, 100, None);
        }
        a.dock(h);
        let mut msg = MSG::default();
        let mut tip = rows::Tip::new(h, a.scale);
        loop {
            if paired::native() {
                paired::poll(owner, h);
                if PeekMessageW(&mut msg, nil(), 0, 0, PM_REMOVE) == 0 {
                    MsgWaitForMultipleObjectsEx(0, nil(), 1, QS_ALLINPUT, MWMO_INPUTAVAILABLE);
                    continue;
                }
                if msg.message == WM_QUIT {
                    break;
                }
            } else if MOVING.get() && !paired::active() {
                if PeekMessageW(&mut msg, nil(), 0, 0, PM_REMOVE) == 0 {
                    if MsgWaitForMultipleObjectsEx(0, nil(), 2, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
                        == WAIT_TIMEOUT
                        && !track_motion(owner, h)
                    {
                        a.dock(h);
                    }
                    continue;
                }
                if msg.message == WM_QUIT {
                    break;
                }
            } else {
                if a.panel.local_pending && !a.collapsed {
                    watcher.process(h, &mut a, 0);
                }
                if PeekMessageW(&mut msg, nil(), 0, 0, PM_REMOVE) == 0 {
                    watcher.wait(h);
                    continue;
                }
                if msg.message == WM_QUIT {
                    break;
                }
            }
            a.nav.track(&msg);
            if paired::active()
                && msg.hwnd == h
                && !(msg.message == WM_TIMER && msg.wParam >= watch::CHANGE)
                && (msg.message == WM_TIMER || msg.message == WM_MOUSEMOVE)
            {
                DispatchMessageW(&msg);
                continue;
            }
            if msg.hwnd == h {
                if msg.message == WM_TIMER {
                    match msg.wParam {
                        watch::CHANGE | watch::RETRY => {
                            watcher.process(h, &mut a, msg.wParam);
                            continue;
                        }
                        watch::REFLOW => {
                            KillTimer(h, watch::REFLOW);
                            if a.view && a.sizing.get().is_some() {
                                SetTimer(h, watch::REFLOW, 130, None);
                            } else if a.view && a.reader_outdated() {
                                a.render_reader(true);
                                a.redraw(h);
                            }
                            continue;
                        }
                        watch::META => {
                            KillTimer(h, watch::META);
                            if !a.view && a.panel.drag.is_none() && a.popup.is_none() {
                                a.refresh();
                                a.redraw(h);
                            } else if !a.view && a.popup.is_none() {
                                SetTimer(h, watch::META, 60, None);
                            }
                            continue;
                        }
                        _ => {}
                    }
                }
            }
            if MOVING.get()
                && a.sizing.get().is_none()
                && msg.hwnd == h
                && (msg.message == WM_MOUSEMOVE || (msg.message == WM_TIMER && msg.wParam == 2))
            {
                continue;
            }
            if msg.message == WM_TIMER && msg.hwnd == h && msg.wParam == 2 {
                tip.update(&a, h);
                continue;
            }
            if msg.hwnd == h && matches!(msg.message, WM_MOUSEMOVE | WM_MOUSEWHEEL) {
                SetTimer(h, 2, 120, None);
                tip.update(&a, h);
            } else if msg.hwnd == h
                && matches!(msg.message, WM_LBUTTONDOWN | WM_RBUTTONDOWN | 0x2a3)
            {
                KillTimer(h, 2);
                tip.hide();
            }
            // Shift+F10 also works when RichEdit has focus in the reader.
            if msg.message == WM_KEYDOWN
                && msg.wParam == 121
                && (msg.hwnd == h || msg.hwnd == a.ctrl[4])
                && windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(16) < 0
            {
                if a.popup.is_none() && msg.lParam & (1 << 30) == 0 {
                    tip.hide();
                    SendMessageW(h, WM_CONTEXTMENU, h as usize, -1);
                    if a.view && a.popup.is_some() {
                        SendMessageW(h, WM_KEYDOWN, 40, 0);
                    }
                }
                continue;
            }
            if (msg.hwnd == a.ctrl[1] || msg.hwnd == a.ctrl[4]) && msg.message == WM_MOUSEWHEEL {
                SendMessageW(h, WM_MOUSEWHEEL, msg.wParam, msg.lParam);
                continue;
            }
            if msg.message == WM_KEYDOWN
                && msg.hwnd != h
                && (msg.wParam == 27
                    || msg.wParam == 13 && !a.view
                    || a.view
                        && matches!(msg.wParam, 33 | 34)
                        && windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(17) < 0)
            {
                SendMessageW(h, WM_KEYDOWN, msg.wParam, msg.lParam);
                continue;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
            if msg.hwnd == a.ctrl[4]
                && matches!(
                    msg.message,
                    WM_KEYDOWN | WM_LBUTTONUP | WM_TIMER | WM_VSCROLL
                )
            {
                a.redraw(h);
            }
        }
        paired::stop(h);
        a.release_tile();
        if border_set && IsWindow(owner) != 0 {
            set_border(owner, 0xffffffff);
        }
        if paired && IsWindow(owner) != 0 && GetWindowThreadProcessId(owner, nil()) != 0 {
            disable_transition(owner, 0);
        }
        if !minimize.is_null() {
            UnhookWinEvent(minimize);
        }
        if !motion.is_null() {
            UnhookWinEvent(motion);
        }
        if !navigation.is_null() {
            UnhookWinEvent(navigation);
        }
    }
}
#[test]
fn corner_mask() {
    unsafe {
        for scale in [100, 125, 150, 175, 200] {
            let r = 8 * scale / 100;
            let w = 354 * scale / 100;
            for h in [180, 800, 1251] {
                let mask = dock_region(w, h, r);
                for y in [0, h - 1] {
                    for x in [0, w - 1] {
                        assert_eq!(PtInRegion(mask, x, y), 0);
                    }
                    assert_ne!(PtInRegion(mask, w / 2, y), 0);
                }
                for x in [0, w - 1] {
                    assert_ne!(PtInRegion(mask, x, h / 2), 0);
                }
                DeleteObject(mask);
            }
        }
    }
}
