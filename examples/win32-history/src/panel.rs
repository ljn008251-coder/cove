use super::*;
mod search;
mod toolbar;
use rows::{index, logo, name, shortened};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
// Cove internal/components/theme.go NewPalette, neutral OKLCH roles.
// Keep the Windows-rendered dark values for the existing panel.
thread_local! {pub(super) static DARK: Cell<bool>=const{Cell::new(true)};}
pub(super) fn color(dark: u32, light: u32) -> u32 {
    if DARK.get() {
        dark
    } else {
        light
    }
}
pub(super) fn border() -> u32 {
    color(0x2c2c2c, 0xe6e6e6)
}
#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Tab {
    #[default]
    Recent,
    History,
    Brief,
}
struct Branch {
    start: usize,
    end: usize,
    key: String,
    label: String,
    root: bool,
}
impl Branch {
    fn single(&self) -> bool {
        !self.root && self.start + 1 == self.end
    }
}

#[derive(Default)]
struct Metadata {
    stamp: String,
    preview: String,
    activity: Option<i64>,
    body: Vec<search::Message>,
}

// RFC 3339 times in imported logs have different offsets and fractional precision.
fn activity_key(raw: &str) -> Option<i64> {
    use windows_sys::Win32::System::Time::SystemTimeToFileTime;
    let part = |i, n| raw.get(i..i + n)?.parse::<u16>().ok();
    let local = SYSTEMTIME {
        wYear: part(0, 4)?,
        wMonth: part(5, 2)?,
        wDay: part(8, 2)?,
        wHour: part(11, 2)?,
        wMinute: part(14, 2)?,
        wSecond: part(17, 2)?,
        ..Default::default()
    };
    let mut ft = FILETIME::default();
    if unsafe { SystemTimeToFileTime(&local, &mut ft) } == 0 {
        return None;
    }
    let mut suffix = raw.get(19..)?;
    let mut fraction = 0;
    if let Some(tail) = suffix.strip_prefix('.') {
        let digits = tail.bytes().take_while(u8::is_ascii_digit).count();
        let n = digits.min(7);
        fraction = tail[..n].parse::<i64>().ok()? * 10_i64.pow(7 - n as u32);
        suffix = &tail[digits..];
    }
    let offset = match suffix {
        "Z" | "z" | "" => 0,
        v if v.len() == 6 && v.as_bytes()[3] == b':' && v.starts_with(['+', '-']) => {
            let h = v.get(1..3)?.parse::<i64>().ok()?;
            let m = v.get(4..)?.parse::<i64>().ok()?;
            if h > 23 || m > 59 {
                return None;
            }
            (h * 60 + m) * if v.starts_with('-') { -1 } else { 1 }
        }
        _ => return None,
    };
    let ticks = (i64::from(ft.dwHighDateTime) << 32) | i64::from(ft.dwLowDateTime);
    Some(ticks + fraction - offset * 600_000_000)
}
fn directory_name(path: &str, brief: &str) -> String {
    if path.starts_with("多目录 ·") {
        return "多个工作目录".into();
    }
    let last = path.rsplit(['\\', '/']).next().unwrap_or(path);
    if path.contains(r"\.qwenworkcn\")
        || path.contains(r"\Temp\")
        || path.contains(r"\chat-scratch\")
        || last.starts_with("run-")
        || last.starts_with("dsh-session-")
    {
        return brief.to_string();
    }
    if last == "workspace" && path.contains("dsh") {
        return "DSH 工作区".into();
    }
    if last == "workspaces" {
        return "Orca 工作区".into();
    }
    if last == "bot" {
        return "Orca Bot".into();
    }
    if last.is_empty() {
        path.into()
    } else {
        last.into()
    }
}
#[derive(Default)]
pub struct Panel {
    meta: Vec<Metadata>,
    pub current: Option<usize>,
    raw: bool,
    pages: pages::Pages,
    reader_width: i32,
    pub hover: Option<usize>,
    pub scroll: i32,
    pub drag: Option<i32>,
    pub menu: bool,
    pub group: usize,
    tab: Tab,
    folders: Vec<Branch>,
    expanded: BTreeSet<String>,
    local_stamp: Option<Vec<(String, Option<std::time::SystemTime>, u64)>>,
    pub(super) local_pending: bool,
    loaded: Vec<bool>,
    pub(super) metadata_pending: bool,
    hits: std::collections::HashMap<usize, search::Hit>,
    pub(super) briefs: Vec<String>,
    pub folds: [bool; 2],
    pub editing: bool,
    pub search: String,
    pub fonts: [HFONT; 6],
    pub search_bg: HBRUSH,
    pub mouse: (i32, i32),
    pub wheel: i32,
}
fn excerpt(x: &str) -> String {
    let x = x.rsplit_once("# My request:").map(|(_, q)| q).unwrap_or(x);
    x.lines()
        .map(|x| x.trim().trim_start_matches(['#', '-', '>', '*', ' ']))
        .find(|s| {
            !s.is_empty()
                && !s.starts_with(['<', '{', '[', '\u{0060}'])
                && ![
                    "AGENTS.md",
                    "Everything before this",
                    "The following",
                    "Please summarize",
                    "You are tasked",
                    "Files mentioned",
                    "Response annotations",
                    "My request:",
                    ":codex-annotation",
                    "Side conversation",
                    "Do not continue",
                    "Run a DSH-style",
                    "Image attachment",
                    "Distinguish instructions",
                    "You are ",
                    "session id:",
                ]
                .iter()
                .any(|v| s.starts_with(v))
        })
        .unwrap_or("")
        .chars()
        .take(135)
        .collect::<String>()
        .replace(['*', '\u{0060}'], "")
        .replace(['\t', '\0'], " ")
}
fn meta(root: &Path, t: &mut V) -> Metadata {
    let Ok(mut d) = read(&root.join(format!("{}.json", s(t, "id")))) else {
        return Default::default();
    };
    if s(&d, "thread_id") != s(t, "id") {
        return Default::default();
    }
    let Some(messages) = d.get_mut("messages").and_then(V::as_array_mut) else {
        return Default::default();
    };
    let original = name(t);
    if s(t, "custom_title").is_empty()
        && [
            "# Files mentioned",
            "# Response annotations",
            "New session - ",
            "Side conversation",
            "Do not continue",
            "Run a DSH-style",
            "<",
            "session id:",
        ]
        .iter()
        .any(|start| original.starts_with(start))
    {
        if let Some(q) = messages
            .iter()
            .filter(|m| m["is_user"] == true)
            .map(|m| excerpt(s(m, "text")))
            .find(|x| !x.is_empty() && !x.starts_with("New session - "))
        {
            t["custom_title"] = V::String(q);
        } else if original.starts_with("Run a DSH-style") {
            t["custom_title"] = V::String("Antigravity 会话标题同步".into());
        } else if original.starts_with("Side conversation") {
            t["custom_title"] = V::String("旁支对话".into());
        }
    }
    if let Some(m) = messages.iter().find(|m| m["is_user"] == true) {
        let x = s(m, "text");
        if x.starts_with("Side conversation boundary") && name(t).starts_with("Do not continue") {
            t["_brief"] = V::String("旁支对话".into());
        }
        let numbers = |marker: &str| {
            x.split(marker)
                .skip(1)
                .filter_map(|v| {
                    v.split(|c: char| !c.is_ascii_digit())
                        .next()?
                        .parse::<u32>()
                        .ok()
                })
                .collect::<BTreeSet<_>>()
        };
        if x.starts_with("你在为《高性价比人生指南》") {
            let ns = numbers(r"\chunks\ch");
            if let (Some(a), Some(b)) = (ns.first(), ns.last()) {
                t["_brief"] = V::String(format!("人生指南 · 第{a}–{b}章"));
            }
        } else if x.starts_with("你是提示词库整理员") {
            if let Some(n) = numbers("batch-").first() {
                t["_brief"] = V::String(format!("提示词库 · 第{n}批"));
            }
        }
    }
    let (activity, stamp) = messages
        .iter()
        .map(|m| s(m, "created_at"))
        .filter_map(|v| activity_key(v).map(|k| (k, v)))
        .max_by_key(|&(k, _)| k)
        .or_else(|| {
            let v = s(t, "_activity");
            activity_key(v).map(|k| (k, v))
        })
        .map(|(k, v)| (Some(k), v))
        .unwrap_or_default();
    let preview = messages
        .iter()
        .rev()
        .take(8)
        .map(|m| excerpt(s(m, "text")))
        .find(|v| !v.is_empty() && v != &name(t))
        .unwrap_or_else(|| format!("{} 条消息", messages.len()));
    Metadata {
        stamp: stamp.to_owned(),
        preview,
        activity,
        body: messages.iter_mut().map(search::Message::take).collect(),
    }
}
fn brief(t: &V) -> String {
    if let Some(v) = t["_brief"].as_str() {
        return v.into();
    }
    let title = name(t);
    let raw = title.trim_start_matches(['"', '“', ' ', '#']);
    let raw = raw
        .strip_prefix("@[")
        .and_then(|x| x.split_once(']'))
        .map(|(path, rest)| {
            if rest.trim().is_empty() {
                path.rsplit(['/', '\\']).next().unwrap_or(path)
            } else {
                rest.trim()
            }
        })
        .unwrap_or(raw);
    for (prefix, label) in [
        ("你在为《高性价比人生指南》", "人生指南 · 拆书摘要"),
        ("你是提示词库整理员", "提示词库 · 卡片整理"),
        ("Run a DSH-style", "会话标题同步"),
        ("<session_context>", "Gemini 会话初始化"),
        ("请仅返回最终交付物正文", "任务复核"),
    ] {
        if raw.starts_with(prefix) {
            return label.into();
        }
    }
    let raw = raw
        .split_once("[http")
        .filter(|(q, _)| !q.trim().is_empty())
        .map_or(raw, |(q, _)| q);
    let raw = raw.strip_prefix("https://github.com/").unwrap_or(raw);
    let raw = raw
        .split_once(['，', '。', '？', '；'])
        .filter(|(q, _)| q.chars().count() >= 8)
        .map_or(raw, |(q, _)| q);
    let raw = [
        "请帮我",
        "帮我",
        "给我",
        "有没有办法可以",
        "有没有其他的方法，可以",
        "我想",
    ]
    .iter()
    .find_map(|p| raw.strip_prefix(p))
    .unwrap_or(raw);
    let clean = raw
        .replace("修复一下", "修复")
        .replace("有没有办法", "如何")
        .replace("这个软件", "软件")
        .replace("的问题", "问题");
    let short = clean.trim().trim_end_matches(['。', '，', '"', '”']).trim();
    if short.is_empty() {
        title
    } else {
        short.into()
    }
}
pub(super) fn rect(x: i32, y: i32, r: i32, b: i32) -> RECT {
    RECT {
        left: x,
        top: y,
        right: r,
        bottom: b,
    }
}
pub(super) unsafe fn fill(dc: HDC, r: RECT, c: u32, radius: i32) {
    let brush = CreateSolidBrush(c);
    if radius > 0 {
        let prev = SelectObject(dc, brush);
        let pen = SelectObject(dc, GetStockObject(NULL_PEN));
        RoundRect(
            dc,
            r.left,
            r.top,
            r.right + 1,
            r.bottom + 1,
            radius * 2,
            radius * 2,
        );
        SelectObject(dc, pen);
        SelectObject(dc, prev);
    } else {
        FillRect(dc, &r, brush);
    }
    DeleteObject(brush);
}
pub(super) unsafe fn text(dc: HDC, font: HFONT, color: u32, mut r: RECT, x: &str, flags: u32) {
    SelectObject(dc, font);
    SetTextColor(dc, color);
    DrawTextW(
        dc,
        w(x).as_mut_ptr(),
        -1,
        &mut r,
        DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS | flags,
    );
}
impl Panel {
    fn tree(&self) -> bool {
        self.tab == Tab::History && self.search.trim().is_empty()
    }
    pub(super) fn only_recent(&self) -> bool {
        self.tab == Tab::Recent && !self.loaded.is_empty()
    }
}
impl App {
    pub fn dp(&self, n: i32) -> i32 {
        (n * self.scale + 50) / 100
    }
    pub unsafe fn init_panel(&mut self) {
        let p = &mut self.panel;
        for (j, size) in [14, 12, 16, 13, 14, 12].into_iter().enumerate() {
            p.fonts[j] = CreateFontW(
                -(size * self.scale + 50) / 100,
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
                // Keep small, high-contrast toolbar labels neutral on both themes.
                u32::from(if j == toolbar::LABEL_FONT {
                    ANTIALIASED_QUALITY
                } else {
                    CLEARTYPE_QUALITY
                }),
                0,
                w(if j == 4 {
                    "Segoe Fluent Icons"
                } else {
                    "Microsoft YaHei UI"
                })
                .as_ptr(),
            );
        }
        p.search_bg = CreateSolidBrush(color(0x191919, 0xffffff));
        p.mouse = (-1, -1);
        p.meta = (0..self.items.len()).map(|_| Metadata::default()).collect();
        p.loaded = vec![false; self.items.len()];
        p.briefs = vec![String::new(); self.items.len()];
        if self.collapsed {
            // The rail needs theme, geometry and IDs, not a full text index.
            p.local_pending = true;
            self.history_preferences();
        } else {
            self.reload_local();
        }
    }
    pub(super) fn history_preferences(&mut self) -> Option<V> {
        let mut prefs = read(&self.preferences).ok()?;
        let _ = cove_sidecar::merge_session_ids(
            &self.preferences,
            &mut prefs,
            !cfg!(test) && !self.owner.is_null(),
        );
        self.nav.configure(&prefs);
        Some(prefs)
    }
    pub(super) fn reload_local(&mut self) -> bool {
        self.panel.local_pending = false;
        let Some(prefs) = self.history_preferences() else {
            return false;
        };
        let Some(threads) = prefs["threads"].as_array() else {
            return false;
        };
        let root = self.preferences.with_file_name("threads");
        let old: std::collections::HashMap<_, _> = self
            .panel
            .local_stamp
            .as_ref()
            .into_iter()
            .flatten()
            .enumerate()
            .map(|(i, x)| (x.0.clone(), (i, x.clone())))
            .collect();
        let archived = self.panel.loaded.len();
        let archived_ids: BTreeSet<_> = self.items[..archived].iter().map(|t| s(t, "id")).collect();
        let mut stamp = Vec::new();
        let mut local = Vec::new();
        for t in threads {
            let id = s(t, "id");
            if !valid_id(id) || archived_ids.contains(id) {
                continue;
            }
            let Ok(m) = fs::metadata(root.join(format!("{id}.json"))) else {
                continue;
            };
            stamp.push((
                format!(
                    "{id} {} {} {:?} {}",
                    title(t),
                    client(t),
                    cove_sidecar::native_ids(t),
                    s(t, "worktree_path")
                ),
                m.modified().ok(),
                m.len(),
            ));
            let mut t = t.clone();
            t["_local"] = V::Bool(true);
            local.push(t);
        }
        if self.panel.local_stamp.as_ref() == Some(&stamp) {
            return false;
        }
        let mut updated = Vec::new();
        for (mut t, st) in local.into_iter().zip(&stamp) {
            let entry = if let Some((idx, _)) = old.get(&st.0).filter(|(_, x)| x == st) {
                let i = archived + idx;
                (
                    std::mem::take(&mut self.items[i]),
                    std::mem::take(&mut self.panel.meta[i]),
                    std::mem::take(&mut self.panel.briefs[i]),
                )
            } else {
                let info = meta(&root, &mut t);
                let short = brief(&t);
                (t, info, short)
            };
            updated.push(entry);
        }
        self.panel.local_stamp = Some(stamp);
        self.items.truncate(archived);
        self.panel.meta.truncate(archived);
        self.panel.briefs.truncate(archived);
        for (t, info, short) in updated {
            self.items.push(t);
            self.panel.meta.push(info);
            self.panel.briefs.push(short);
        }
        true
    }
    fn header(&self) -> i32 {
        self.dp(if self.panel.tree() { 39 } else { 32 })
    }
    fn step(&self) -> i32 {
        self.dp(
            if self.panel.tab == Tab::Brief && self.panel.search.trim().is_empty() {
                33
            } else {
                57
            },
        )
    }
    pub(super) fn open_history_tab(&mut self) {
        self.select_tab(Tab::History, 0);
    }
    fn select_tab(&mut self, tab: Tab, group: usize) {
        if self.panel.tab != tab {
            self.panel.expanded.clear();
            self.panel.search.clear();
        }
        self.panel.tab = tab;
        self.panel.group = group;
        self.panel.scroll = 0;
        self.panel.folds = [false; 2];
        self.panel.menu = false;
        unsafe { self.refresh() }
    }
    fn blocks(&self) -> Vec<(usize, usize, i32, bool)> {
        if !self.panel.search.trim().is_empty() {
            // Search is one ranked list, regardless of pin or directory.
            return vec![
                (0, 0, 0, true),
                (0, self.rows.len(), 0, self.panel.folds[1]),
            ];
        }
        if self.panel.tree() {
            let mut y = 0;
            return self
                .panel
                .folders
                .iter()
                .map(|node| {
                    let fold =
                        node.root || node.single() || !self.panel.expanded.contains(&node.key);
                    let row = (node.start, node.end, y, fold);
                    y += self.header()
                        + if fold {
                            0
                        } else {
                            self.step() * (node.end - node.start) as i32
                        };
                    row
                })
                .collect();
        }
        let n = self
            .rows
            .iter()
            .take_while(|&&i| self.pins.contains(s(&self.items[i], "id")))
            .count();
        let below = if n == 0 {
            0
        } else {
            self.dp(37)
                + if self.panel.folds[0] {
                    0
                } else {
                    self.step() * n as i32
                }
        };
        vec![
            (0, n, 0, self.panel.folds[0]),
            (n, self.rows.len(), below, self.panel.folds[1]),
        ]
    }
    pub(super) fn maxscroll(&self, height: i32) -> i32 {
        let mut total = 0;
        for (a, b, y, fold) in self.blocks() {
            if b > a {
                total = y
                    + self.header()
                    + if fold {
                        0
                    } else {
                        self.step() * (b - a) as i32
                    }
            }
        }
        (total + self.dp(139) - height).max(0)
    }
    fn thumb(&self, height: i32) -> (i32, i32) {
        let track = (height - self.dp(140)).max(1);
        let max = self.maxscroll(height);
        if max == 0 {
            return (0, 0);
        }
        let size = (track * track / (track + max)).max(self.dp(46)).min(track);
        (
            self.dp(132) + self.panel.scroll * (track - size) / max,
            size,
        )
    }
    pub(super) fn folder_tip(&self, y: i32) -> Option<usize> {
        if !self.panel.tree() || y < self.dp(130) {
            return None;
        }
        self.blocks().iter().position(|&(_, _, base, _)| {
            let dy = y - self.dp(130) + self.panel.scroll - base;
            dy >= 0 && dy < self.header()
        })
    }
    pub(super) fn folder_label(&self, g: usize) -> Option<&str> {
        self.panel
            .folders
            .get(g)
            .filter(|f| !f.root && !f.single())
            .map(|f| f.key.as_str())
    }
    pub(super) fn row_at(&self, y: i32) -> Option<usize> {
        self.row_hit(y).map(|(i, _)| i)
    }
    fn row_hit(&self, y: i32) -> Option<(usize, i32)> {
        if y < self.dp(130) || self.view || self.panel.menu {
            return None;
        }
        for (g, (a, b, base, fold)) in self.blocks().into_iter().enumerate() {
            let dy = y - self.dp(130) + self.panel.scroll - base - self.header();
            if self.panel.tree()
                && self.panel.folders[g].single()
                && (-self.header()..0).contains(&dy)
            {
                return Some((self.rows[a], y - dy - self.header() + self.header() / 2));
            }
            if dy >= 0
                && !fold
                && dy < (b - a) as i32 * self.step()
                && dy % self.step() < self.step() - self.dp(3)
            {
                return Some((
                    self.rows[a + (dy / self.step()) as usize],
                    y - dy % self.step() + self.dp(17),
                ));
            }
        }
        None
    }
    pub unsafe fn redraw(&self, h: HWND) {
        InvalidateRect(h, nil(), 0);
    }
    fn over_continue(&self, width: i32, x: i32) -> bool {
        (width - self.dp(90)..width - self.dp(46)).contains(&x)
    }
    unsafe fn draw_continue(&self, dc: HDC, width: i32, mid: i32) {
        let d = |v| self.dp(v);
        let r = rect(width - d(89), mid - d(12), width - d(47), mid + d(12));
        let hot = self.over_continue(width, self.panel.mouse.0);
        fill(
            dc,
            r,
            if hot {
                color(0x494949, 0xdddddd)
            } else {
                color(0x303030, 0xeaeaea)
            },
            d(6),
        );
        text(
            dc,
            self.panel.fonts[1],
            color(0xe9e9e9, 0x141414),
            r,
            "继续",
            DT_CENTER,
        );
    }
    fn reader_height(&self, width: i32, height: i32) -> i32 {
        (height - self.dp(71) - self.footer_height(width)).max(2)
    }
    unsafe fn draw_thumb(&self, dc: HDC, width: i32, (ty, th): (i32, i32)) {
        let p = &self.panel;
        let (mx, my) = p.mouse;
        let d = |v| self.dp(v);
        if th > 0 && (p.drag.is_some() || !self.nav.attached() || mx >= 0 && my >= 0) {
            let hot = mx >= width - d(12) && my >= ty && my < ty + th;
            fill(
                dc,
                rect(
                    width - d(if hot || p.drag.is_some() { 7 } else { 5 }),
                    ty,
                    width - d(2),
                    ty + th,
                ),
                if p.drag.is_some() {
                    color(0x8c8c8c, 0x525252)
                } else if hot {
                    color(0x686868, 0x909090)
                } else {
                    color(0x414141, 0xbfbfbf)
                },
                d(4),
            );
        }
    }
    // Use the edit control's wrapped lines so selection and keyboard navigation stay native.
    unsafe fn reader_thumb(&self, width: i32, height: i32) -> (i32, i32, i32, i32) {
        let edit = self.ctrl[4];
        let total = SendMessageW(edit, EM_GETLINECOUNT, 0, 0) as i32;
        let first = SendMessageW(edit, EM_GETFIRSTVISIBLELINE, 0, 0) as i32;
        let mut r = RECT::default();
        SendMessageW(edit, EM_GETRECT, 0, &mut r as *mut _ as isize);
        let dc = GetDC(edit);
        let old = SelectObject(dc, self.panel.fonts[0]);
        let mut metrics = TEXTMETRICW::default();
        GetTextMetricsW(dc, &mut metrics);
        SelectObject(dc, old);
        ReleaseDC(edit, dc);
        let page = ((r.bottom - r.top) / metrics.tmHeight.max(1)).max(1);
        let max = (total - page).max(0);
        if max == 0 {
            return (0, 0, 0, 0);
        }
        let track = self.reader_height(width, height);
        let size = (track * page / total).max(self.dp(46)).min(track);
        let y = self.dp(61) + ((track - size) as i64 * first.min(max) as i64 / max as i64) as i32;
        (y, size, first, max)
    }
    unsafe fn scroll_reader(&self, h: HWND, lines: i32) {
        SendMessageW(self.ctrl[4], EM_LINESCROLL, 0, lines as isize);
        self.redraw(h);
    }
    fn header_hover(&self, width: i32, (x, y): (i32, i32)) -> (bool, bool) {
        let d = |v| self.dp(v);
        (
            x > width - d(40) && (0..d(42)).contains(&y),
            (width - d(97)..width - d(43)).contains(&x) && (d(6)..d(39)).contains(&y),
        )
    }
    fn reader_hover_changed(&self, width: i32, height: i32, next: (i32, i32)) -> bool {
        let prev = self.panel.mouse;
        // Only the scrollbar needs continuous tracking. The transcript is a
        // separate control; moving inside a button doesn't change its image.
        prev.0 < 0
            || prev.1 < 0
            || prev.0.max(next.0) >= width - self.dp(12)
            || self.header_hover(width, prev) != self.header_hover(width, next)
            || self.footer_at(width, height, prev.0, prev.1)
                != self.footer_at(width, height, next.0, next.1)
    }
    pub unsafe fn paint(&self, dc: HDC, width: i32, height: i32) {
        let d = |v| self.dp(v);
        let p = &self.panel;
        let [body, small, heading, semibold, icon, _] = p.fonts;
        let (mx, my) = p.mouse;
        let saved = SaveDC(dc);
        SetBkMode(dc, TRANSPARENT as _);
        let attached = self.nav.attached();
        if attached {
            // Match Cove's sidebar card. Only the upper-left corner is rounded.
            let radius = d(15);
            let edge = d(1);
            fill(dc, rect(0, 0, width, height), color(0x0e0e0e, 0xf8f8f8), 0);
            fill(
                dc,
                rect(0, 0, width + radius, height + radius),
                color(0x232323, 0xe6e6e6),
                radius,
            );
            fill(
                dc,
                rect(edge, edge, width + radius, height + radius),
                color(0x141414, 0xffffff),
                radius - edge,
            );
            fill(
                dc,
                rect(width - edge, 0, width, height),
                color(0x232323, 0xe6e6e6),
                0,
            );
        } else {
            fill(dc, rect(0, 0, width, height), color(0x141414, 0xffffff), 0);
            fill(dc, rect(0, 0, width, d(43)), color(0x0e0e0e, 0xf8f8f8), 0);
            fill(
                dc,
                rect(0, d(43), width, d(44)),
                color(0x232323, 0xf0f0f0),
                0,
            );
        }

        let tx = |f, c, x, y, r, b, t: &str| text(dc, f, c, rect(x, y, r, b), t, 0);
        let center = |f, c, x, y, r, b, t: &str| text(dc, f, c, rect(x, y, r, b), t, DT_CENTER);
        let (close_hot, raw_hot) = self.header_hover(width, p.mouse);
        if !attached || self.view {
            if close_hot {
                fill(
                    dc,
                    rect(width - d(39), d(8), width - d(9), d(38)),
                    color(0x232323, 0xf0f0f0),
                    d(7),
                );
            }
            center(
                icon,
                color(0xb4b4b4, 0x585858),
                width - d(40),
                0,
                width - d(8),
                d(46),
                "\u{e711}",
            );
        }
        if self.view {
            let i = p.current.unwrap();
            tx(
                icon,
                color(0xe9e9e9, 0x141414),
                d(15),
                0,
                d(39),
                d(48),
                "\u{e72b}",
            );
            tx(
                semibold,
                color(0xe9e9e9, 0x141414),
                d(40),
                0,
                width - d(103),
                d(48),
                &name(&self.items[i]),
            );
            fill(
                dc,
                rect(d(14), d(49), width - d(14), d(49) + 1),
                color(0x232323, 0xf0f0f0),
                0,
            );
            fill(
                dc,
                rect(width - d(96), d(9), width - d(45), d(36)),
                if raw_hot {
                    color(0x353535, 0xe5e5e5)
                } else {
                    color(0x222222, 0xeeeeee)
                },
                d(7),
            );
            center(
                small,
                color(0xdddddd, 0x333333),
                width - d(96),
                d(9),
                width - d(45),
                d(36),
                if p.raw { "预览" } else { "原文" },
            );
            self.draw_footer(dc, width, height, i);
            let (ty, th, _, _) = self.reader_thumb(width, height);
            self.draw_thumb(dc, width, (ty, th));
            RestoreDC(dc, saved);
            return;
        }
        tx(
            heading,
            color(0xe9e9e9, 0x141414),
            if attached { d(25) } else { d(16) },
            0,
            d(105),
            d(50),
            "历史记录",
        );
        let count = self.rows.len().to_string();
        if attached {
            text(
                dc,
                small,
                color(0x8c8c8c, 0x747474),
                rect(d(107), 0, width - d(25), d(50)),
                &count,
                DT_RIGHT,
            );
        } else {
            tx(
                small,
                color(0xb4b4b4, 0x585858),
                d(91),
                d(2),
                width - d(44),
                d(46),
                &count,
            );
        }
        let right = width - d(54);
        fill(
            dc,
            rect(d(15), d(52), right, d(83)),
            if p.editing {
                color(0x484848, 0xc4c4c4)
            } else {
                color(0x2c2c2c, 0xe6e6e6)
            },
            d(9),
        );
        fill(
            dc,
            rect(d(15) + d(1), d(52) + d(1), right - d(1), d(83) - d(1)),
            color(0x191919, 0xffffff),
            d(9),
        );
        tx(
            icon,
            color(0xb4b4b4, 0x585858),
            d(24),
            d(52),
            d(44),
            d(86),
            "\u{e721}",
        );
        if !p.editing && p.search.is_empty() {
            tx(
                body,
                color(0x8c8c8c, 0x747474),
                d(45),
                d(52),
                right - d(6),
                d(86),
                "搜标题、正文、来源或目录",
            );
        }
        if !p.search.is_empty() {
            center(
                icon,
                color(0xb4b4b4, 0x585858),
                right - d(29),
                d(52),
                right,
                d(86),
                "\u{e711}",
            );
        }
        let active = p.menu || p.group > 0;
        fill(
            dc,
            rect(width - d(46), d(52), width - d(15), d(83)),
            if active {
                color(0x303030, 0xe8e8e8)
            } else if mx >= width - d(47) && my >= d(52) && my < d(86) {
                color(0x2c2c2c, 0xe6e6e6)
            } else {
                color(0x191919, 0xffffff)
            },
            d(9),
        );
        center(
            icon,
            if active {
                color(0xb4b4b4, 0x585858)
            } else {
                color(0xe9e9e9, 0x141414)
            },
            width - d(47),
            d(52),
            width - d(13),
            d(86),
            "\u{e700}",
        );
        let span = width - d(26);
        fill(
            dc,
            rect(d(15), d(92), width - d(15), d(125)),
            color(0x232323, 0xf2f2f2),
            d(10),
        );
        for (k, (title, tab)) in [
            ("最近", Tab::Recent),
            ("历史会话", Tab::History),
            ("简写", Tab::Brief),
        ]
        .into_iter()
        .enumerate()
        {
            let left = d(13) + span * k as i32 / 3;
            let right = d(13) + span * (k as i32 + 1) / 3;
            let active = p.tab == tab;
            if active || (mx >= left && mx < right && my >= d(92) && my < d(125)) {
                fill(
                    dc,
                    rect(left + d(5), d(97), right - d(5), d(120)),
                    if active {
                        color(0x191919, 0xffffff)
                    } else {
                        color(0x292929, 0xe7e7e7)
                    },
                    d(7),
                );
            }
            center(
                body,
                if active {
                    color(0xffffff, 0x141414)
                } else {
                    color(0x8c8c8c, 0x747474)
                },
                left,
                d(92),
                right,
                d(125),
                title,
            );
        }
        let clip = SaveDC(dc);
        IntersectClipRect(dc, 0, d(130), width, height - d(5));
        let size = *([16, 20, 24, 28, 32, 40, 48]
            .iter()
            .min_by_key(|&&v| (v - d(16)).abs())
            .unwrap());
        {
            for (g, (a, b, base, fold)) in self.blocks().into_iter().enumerate() {
                if a == b {
                    continue;
                }
                let y = d(130) + base - p.scroll;
                let directory = p.tree();
                let bottom = y + self.header();
                if bottom > d(130) && y < height {
                    let hot = my >= y && my < bottom && mx >= d(11) && mx < width - d(11);
                    let bg = if hot {
                        color(0x232323, 0xf3f3f3)
                    } else {
                        color(0x141414, 0xffffff)
                    };
                    if hot {
                        fill(
                            dc,
                            rect(d(11), y + d(1), width - d(12), bottom - d(1)),
                            bg,
                            d(9),
                        );
                    }
                    let muted = color(0x8c8c8c, 0x747474);
                    let primary = color(0xe9e9e9, 0x141414);
                    let node = if directory { Some(&p.folders[g]) } else { None };
                    if let Some(n) = node {
                        if n.single() {
                            let i = self.rows[a];
                            let pinned = self.pins.contains(s(&self.items[i], "id"));
                            let edge = width - d(25);
                            let mut end = edge;
                            let mid = (y + bottom) / 2;
                            fill(dc, rect(d(32), y, d(32) + d(1), bottom), border(), 0);
                            if pinned || hot {
                                center(
                                    icon,
                                    if pinned { primary } else { muted },
                                    edge - d(16),
                                    y,
                                    edge,
                                    bottom,
                                    "\u{e718}",
                                );
                                end -= d(22);
                            } else if let Some(day) = p.meta[i].stamp.get(5..10) {
                                text(
                                    dc,
                                    small,
                                    muted,
                                    rect(edge - d(44), y, edge, bottom),
                                    &day.replace('-', "/"),
                                    DT_RIGHT,
                                );
                                end -= d(43);
                            }
                            if p.hover == Some(i) {
                                self.draw_continue(dc, width, mid);
                                end = width - d(94);
                            }
                            tx(
                                body,
                                primary,
                                d(45),
                                mid - d(15),
                                end,
                                mid + d(15),
                                &n.label,
                            );
                            continue;
                        }
                        if n.root {
                            if let Some(id) = index(&self.items[self.rows[a]]) {
                                logo(dc, id, d(25), (y + bottom - size) / 2, size, bg);
                            }
                            tx(body, primary, d(52), y, width - d(76), bottom, &n.label);
                            text(
                                dc,
                                small,
                                muted,
                                rect(width - d(74), y, width - d(43), bottom),
                                &(b - a).to_string(),
                                DT_RIGHT,
                            );
                            center(
                                icon,
                                muted,
                                width - d(37),
                                y,
                                width - d(21),
                                bottom,
                                if p.expanded.contains(&n.key) {
                                    "\u{e70d}"
                                } else {
                                    "\u{e76c}"
                                },
                            );
                            continue;
                        }
                    }
                    let nested = node.is_some_and(|n| !n.root);
                    let left = if nested { d(37) } else { d(17) };
                    let closed = node.map_or(fold, |n| !p.expanded.contains(&n.key));
                    center(
                        icon,
                        muted,
                        left,
                        y,
                        left + d(16),
                        bottom,
                        if closed { "\u{e76c}" } else { "\u{e70d}" },
                    );
                    let (font, ink, start, label) = if let Some(n) = node {
                        center(
                            icon,
                            muted,
                            d(57),
                            y,
                            d(74),
                            bottom,
                            if closed { "\u{e8b7}" } else { "\u{e838}" },
                        );
                        (
                            body,
                            if hot || !closed {
                                primary
                            } else {
                                color(0xbfbfbf, 0x505050)
                            },
                            d(82),
                            n.label.as_str(),
                        )
                    } else {
                        let label = if g == 0 {
                            "置顶"
                        } else if p.group >= 2 {
                            self.groups[p.group - 2].as_str()
                        } else if !p.search.is_empty() {
                            "搜索结果"
                        } else if p.tab == Tab::Recent {
                            "最近"
                        } else {
                            "全部会话"
                        };
                        (semibold, color(0xb4b4b4, 0x585858), d(39), label)
                    };
                    tx(font, ink, start, y, width - d(65), bottom, label);
                    text(
                        dc,
                        small,
                        muted,
                        rect(width - d(63), y, width - d(26), bottom),
                        &(b - a).to_string(),
                        DT_RIGHT,
                    );
                }
                if fold {
                    continue;
                }
                for (k, &i) in self.rows[a..b].iter().enumerate() {
                    let top = bottom + k as i32 * self.step();
                    if top >= height {
                        break;
                    }
                    if top + self.step() <= d(130) {
                        continue;
                    }
                    let t = &self.items[i];
                    let hot = p.hover == Some(i);
                    let bg = if hot {
                        color(0x202020, 0xf4f4f4)
                    } else {
                        color(0x141414, 0xffffff)
                    };
                    fill(
                        dc,
                        rect(d(12), top, width - d(18), top + self.step() - d(4)),
                        bg,
                        d(8),
                    );
                    let inset = if directory { d(83) } else { d(45) };
                    if directory {
                        fill(
                            dc,
                            rect(d(65), top, d(65) + d(1), top + self.step()),
                            border(),
                            0,
                        );
                    } else if let Some(id) = index(t) {
                        logo(dc, id, d(22), top + d(17) - size / 2, size, bg);
                    }
                    let Metadata {
                        stamp: date,
                        preview: sub,
                        ..
                    } = &p.meta[i];
                    let mut edge = width - d(22);
                    if self.pins.contains(s(t, "id")) || hot {
                        tx(
                            icon,
                            if g == 0 {
                                color(0xb4b4b4, 0x585858)
                            } else {
                                color(0xb4b4b4, 0x585858)
                            },
                            edge - d(14),
                            top + d(5),
                            edge + d(2),
                            top + d(29),
                            "\u{e718}",
                        );
                        edge -= d(22);
                    } else if let Some(day) = date.get(5..10) {
                        text(
                            dc,
                            small,
                            color(0x8c8c8c, 0x747474),
                            rect(edge - d(44), top + d(5), edge, top + d(29)),
                            &day.replace('-', "/"),
                            DT_RIGHT,
                        );
                        edge -= d(48);
                    }
                    if hot {
                        self.draw_continue(dc, width, top + d(17));
                        edge = width - d(94);
                    }
                    SelectObject(dc, body);
                    let normal = name(t);
                    let title = shortened(
                        if p.tab == Tab::Brief && !p.briefs[i].is_empty() {
                            &p.briefs[i]
                        } else {
                            &normal
                        },
                        |v| {
                            let mut sz = SIZE::default();
                            let w = w(v);
                            GetTextExtentPoint32W(dc, w.as_ptr(), (w.len() - 1) as _, &mut sz);
                            sz.cx <= edge - inset - 1
                        },
                    );
                    tx(
                        body,
                        color(0xe9e9e9, 0x141414),
                        inset,
                        top + d(4),
                        edge,
                        top + d(28),
                        &title,
                    );
                    if p.tab == Tab::Brief && p.search.trim().is_empty() {
                        continue;
                    }
                    let sub = p
                        .hits
                        .get(&i)
                        .map(|hit| hit.snippet.as_str())
                        .filter(|v| !v.is_empty())
                        .unwrap_or(sub);
                    tx(
                        small,
                        color(0xb4b4b4, 0x585858),
                        inset,
                        top + d(27),
                        width - d(21),
                        top + d(46),
                        sub,
                    );
                }
            }
        }
        if self.rows.is_empty() {
            center(
                body,
                color(0xb4b4b4, 0x585858),
                0,
                d(161),
                width,
                d(198),
                "没有匹配的会话",
            );
        }
        self.draw_thumb(dc, width, self.thumb(height));
        RestoreDC(dc, clip);
        if p.menu {
            let l = width - d(207);
            let end = d(133) + (2 + self.groups.len()) as i32 * d(31);
            fill(
                dc,
                rect(l - 2, d(125), width - d(11), end + 3),
                color(0x2d2d2d, 0xe5e5e5),
                d(11),
            );
            fill(
                dc,
                rect(l, d(126), width - d(12), end + 1),
                color(0x191919, 0xffffff),
                d(10),
            );
            for (i, v) in ["全部来源", "仅置顶"]
                .into_iter()
                .chain(self.groups.iter().map(String::as_str))
                .enumerate()
            {
                let y = d(130) + i as i32 * d(31);
                if mx > l && my >= y && my < y + d(31) {
                    fill(
                        dc,
                        rect(l + d(4), y, width - d(16), y + d(31)),
                        color(0x303030, 0xe8e8e8),
                        d(6),
                    );
                }
                tx(
                    body,
                    color(0xe9e9e9, 0x141414),
                    l + d(14),
                    y,
                    width - d(43),
                    y + d(31),
                    v,
                );
                if p.group == i {
                    tx(
                        icon,
                        color(0xb4b4b4, 0x585858),
                        width - d(39),
                        y,
                        width - d(17),
                        y + d(31),
                        "\u{e73e}",
                    );
                }
            }
        }
        RestoreDC(dc, saved);
    }

    pub unsafe fn layout(&self, h: HWND) {
        let mut r = RECT::default();
        GetClientRect(h, &mut r);
        let d = |n| self.dp(n);
        MoveWindow(self.ctrl[1], d(45), d(59), r.right - d(130), d(21), 1);
        MoveWindow(
            self.ctrl[4],
            d(16),
            d(61),
            (r.right - d(38)).max(1),
            self.reader_height(r.right, r.bottom),
            1,
        );
        ShowWindow(
            self.ctrl[1],
            if !self.view && (self.panel.editing || !self.panel.search.is_empty()) {
                SW_SHOWNA
            } else {
                SW_HIDE
            },
        );
        ShowWindow(self.ctrl[4], if self.view { SW_SHOWNA } else { SW_HIDE });
        self.redraw(h);
    }
    unsafe fn prepare_metadata(&mut self) {
        let recent = self.panel.tab == Tab::Recent;
        let history = self.panel.tab == Tab::History;
        let start = std::time::Instant::now();
        let mut pending = false;
        for i in 0..self.panel.loaded.len() {
            if self.panel.loaded[i] {
                continue;
            }
            let t = &self.items[i];
            let pin = self.pins.contains(s(t, "id"));
            if recent && !pin {
                continue;
            }
            if self.panel.group == 1 && !pin
                || self.panel.group >= 2
                    && self.groups.get(self.panel.group - 2).map(String::as_str) != Some(client(t))
            {
                continue;
            }
            // Load dates once before drawing the tree so expanding a node
            // never changes the order of siblings under the pointer.
            if !recent && !history && start.elapsed().as_millis() >= 5 {
                pending = true;
                break;
            }
            let t = &mut self.items[i];
            self.panel.meta[i] = meta(&self.root, t);
            self.panel.briefs[i] = brief(t);
            self.panel.loaded[i] = true;
        }
        self.panel.metadata_pending = pending;
        if pending {
            let h = GetParent(self.ctrl[1]);
            if !h.is_null() {
                SetTimer(h, watch::META, 16, None);
            }
        }
    }
    pub unsafe fn refresh(&mut self) {
        if self.collapsed {
            self.panel.metadata_pending = true;
            return;
        }
        if self.panel.local_pending && !self.view {
            self.reload_local();
        }
        let mut buf = [0u16; 512];
        let n = GetWindowTextW(self.ctrl[1], buf.as_mut_ptr(), 512);
        let q = String::from_utf16_lossy(&buf[..n as usize]);
        self.prepare_metadata();
        self.filter(&q, self.panel.group);
        let p = &mut self.panel;
        p.folders.clear();
        p.search = q;
        p.hover = None;
        if !p.search.trim().is_empty() {
            return;
        }
        let pinned = |i: usize| self.pins.contains(s(&self.items[i], "id"));
        if p.tab == Tab::History {
            self.rows
                .sort_by_key(|&i| std::cmp::Reverse(p.meta[i].activity));
            use std::collections::BTreeMap;
            let mut clients = BTreeMap::<&str, Vec<usize>>::new();
            for i in self.rows.drain(..) {
                clients.entry(client(&self.items[i])).or_default().push(i);
            }
            let mut clients: Vec<_> = clients.into_iter().collect();
            // Rows already run newest first. Each bucket inherits that order.
            let newest = |(_, v): &(&str, Vec<usize>)| std::cmp::Reverse(p.meta[v[0]].activity);
            clients.sort_by_key(newest);
            for (source, ids) in clients {
                let start = self.rows.len();
                p.folders.push(Branch {
                    start,
                    end: start + ids.len(),
                    key: source.into(),
                    label: source.into(),
                    root: true,
                });
                if !p.expanded.contains(source) {
                    self.rows.extend(ids);
                    continue;
                }
                let mut map = BTreeMap::<&str, Vec<usize>>::new();
                for i in ids {
                    map.entry(s(&self.items[i], "_dir")).or_default().push(i);
                }
                let mut groups: Vec<_> = map.into_iter().collect();
                groups.sort_by_key(newest);
                let mut labels = BTreeMap::<String, usize>::new();
                for (path, ids) in groups {
                    let key = format!("{source} · {path}");
                    let mut label = if ids.len() == 1 {
                        name(&self.items[ids[0]])
                    } else {
                        directory_name(
                            path,
                            if p.briefs[ids[0]].is_empty() {
                                s(&self.items[ids[0]], "title")
                            } else {
                                &p.briefs[ids[0]]
                            },
                        )
                    };
                    let serial = labels.entry(label.clone()).or_default();
                    *serial += 1;
                    if *serial > 1 {
                        label.push_str(&format!("  ({serial})"))
                    }
                    let start = self.rows.len();
                    self.rows.extend(ids);
                    p.folders.push(Branch {
                        start,
                        end: self.rows.len(),
                        key,
                        label,
                        root: false,
                    });
                }
            }
        } else {
            let n = self.rows.iter().take_while(|&&i| pinned(i)).count();
            self.rows[n..].sort_by_key(|&i| std::cmp::Reverse(p.meta[i].activity));
            if p.tab == Tab::Recent {
                self.rows.truncate(n + 20);
            }
        }
    }
    unsafe fn pin(&mut self, i: usize) {
        let key = s(&self.items[i], "id");
        let mut pins = self.pins.clone();
        if !pins.remove(key) {
            pins.insert(key.into());
        }
        let tmp = self.root.join("pins.tmp");
        if fs::write(&tmp, serde_json::to_vec(&pins).unwrap())
            .and_then(|_| fs::rename(tmp, self.root.join("pins.json")))
            .is_ok()
        {
            self.pins = pins;
            self.refresh()
        } else {
            warn("无法写入置顶设置");
        }
    }
    unsafe fn reader_width(&self) -> i32 {
        let mut r = RECT::default();
        GetClientRect(self.ctrl[4], &mut r);
        r.right * 1440 / (GetDpiForWindow(self.ctrl[4]).max(96) as i32)
    }
    pub(super) unsafe fn reader_outdated(&self) -> bool {
        self.panel.reader_width != self.reader_width() && self.sizing.get().is_none()
    }
    pub(super) unsafe fn render_reader(&mut self, keep: bool) {
        let Some(i) = self.panel.current else { return };
        let edit = self.ctrl[4];
        let line = SendMessageW(edit, EM_GETFIRSTVISIBLELINE, 0, 0);
        let count = SendMessageW(edit, EM_GETLINECOUNT, 0, 0).max(1);
        self.panel.reader_width = self.reader_width();
        let rebuild = self.panel.pages.source != Some(i);
        if rebuild {
            self.panel.pages = self
                .document(i)
                .map(|d| {
                    pages::Pages::new(d, i, self.panel.hits.get(&i).and_then(|hit| hit.anchor))
                })
                .unwrap_or_default();
        }
        let pages = &self.panel.pages;
        let doc = pages.docs.get(pages.at);
        if rebuild || !keep {
            self.related = doc.map(|d| self.scan_files(i, d)).unwrap_or_default();
        }
        if markdown::class() == "EDIT"
            || !doc.is_some_and(|d| {
                markdown::display(
                    &self.related,
                    edit,
                    d,
                    self.panel.raw,
                    self.panel.reader_width,
                )
            })
        {
            SetWindowTextW(
                edit,
                w(&self
                    .transcript(i)
                    .unwrap_or_else(|_| "读取失败，请检查历史文件。".into()))
                .as_ptr(),
            );
        }
        SendMessageW(edit, EM_EMPTYUNDOBUFFER, 0, 0);
        if keep && line > 0 {
            let new_count = SendMessageW(edit, EM_GETLINECOUNT, 0, 0);
            SendMessageW(edit, EM_LINESCROLL, 0, line * new_count / count);
        }
    }
    fn scan_files(&self, i: usize, d: &V) -> files::Files {
        files::Files::scan(
            d,
            Path::new(s(&self.items[i], "_dir")),
            self.folder(i),
            &self
                .preferences
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .join("local/cove/attachments"),
        )
    }
    unsafe fn close_reader(&mut self) {
        self.view = false;
        self.panel.pages = Default::default();
        self.panel.current = None;
        self.related = Default::default();
        if self.panel.metadata_pending {
            self.refresh();
        }
        SetWindowTextW(self.ctrl[4], w("").as_ptr());
        SendMessageW(self.ctrl[4], EM_EMPTYUNDOBUFFER, 0, 0);
    }
    unsafe fn page_by(&mut self, h: HWND, step: isize, from_bottom: bool) {
        let p = &mut self.panel.pages;
        let next = p.at.saturating_add_signed(step);
        if next == p.at || next >= p.docs.len() {
            return;
        }
        p.at = next;
        self.render_reader(false);
        if from_bottom {
            SendMessageW(self.ctrl[4], WM_VSCROLL, SB_BOTTOM as _, 0);
        }
        self.redraw(h);
        SetFocus(self.ctrl[4]);
    }
    unsafe fn open_row(&mut self, h: HWND, i: usize) {
        self.panel.current = Some(i);
        self.view = true;
        self.panel.wheel = 0;
        self.panel.hover = None;
        self.panel.raw = false;
        self.render_reader(false);
        self.layout(h);
        SetFocus(self.ctrl[4]);
        if markdown::class() != "EDIT"
            && self
                .panel
                .hits
                .get(&i)
                .is_some_and(|hit| hit.anchor.is_some() && !search::select(self.ctrl[4], hit))
        {
            // Markdown can hide URLs and punctuation that are present in the original.
            self.panel.raw = true;
            self.render_reader(false);
            search::select(self.ctrl[4], &self.panel.hits[&i]);
            self.redraw(h);
        }
    }
    pub unsafe fn action(&mut self, h: HWND, msg: u32, wp: usize, lp: isize) {
        let mut r = RECT::default();
        GetClientRect(h, &mut r);
        let (width, height) = (r.right, r.bottom);
        let (x, y) = (lp as i16 as i32, (lp >> 16) as i16 as i32);
        if self.view {
            if msg == WM_MOUSEWHEEL {
                self.panel.wheel += (wp >> 16) as i16 as i32;
                let lines = -3 * (self.panel.wheel / 120);
                self.panel.wheel %= 120;
                let before = SendMessageW(self.ctrl[4], EM_GETFIRSTVISIBLELINE, 0, 0);
                self.scroll_reader(h, lines);
                if lines != 0
                    && self.panel.pages.docs.len() > 1
                    && before == SendMessageW(self.ctrl[4], EM_GETFIRSTVISIBLELINE, 0, 0)
                {
                    self.page_by(h, lines.signum() as isize, lines < 0);
                }
                return;
            }
            if (msg == WM_LBUTTONDOWN
                && x >= width - self.dp(20)
                && y >= self.dp(61)
                && y < self.dp(61) + self.reader_height(width, height))
                || (msg == WM_MOUSEMOVE && self.panel.drag.is_some())
            {
                let (top, size, first, max) = self.reader_thumb(width, height);
                if size == 0 {
                    return;
                }
                if msg == WM_LBUTTONDOWN {
                    self.panel.drag = Some(if y >= top && y < top + size {
                        y - top
                    } else {
                        size / 2
                    });
                    SetCapture(h);
                }
                let track = (self.reader_height(width, height) - size).max(1);
                let offset = (y - self.dp(61) - self.panel.drag.unwrap_or(0)).clamp(0, track);
                let target = (offset as i64 * max as i64 / track as i64) as i32;
                self.scroll_reader(h, target - first);
                return;
            }
        }
        if msg == WM_MOUSEMOVE {
            if let Some(dy) = self.panel.drag {
                let (_, sz) = self.thumb(height);
                let track = (height - self.dp(140) - sz).max(1);
                self.panel.scroll = ((y - self.dp(132) - dy) * self.maxscroll(height) / track)
                    .clamp(0, self.maxscroll(height));
                self.redraw(h);
                return;
            }
            let mut ev = TRACKMOUSEEVENT {
                cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as _,
                dwFlags: TME_LEAVE,
                hwndTrack: h,
                dwHoverTime: 0,
            };
            TrackMouseEvent(&mut ev);
            if self.view {
                let repaint = self.reader_hover_changed(width, height, (x, y));
                self.panel.mouse = (x, y);
                if repaint {
                    self.redraw(h);
                }
                return;
            }
            let was_bar = self.panel.mouse.0 >= width - self.dp(11);
            let highlight_changed =
                self.over_continue(width, self.panel.mouse.0) != self.over_continue(width, x);
            let on_bar = x >= width - self.dp(11);
            let old = self.panel.hover;
            self.panel.mouse = (x, y);
            self.panel.hover = if on_bar { None } else { self.row_at(y) };
            if was_bar != on_bar
                || highlight_changed
                || old != self.panel.hover
                || self.panel.menu
                || self.panel.tab == Tab::History
                || y < self.dp(132)
            {
                self.redraw(h);
            }
            return;
        }
        if msg == 0x2a3 {
            self.panel.hover = None;
            self.panel.mouse = (-1, -1);
            self.redraw(h);
            return;
        }
        if msg == WM_LBUTTONUP || msg == WM_CAPTURECHANGED {
            if self.panel.drag.take().is_some() {
                ReleaseCapture();
                self.redraw(h);
            }
            return;
        }
        if msg == WM_PAINT {
            let mut ps = PAINTSTRUCT::default();
            let out = BeginPaint(h, &mut ps);
            if width > 0 && height > 0 {
                let dc = CreateCompatibleDC(out);
                let bm = CreateCompatibleBitmap(out, width, height);
                let old = SelectObject(dc, bm);
                self.paint(dc, width, height);
                if !self.nav.attached() {
                    let edge = self.dp(1).max(1);
                    let outline = dock_region(width, height, self.dp(8));
                    let pen = CreateSolidBrush(border());
                    FrameRgn(dc, outline, pen, edge, edge);
                    DeleteObject(pen);
                    DeleteObject(outline);
                }
                BitBlt(out, 0, 0, width, height, dc, 0, 0, SRCCOPY);
                SelectObject(dc, old);
                DeleteObject(bm);
                DeleteDC(dc);
            }
            EndPaint(h, &ps);
            return;
        }
        if msg == WM_MOUSEWHEEL && !self.view {
            self.panel.wheel += (wp >> 16) as i16 as i32;
            self.panel.scroll = (self.panel.scroll - self.panel.wheel / 120 * self.dp(110))
                .clamp(0, self.maxscroll(height));
            self.panel.wheel %= 120;
            self.panel.hover = self.row_at(self.panel.mouse.1);
            self.redraw(h);
            return;
        }
        if msg == WM_KEYDOWN {
            match wp {
                33 | 34 if self.view => self.page_by(h, if wp == 33 { -1 } else { 1 }, false),
                27 => {
                    if self.view {
                        self.close_reader();
                    } else if self.panel.menu {
                        self.panel.menu = false;
                    } else {
                        SetWindowTextW(self.ctrl[1], w("").as_ptr());
                        self.panel.editing = false;
                    }
                    SetFocus(h);
                    self.layout(h);
                }
                13 if !self.view && !self.panel.tree() => {
                    if let Some(i) = self.panel.hover.or_else(|| self.rows.first().copied()) {
                        self.open_row(h, i);
                    }
                }
                70 if GetKeyState(17) < 0 && !self.view => {
                    self.panel.editing = true;
                    self.layout(h);
                    SetFocus(self.ctrl[1]);
                }
                38 | 40 | 33 | 34 | 36 | 35 if !self.view => {
                    let shift = match wp {
                        38 => -self.step(),
                        40 => self.step(),
                        33 => -height + self.dp(138),
                        34 => height - self.dp(138),
                        36 => -1000000,
                        _ => 1000000,
                    };
                    self.panel.scroll =
                        (self.panel.scroll + shift).clamp(0, self.maxscroll(height));
                    self.panel.hover = self.row_at(self.panel.mouse.1);
                    self.redraw(h);
                }
                _ => {}
            }
            return;
        }
        if msg == WM_LBUTTONDOWN {
            SetFocus(h);
            if (!self.nav.attached() || self.view) && y < self.dp(46) && x > width - self.dp(42) {
                PostMessageW(h, TOGGLE_HISTORY, 0, 0);
                return;
            }
            if self.panel.menu {
                self.panel.menu = false;
                if x >= width - self.dp(207) && y >= self.dp(130) {
                    let g = ((y - self.dp(130)) / self.dp(31)) as usize;
                    if g < self.groups.len() + 2 {
                        self.panel.group = g;
                        self.panel.scroll = 0;
                        self.panel.folds = [false; 2];
                        self.refresh();
                    }
                }
            } else if self.view
                && y < self.dp(43)
                && x >= width - self.dp(97)
                && x < width - self.dp(43)
            {
                self.panel.raw = !self.panel.raw;
                self.render_reader(true);
                SetFocus(self.ctrl[4]);
            } else if self.view && y < self.dp(49) && x < self.dp(46) {
                self.close_reader();
                self.layout(h);
            } else if y < self.dp(46) {
                if self.nav.attached() {
                    return;
                }
                let mut pt = POINT { x: x, y };
                ClientToScreen(h, &mut pt);
                if !self.nav.attached() && paired::start(self.owner, h, pt) {
                    return;
                }
                let handle = if self.owner.is_null() { h } else { self.owner };
                PostMessageW(
                    handle,
                    WM_NCLBUTTONDOWN,
                    HTCAPTION as _,
                    ((pt.y << 16) | (pt.x & 65535)) as isize,
                );
                return;
            } else if self.view {
                let i = self.panel.current.unwrap();
                if let Some(button) = self.footer_at(width, height, x, y) {
                    self.footer_click(h, i, button);
                }
            } else if y < self.dp(88) {
                if x > width - self.dp(51) {
                    self.panel.menu = true;
                } else {
                    if x >= width - self.dp(83) {
                        SetWindowTextW(self.ctrl[1], w("").as_ptr());
                    }
                    self.panel.editing = true;
                    self.layout(h);
                    SetFocus(self.ctrl[1]);
                }
            } else if y >= self.dp(92)
                && y < self.dp(125)
                && x >= self.dp(13)
                && x < width - self.dp(13)
            {
                let tab = [Tab::Recent, Tab::History, Tab::Brief]
                    [((x - self.dp(13)) * 3 / (width - self.dp(26))) as usize];
                self.select_tab(
                    tab,
                    if tab == Tab::History || tab == self.panel.tab {
                        0
                    } else {
                        self.panel.group
                    },
                );
            } else if y >= self.dp(130) {
                let (ty, sz) = self.thumb(height);
                if x >= width - self.dp(11) && sz > 0 {
                    self.panel.drag = Some(if y >= ty && y < ty + sz {
                        y - ty
                    } else {
                        sz / 2
                    });
                    if y < ty || y >= ty + sz {
                        let track = (height - self.dp(140) - sz).max(1);
                        let offset = (y - self.dp(132) - sz / 2).clamp(0, track);
                        self.panel.scroll = offset * self.maxscroll(height) / track;
                    }
                    SetCapture(h);
                } else if let Some((i, mid)) = self.row_hit(y) {
                    if self.panel.hover == Some(i)
                        && self.over_continue(width, x)
                        && (y - mid).abs() <= self.dp(12)
                    {
                        self.continue_session(h, i)
                    } else if x >= width - self.dp(46) && self.panel.hover == Some(i) {
                        self.pin(i)
                    } else {
                        self.open_row(h, i);
                    }
                } else {
                    for (g, (a, b, base, _)) in self.blocks().into_iter().enumerate() {
                        let dy = y - self.dp(130) + self.panel.scroll - base;
                        if a != b && dy >= 0 && dy < self.header() {
                            if self.panel.tree() {
                                let key = &self.panel.folders[g].key;
                                if !self.panel.expanded.remove(key) {
                                    self.panel.expanded.insert(key.clone());
                                }
                                self.refresh();
                            } else {
                                self.panel.folds[g] = !self.panel.folds[g];
                            }
                            break;
                        }
                    }
                }
            }
            self.panel.scroll = self.panel.scroll.min(self.maxscroll(height));
            self.redraw(h);
        }
    }
}
#[test]
fn activity_precision_and_timezone() {
    let t = activity_key("2026-12-29T23:30:00Z");
    assert!(t.is_some());
    assert_eq!(t, activity_key("2026-12-30T03:30:00.000000+04:00"));
    assert!(activity_key("2026-12-29T23:30:00.01Z") > t);
    assert!(
        activity_key("2026-12-29T23:30:00.010001+00:00") > activity_key("2026-12-29T23:30:00.01Z")
    );
    assert!(t > activity_key(""));
}
