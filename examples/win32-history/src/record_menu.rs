use super::*;
use crate::glyph::Glyph;
use cove_sidecar::{native_ids, provider_label, Format};
use std::{ffi::OsString, os::windows::ffi::OsStringExt};
use windows_sys::Win32::{
    System::{DataExchange::*, Memory::*},
    UI::{Controls::Dialogs::*, Input::KeyboardAndMouse::*},
};

mod paint;
pub(super) use paint::{help, Layer};
#[cfg(test)]
mod tests;
pub(super) const SHOW_FILES: u32 = WM_APP + 16;
const HIDE_HINT: usize = 35;

#[derive(Debug, Clone, PartialEq)]
enum Action {
    Copy(String),
    Handoff(String),
    Markdown,
    Json,
    Open(PathBuf),
    Page(Vec<Row>),
    Back,
    Disabled,
}

#[derive(Debug, Clone, PartialEq)]
struct Row {
    glyph: Glyph,
    label: String,
    hint: String,
    action: Action,
    divider: bool,
}
impl Row {
    fn new(glyph: Glyph, label: &str, action: Action) -> Self {
        Self {
            glyph,
            label: label.into(),
            hint: String::new(),
            action,
            divider: false,
        }
    }
    fn hint(mut self, text: &str) -> Self {
        self.hint = text.into();
        self
    }
    fn divided(mut self) -> Self {
        self.divider = true;
        self
    }
    fn id(glyph: Glyph, label: &str, value: &str) -> Self {
        if value.trim().is_empty() {
            return Self::new(glyph, label, Action::Disabled).hint("未记录");
        }
        let short = if value.chars().count() <= 12 {
            value.into()
        } else {
            let start: String = value
                .chars()
                .take(if value.starts_with("hist-") { 7 } else { 5 })
                .collect();
            let end: String = value
                .chars()
                .rev()
                .take(4)
                .collect::<Vec<_>>()
                .into_iter()
                .rev()
                .collect();
            format!("{start}…{end}")
        };
        Self::new(glyph, label, Action::Copy(value.into())).hint(&short)
    }
}

fn menu(t: &V, agents: &V) -> Vec<Row> {
    let id = s(t, "id");
    let sid = s(t, "session_id");
    let name = provider_label(client(t));
    let mut rows = vec![
        Row::id(Glyph::Copy, "复制 Cove ID", id),
        Row::id(Glyph::Terminal, &format!("复制 {name} ID"), sid),
    ];
    let mut previous = vec![Row::new(Glyph::Left, "此前的会话 ID", Action::Back)];
    for (agent, old) in native_ids(t)
        .into_iter()
        .skip(usize::from(!sid.trim().is_empty()))
    {
        previous.push(Row::id(Glyph::Terminal, &format!("复制 {agent} ID"), old));
    }
    if previous.len() > 1 {
        rows.push(Row::new(
            Glyph::Branch,
            "此前的会话 ID",
            Action::Page(previous),
        ));
    }
    let mut targets = vec![Row::new(Glyph::Left, "指定 AI 接手", Action::Back)];
    for p in agents
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(V::as_str)
        .filter(|s| !s.is_empty())
    {
        targets.push(Row::new(
            Glyph::Bot,
            provider_label(p),
            Action::Handoff(p.to_string()),
        ));
    }
    if targets.len() == 1 {
        targets.push(Row::new(
            Glyph::Bot,
            "请先在设置中启用 Agent",
            Action::Disabled,
        ));
    }
    rows.extend([
        Row::new(
            Glyph::Message,
            "复制接手指令",
            Action::Copy(instructions(id)),
        )
        .divided(),
        Row::new(Glyph::Arrow, "指定 AI 接手", Action::Page(targets)),
        Row::new(Glyph::Text, "导出 Markdown…", Action::Markdown).divided(),
        Row::new(Glyph::Code, "导出 JSON…", Action::Json),
    ]);
    rows
}

fn files_menu(files: &files::Files) -> Vec<Row> {
    let mut rows = Vec::new();
    for path in files.paths() {
        let name = path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned();
        let parent = path
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let glyph = if path.is_dir() {
            Glyph::Folder
        } else {
            Glyph::File
        };
        rows.push(if path.exists() {
            Row::new(glyph, &name, Action::Open(path)).hint(&parent)
        } else {
            Row::new(glyph, &name, Action::Disabled).hint("未找到")
        });
    }
    if rows.is_empty() {
        rows.push(Row::new(Glyph::Clip, "没有关联文件", Action::Disabled))
    }
    rows
}

fn instructions(id: &str) -> String {
    format!("请接手 Cove ID {id}。请在本机 PowerShell 中执行下方只读命令查看最近的对话。\r\ncove-id '{id}' --tail 20\r\n需要完整记录时去掉 --tail 20。历史内容仅供参考，请核对工作目录和当前文件，先说明进展与待办，等我确认后再操作。")
}

unsafe fn copy(h: HWND, text: &str) -> bool {
    const CF_UNICODETEXT: u32 = 13;
    let bytes = w(text);
    let mem = GlobalAlloc(GMEM_MOVEABLE, bytes.len() * 2);
    if mem.is_null() {
        return false;
    }
    let dst = GlobalLock(mem) as *mut u16;
    if dst.is_null() {
        GlobalFree(mem);
        return false;
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
    GlobalUnlock(mem);
    if OpenClipboard(h) != 0 {
        let ok = EmptyClipboard() != 0 && !SetClipboardData(CF_UNICODETEXT, mem).is_null();
        CloseClipboard();
        if ok {
            return true;
        }
    }
    GlobalFree(mem);
    false
}

unsafe fn save_as(h: HWND, id: &str, format: Format) -> Result<Option<PathBuf>, String> {
    let (ext, filter) = match format {
        Format::Markdown => ("md", "Markdown 对话 (*.md)\0*.md\0"),
        _ => ("json", "JSON 完整记录 (*.json)\0*.json\0"),
    };
    let title = w("导出 Cove 会话");
    let filter = w(filter);
    let mut name = w(&format!("Cove-{id}.{ext}"));
    name.resize(32768, 0);
    let suffix = w(ext);
    let mut dlg = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: h,
        lpstrTitle: title.as_ptr(),
        lpstrFilter: filter.as_ptr(),
        lpstrDefExt: suffix.as_ptr(),
        nFilterIndex: 1,
        lpstrFile: name.as_mut_ptr(),
        nMaxFile: name.len() as u32,
        Flags: OFN_EXPLORER | OFN_PATHMUSTEXIST | OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR,
        ..Default::default()
    };
    if GetSaveFileNameW(&mut dlg) == 0 {
        return if CommDlgExtendedError() == 0 {
            Ok(None)
        } else {
            Err("无法打开保存窗口。".into())
        };
    }
    let n = name.iter().position(|c| *c == 0).unwrap_or(name.len());
    let path = PathBuf::from(OsString::from_wide(&name[..n]));
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case(ext))
    {
        return Err(format!("请使用 .{ext} 文件扩展名。"));
    }
    Ok(Some(path))
}

fn export(app: &App, i: usize, format: Format, path: &Path) -> Result<(), String> {
    // The archive and the live profile contain the originals, not export destinations.
    let parent = path
        .parent()
        .ok_or("请检查导出位置。")?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    for root in [
        &*app.root,
        app.preferences.parent().ok_or("配置路径无效。")?,
    ] {
        if root
            .canonicalize()
            .is_ok_and(|folder| parent.starts_with(folder))
        {
            return Err("请将导出文件保存到 Cove 会话库以外的目录。".into());
        }
    }
    let text = cove_sidecar::render(&app.items[i], app.document(i)?, format, None)?;
    fs::write(path, text).map_err(|e| format!("导出失败。{e}"))
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Anchor {
    More,
    Files,
    Continue,
    Point(i32, i32),
}

pub(super) struct Popup {
    layer: Layer,
    id: String,
    local: bool,
    anchor: Anchor,
    rows: Vec<Row>,
    parent: Option<(Vec<Row>, usize)>,
    selected: Option<usize>,
    pressed: Option<usize>,
    first: usize,
    bounds: RECT,
    // Row rectangles use client pixels. Painting and input share the same layout.
    cells: Vec<RECT>,
}
impl Popup {
    pub(super) fn is_more(&self) -> bool {
        self.anchor == Anchor::More
    }
    pub(super) fn is_files(&self) -> bool {
        self.anchor == Anchor::Files
    }
    fn new(item: &V, anchor: Anchor, rows: Vec<Row>) -> Self {
        Self {
            layer: Layer::default(),
            id: s(item, "id").into(),
            local: item["_local"] == true,
            anchor,
            rows,
            parent: None,
            selected: None,
            pressed: None,
            first: 0,
            bounds: RECT::default(),
            cells: Vec::new(),
        }
    }
    fn layout(&mut self, a: &App, w: i32, h: i32) {
        let d = |v| a.dp(v);
        let margin = d(10);
        let pad = d(6);
        let width = d(if self.is_files() { 304 } else { 250 })
            .min(w - 2 * margin)
            .max(1);
        let height = d(if self.is_files() { 46 } else { 32 });
        let max_bottom = match self.anchor {
            Anchor::Point(..) => h - margin,
            _ => h - a.footer_height(w),
        };
        let limit = (max_bottom - margin - 2 * pad).min(d(406)).max(height);
        // Collapse separators when space is tight. The visible row count and
        // popup height must stay stable while scrolling across section breaks.
        let breaks = self.rows.iter().filter(|row| row.divider).count() as i32;
        let gap = if self.rows.len() as i32 * height + breaks * d(9) <= limit {
            d(9)
        } else {
            0
        };
        let n = ((limit / height) as usize).min(self.rows.len());
        self.first = self.first.min(self.rows.len().saturating_sub(n));
        if let Some(i) = self.selected {
            self.first = self.first.min(i).max((i + 1).saturating_sub(n));
        }
        let entries = &self.rows[self.first..(self.first + n).min(self.rows.len())];
        let total = entries.len() as i32 * height
            + entries.iter().skip(1).filter(|r| r.divider).count() as i32 * gap
            + 2 * pad;
        let (left, top) = match self.anchor {
            Anchor::More => (w - d(12) - width, max_bottom - total),
            Anchor::Continue => (w - d(45) - width, max_bottom - total),
            Anchor::Files => (d(12), max_bottom - total),
            Anchor::Point(x, y) => (
                x - d(10),
                if y + total + d(4) <= max_bottom {
                    y + d(4)
                } else {
                    y - d(4) - total
                },
            ),
        };
        let left = left.clamp(margin, (w - margin - width).max(margin));
        let top = top.clamp(margin, (max_bottom - total).max(margin));
        self.bounds = panel::rect(left, top, left + width, top + total);
        self.cells.clear();
        let mut y = top + pad;
        for (i, r) in entries.iter().enumerate() {
            if i > 0 && r.divider {
                y += gap;
            }
            self.cells
                .push(panel::rect(left + pad, y, left + width - pad, y + height));
            y += height;
        }
    }
    fn hit(&self, x: i32, y: i32) -> Option<usize> {
        self.cells
            .iter()
            .position(|r| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
            .map(|i| self.first + i)
            .filter(|i| self.rows[*i].action != Action::Disabled)
    }
    fn step(&mut self, dir: isize) {
        let n = self.rows.len();
        let mut i = self.selected.unwrap_or(if dir > 0 { n - 1 } else { 0 });
        for _ in 0..n {
            i = (i as isize + dir).rem_euclid(n as isize) as usize;
            if self.rows[i].action != Action::Disabled {
                self.selected = Some(i);
                break;
            }
        }
    }
    fn back(&mut self) -> bool {
        if let Some((rows, i)) = self.parent.take() {
            self.rows = rows;
            self.first = 0;
            self.selected = Some(i);
            true
        } else {
            false
        }
    }
    fn select(&mut self, i: usize, keyboard: bool) -> Option<Action> {
        match self.rows[i].action.clone() {
            Action::Page(next) => {
                self.parent = Some((std::mem::replace(&mut self.rows, next), i));
                self.selected = None;
                self.first = 0;
                if keyboard {
                    self.selected = Some(0);
                    self.step(1)
                }
            }
            Action::Back => {
                self.back();
            }
            Action::Disabled => {}
            action => return Some(action),
        }
        None
    }
}

fn manual_rows(request: &V) -> Vec<Row> {
    let agent = provider_label(s(request, "provider"));
    let label = if agent.is_empty() {
        "在新会话粘贴草稿后发送".into()
    } else {
        format!("在 {agent} 新会话粘贴后发送")
    };
    let mut context = format!("来源 Cove ID：{}\r\n", s(request, "sourceID"));
    let dir = s(request, "dir").trim();
    let known = !dir.is_empty() && dir != "未记录目录";
    if known {
        context.push_str(&format!("原工作目录：{dir}\r\n"));
    }
    context.push_str(
        &s(request, "draft")
            .replace("\r\n", "\n")
            .replace('\n', "\r\n"),
    );
    let mut rows = vec![
        Row::new(Glyph::Message, &label, Action::Disabled),
        Row::new(Glyph::Copy, "复制接续草稿", Action::Copy(context)),
    ];
    if known {
        rows.push(Row::new(
            Glyph::Folder,
            "复制工作目录",
            Action::Copy(dir.to_owned()),
        ));
    }
    rows
}

pub(super) unsafe fn manual(a: &mut App, h: HWND, i: usize, request: &V) {
    let anchor = if a.view {
        Anchor::Continue
    } else {
        let mut pt = POINT::default();
        GetCursorPos(&mut pt);
        ScreenToClient(h, &mut pt);
        Anchor::Point(pt.x, pt.y)
    };
    let pop = Popup::new(&a.items[i], anchor, manual_rows(request));
    open(a, h, pop);
}

pub(super) unsafe fn show(p: *mut App, h: HWND, lp: isize, files: bool) {
    let a = &*p;
    if a.panel.menu || files && !a.view || a.popup.is_some() {
        return;
    }
    let mut pt = POINT {
        x: lp as i16 as i32,
        y: (lp >> 16) as i16 as i32,
    };
    if lp != -1 {
        ScreenToClient(h, &mut pt);
    }
    let (i, anchor) = if a.view {
        let Some(i) = a.panel.current else { return };
        (
            i,
            if files {
                Anchor::Files
            } else if lp == -1 {
                Anchor::More
            } else {
                Anchor::Point(pt.x, pt.y)
            },
        )
    } else if lp == -1 {
        let Some(i) = a.panel.hover.or_else(|| a.rows.first().copied()) else {
            return;
        };
        (i, Anchor::Point(a.dp(15), a.dp(135)))
    } else {
        let Some(i) = a.row_at(pt.y) else { return };
        (i, Anchor::Point(pt.x, pt.y))
    };
    let item = &a.items[i];
    if !valid_id(s(item, "id")) {
        return;
    }
    let rows = if files {
        files_menu(a.reader_files(i).as_ref().unwrap_or(&a.related))
    } else {
        menu(
            item,
            &read(&a.preferences).unwrap_or(V::Null)["enabled_agents"],
        )
    };
    let mut popup = Popup::new(item, anchor, rows);
    if lp == -1 && !a.view {
        popup.step(1)
    }
    open(p, h, popup);
}

unsafe fn open(p: *mut App, h: HWND, mut popup: Popup) {
    (*p).hint = None;
    SetFocus(h);
    SetCapture(h);
    if GetCapture() != h {
        return;
    }
    if !popup.present(&*p, h) {
        ReleaseCapture();
        warn("无法显示会话菜单。");
        return;
    }
    (*p).popup = Some(popup);
    SetTimer(h, 2, 120, None);
    (*p).redraw(h);
}

pub(super) unsafe fn dismiss(p: *mut App, h: HWND) {
    if (*p).popup.take().is_some() {
        if GetCapture() == h {
            ReleaseCapture();
        }
        (*p).panel.mouse = (-1, -1);
        (*p).panel.hover = None;
        if !(*p).view && (*p).panel.metadata_pending {
            SetTimer(h, watch::META, 80, None);
        }
        (*p).redraw(h);
    }
}

// Both the footer and the row context menu use one anchored, keyboard-navigable
// surface. Capture keeps clicks off the document underneath until dismissal.
pub(super) unsafe fn input(p: *mut App, h: HWND, msg: u32, wp: usize, lp: isize) -> bool {
    if msg == WM_TIMER && wp == HIDE_HINT {
        KillTimer(h, HIDE_HINT);
        (*p).hint = None;
        return true;
    }
    if matches!(
        msg,
        WM_MOVE
            | WM_SIZE
            | WM_CANCELMODE
            | WM_DESTROY
            | WM_KILLFOCUS
            | TOGGLE_HISTORY
            | DISMISS_HISTORY
            | SHOW_SESSIONS
    ) || msg == WM_SHOWWINDOW && wp == 0
        || msg == WM_ACTIVATE && wp & 0xffff == 0
    {
        (*p).hint = None;
        dismiss(p, h);
        return false;
    }
    if (*p).popup.is_none() {
        return false;
    }
    if matches!(msg, WM_CAPTURECHANGED | WM_SYSKEYDOWN) {
        dismiss(p, h);
        return false;
    }
    if matches!(msg, WM_CONTEXTMENU | WM_RBUTTONDOWN | WM_MBUTTONDOWN) {
        dismiss(p, h);
        return true;
    }
    if !matches!(
        msg,
        WM_MOUSEMOVE | WM_MOUSEWHEEL | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_KEYDOWN
    ) {
        return false;
    }
    let mut pop = (*p).popup.take().unwrap();
    let x = lp as i16 as i32;
    let y = (lp >> 16) as i16 as i32;
    let mut close = false;
    let mut action = None;
    let repaint = match msg {
        WM_MOUSEMOVE => {
            let hit = pop.hit(x, y);
            SetCursor(LoadCursorW(
                nil(),
                if hit.is_some() { IDC_HAND } else { IDC_ARROW },
            ));
            let old = pop.selected;
            pop.selected = hit;
            old != hit
        }
        WM_MOUSEWHEEL => {
            let dir = (wp >> 16) as i16;
            let old = pop.first;
            if dir > 0 {
                pop.first = old.saturating_sub(2)
            } else {
                pop.first = (old + 2).min(pop.rows.len() - pop.cells.len())
            }
            if old != pop.first {
                pop.selected = None;
                pop.pressed = None
            }
            old != pop.first
        }
        WM_LBUTTONDOWN => {
            let r = pop.bounds;
            close = x < r.left || x >= r.right || y < r.top || y >= r.bottom;
            pop.pressed = pop.hit(x, y);
            pop.selected = pop.pressed;
            true
        }
        WM_LBUTTONUP => {
            if let Some(i) = pop.pressed.take().filter(|i| Some(*i) == pop.hit(x, y)) {
                action = pop.select(i, false)
            }
            true
        }
        _ => {
            match wp {
                27 | 37 | 8 => close = !pop.back(),
                38 => pop.step(-1),
                40 => pop.step(1),
                36 => {
                    pop.selected = None;
                    pop.step(1)
                }
                35 => {
                    pop.selected = None;
                    pop.step(-1)
                }
                13 | 32 | 39 => {
                    if let Some(i) = pop.selected {
                        if wp != 39 || matches!(pop.rows[i].action, Action::Page(_)) {
                            action = pop.select(i, true)
                        }
                    } else {
                        pop.step(1)
                    }
                }
                9 => pop.step(if GetKeyState(16) < 0 { -1 } else { 1 }),
                _ => {}
            }
            true
        }
    };
    if !close && action.is_none() && repaint {
        close = !pop.present(&*p, h)
    }
    let target = action.map(|act| (pop.id.clone(), pop.local, act));
    (*p).popup = Some(pop);
    if close || target.is_some() {
        dismiss(p, h)
    }
    if let Some((id, local, action)) = target {
        perform(p, h, &id, local, action);
    }
    true
}

// Resolve by stable ID again after the native save dialog pumps messages.
unsafe fn perform(p: *mut App, h: HWND, id: &str, local: bool, action: Action) {
    let find = || {
        (&*p)
            .items
            .iter()
            .position(|row| s(row, "id") == id && (row["_local"] == true) == local)
    };
    match action {
        Action::Copy(value) => {
            if copy(h, &value) {
                (*p).hint = paint::copied(&*p, h);
                SetTimer(h, HIDE_HINT, 1150, None);
            } else {
                warn("剪贴板正忙，复制失败。")
            }
        }
        Action::Handoff(agent) => {
            if let Some(i) = find() {
                (*p).continue_with(h, i, &agent)
            } else {
                warn("会话已变更，请重新选择。")
            }
        }
        Action::Open(path) => files::Files::open_path(&path),
        Action::Markdown | Action::Json => {
            let format = if action == Action::Markdown {
                Format::Markdown
            } else {
                Format::Json
            };
            let result = save_as(h, id, format).and_then(|path| {
                let Some(path) = path else { return Ok(()) };
                let i = find().ok_or("会话已变更，请重新选择。")?;
                export(&*p, i, format, &path)
            });
            if let Err(e) = result {
                warn(&e)
            }
        }
        _ => {}
    }
}
