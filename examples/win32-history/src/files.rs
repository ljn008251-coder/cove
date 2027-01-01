use super::*;
use pulldown_cmark::{Event, Options, Parser, Tag};
use std::collections::HashMap;

#[derive(Default)]
pub struct Files {
    paths: Vec<PathBuf>,
    ids: HashMap<String, usize>,
    keys: HashMap<String, usize>,
}
fn decode(raw: &str) -> Option<String> {
    let mut b = raw.bytes().peekable();
    let mut out = vec![];
    while let Some(c) = b.next() {
        if c == b'%' {
            let mut v = b.clone();
            if let (Some(a), Some(z)) = (v.next(), v.next()) {
                if let (Some(a), Some(z)) = ((a as char).to_digit(16), (z as char).to_digit(16)) {
                    out.push((a * 16 + z) as u8);
                    b = v;
                    continue;
                }
            }
        }
        out.push(c)
    }
    String::from_utf8(out).ok()
}
fn local(raw: &str, base: &Path, relative: bool) -> Option<PathBuf> {
    let raw = raw.trim().trim_matches(['<', '>', '"']);
    if raw.starts_with("file://")
        && !raw.starts_with("file:///")
        && raw.as_bytes().get(8) != Some(&b':')
    {
        return None;
    }
    let raw = raw.split('#').next()?;
    let raw = raw
        .strip_prefix("file:///")
        .or_else(|| raw.strip_prefix("file://"))
        .unwrap_or(raw);
    let mut p = decode(raw)?.replace('\\', "/");
    if p.starts_with('/') && p.as_bytes().get(2) == Some(&b':') {
        p.remove(0);
    }
    for _ in 0..2 {
        if let Some((left, n)) = p.rsplit_once(':') {
            if n.parse::<u32>().is_ok() {
                p = left.to_owned()
            }
        }
    }
    if p.is_empty()
        || p.starts_with('/')
        || p.contains(['*', '?', '"', '<', '>', '|'])
        || p.chars().any(char::is_control)
    {
        return None;
    }
    let mut path = PathBuf::from(&p);
    if !path.is_absolute() {
        if !relative || p.contains(':') || !base.is_absolute() {
            return None;
        }
        path = base.join(path);
    }
    let s = path.to_str()?.replace('/', "\\");
    let b = s.as_bytes();
    if b.len() < 3 || !b[0].is_ascii_alphabetic() || &b[1..3] != b":\\" || s[2..].contains(':') {
        return None;
    }
    Some(PathBuf::from(s))
}
// Only split unquoted prose at token boundaries. Markdown destinations and
// quoted paths are handled separately so spaces and parentheses survive.
pub fn prose(text: &str) -> impl Iterator<Item = &str> {
    text.split_inclusive(|c: char| {
        c.is_whitespace() || "，。；、（）【】「」“”<>\"'《》|".contains(c)
    })
    .map(|part| {
        part.trim_end_matches(|c: char| {
            c.is_whitespace() || "，。；、（）【】「」“”<>\"'《》|,;.)".contains(c)
        })
    })
    .filter_map(|part| {
        let part = part.strip_prefix("file:///").unwrap_or(part);
        let i = part.as_bytes().windows(3).position(|b| {
            b[0].is_ascii_alphabetic() && b[1] == b':' && matches!(b[2], b'/' | b'\\')
        })?;
        let v = &part[i..];
        (v.len() > 3 && !part.contains("://")).then_some(v)
    })
}
fn resolve(path: &Path) -> PathBuf {
    if !path.exists() {
        // Optional local drive relocation for imported file links.
        if let (Some(old), Some(new)) = (
            std::env::var_os("COVE_HISTORY_OLD_ROOT"),
            std::env::var_os("COVE_HISTORY_NEW_ROOT"),
        ) {
            if !Path::new(&old).is_absolute() || !Path::new(&new).is_absolute() {
                return path.to_owned();
            }
            if let Ok(tail) = path.strip_prefix(old) {
                let other = Path::new(&new).join(tail);
                if other.exists() {
                    return other;
                }
            }
        }
    }
    path.to_owned()
}
impl Files {
    pub fn any(&self) -> bool {
        !self.paths.is_empty()
    }
    fn add(&mut self, key: &str, p: PathBuf) {
        let n = *self
            .keys
            .entry(p.to_string_lossy().to_lowercase())
            .or_insert_with(|| {
                self.paths.push(p);
                self.paths.len()
            });
        self.ids.insert(key.to_owned(), n);
    }
    pub fn start(&self, out: &mut String, key: &str) -> bool {
        if key.is_empty() {
            return false;
        }
        if let Some(id) = self.ids.get(key) {
            out.push_str(&format!(
                r#"{{\field{{\*\fldinst HYPERLINK "cove:{id}"}}{{\fldrslt{{\cf4\ul "#
            ));
            true
        } else {
            false
        }
    }
    pub fn scan(doc: &V, base: &Path, folder: Option<PathBuf>, attachments: &Path) -> Self {
        let mut files = Self::default();
        if let Some(p) = folder {
            files.add("", p);
        }
        for m in doc["messages"].as_array().into_iter().flatten() {
            if let Some(name) = m["_attachment"][0].as_str() {
                if Path::new(name).file_name().and_then(|x| x.to_str()) == Some(name) {
                    files.add(name, attachments.join(name));
                }
            }
            let text = s(m, "text");
            let mut add = |key: &str, rel: bool| {
                if let Some(p) = local(key, base, rel) {
                    files.add(key, p)
                }
            };
            for line in text.lines() {
                if let Some((_, p)) = line.strip_prefix("## ").and_then(|x| x.split_once(": ")) {
                    add(p, false)
                }
                let t = line.trim().trim_start_matches("- ").trim();
                if t.contains(' ') && local(t, base, false).is_some_and(|p| resolve(&p).exists()) {
                    add(t, false)
                }
            }
            for event in Parser::new_ext(
                text,
                Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS,
            ) {
                match event {
                    Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) => {
                        add(&dest_url, true)
                    }
                    Event::Code(t) => add(&t, false),
                    Event::Text(t) => {
                        for key in prose(&t) {
                            if local(key, base, false).is_some_and(|p| {
                                p.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                                    !e.is_empty()
                                        && e.len() <= 8
                                        && e.bytes().all(|c| c.is_ascii_alphanumeric())
                                }) || resolve(&p).exists()
                            }) {
                                add(key, false)
                            }
                        }
                    }
                    _ => (),
                }
            }
        }
        files
    }
    pub fn paths(&self) -> impl Iterator<Item = PathBuf> + '_ {
        self.paths.iter().map(|p| resolve(p))
    }
    pub unsafe fn open(&self, id: usize) {
        let Some(path) = self.paths.get(id.wrapping_sub(1)) else {
            return;
        };
        Self::open_path(&resolve(path));
    }
    pub unsafe fn open_path(p: &Path) {
        if !p.exists() {
            warn(&format!("找不到关联文件或目录\n{}", p.display()));
            return;
        }
        let ext = p
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let mut cmd = std::process::Command::new("explorer.exe");
        if !p.is_dir()
            && !matches!(
                ext.as_str(),
                "md" | "txt"
                    | "png"
                    | "jpg"
                    | "jpeg"
                    | "webp"
                    | "gif"
                    | "pdf"
                    | "bmp"
                    | "log"
                    | "json"
                    | "csv"
            )
        {
            cmd.arg("/select,");
        }
        if cmd.arg(&p).spawn().is_err() {
            warn("无法打开资源管理器")
        }
    }
}
// RichEdit ENLINK uses 4-byte packing even on Win64.
#[repr(C, packed(4))]
pub struct Link {
    pub hdr: NMHDR,
    pub msg: u32,
    wp: usize,
    lp: isize,
    start: i32,
    end: i32,
}
pub unsafe fn target(edit: HWND, l: &Link) -> Option<usize> {
    let len = l.end.checked_sub(l.start)?;
    if l.start < 0 || !(1..=65536).contains(&len) {
        return None;
    }
    let mut buf = vec![0u16; len as usize + 1];
    #[repr(C)]
    struct Range {
        start: i32,
        end: i32,
        buf: *mut u16,
    }
    let r = Range {
        start: l.start,
        end: l.end,
        buf: buf.as_mut_ptr(),
    };
    SendMessageW(edit, WM_USER + 75, 0, &r as *const _ as _);
    let text = String::from_utf16_lossy(&buf);
    text.trim_end_matches('\0')
        .strip_prefix("cove:")?
        .split('"')
        .next()?
        .parse()
        .ok()
}

#[test]
fn rich_click() {
    unsafe extern "system" fn receive(h: HWND, msg: u32, wp: usize, lp: isize) -> isize {
        if msg == WM_NOTIFY && (*(lp as *const NMHDR)).code == 0x70b {
            let l = &*(lp as *const Link);
            if l.msg == WM_LBUTTONUP {
                let id = target(l.hdr.hwndFrom, l);
                SetWindowLongPtrW(h, GWLP_USERDATA, id.unwrap_or(999) as _);
            }
        }
        DefWindowProcW(h, msg, wp, lp)
    }
    unsafe {
        let h = CreateWindowExW(
            0,
            w("STATIC").as_ptr(),
            nil(),
            WS_POPUP,
            0,
            0,
            600,
            400,
            nil(),
            nil(),
            nil(),
            nil(),
        );
        SetWindowLongPtrW(h, GWLP_WNDPROC, receive as *const () as _);
        let e = CreateWindowExW(
            0,
            w(markdown::class()).as_ptr(),
            nil(),
            WS_CHILD | WS_VISIBLE | ES_MULTILINE as u32 | ES_READONLY as u32,
            0,
            0,
            600,
            400,
            h,
            4 as _,
            nil(),
            nil(),
        );
        assert!(!e.is_null());
        let doc = serde_json::json!({"messages":[{"text":"[hello](E:/a.md) [hello](E:/b.md)"}]});
        let f = Files::scan(&doc, Path::new(""), None, Path::new(""));
        assert_eq!(f.paths.len(), 2);
        assert!(markdown::display(&f, e, &doc, false, 7200));
        let mut found = BTreeSet::new();
        for y in (1..120).step_by(4) {
            for x in (2..200).step_by(6) {
                let pos = (y << 16) | x;
                SendMessageW(e, WM_LBUTTONDOWN, 1, pos);
                SendMessageW(e, WM_LBUTTONUP, 0, pos);
                found.insert(GetWindowLongPtrW(h, GWLP_USERDATA));
            }
        }
        DestroyWindow(h);
        assert!(found.contains(&1) && found.contains(&2), "{found:?}");
    }
}
#[test]
fn file_formats() {
    let doc = serde_json::json!({"messages":[{"text":"[说明](file:///E:/project/a%20b.md#L12)\n\n[同一文件](<E:/project/a b.md:12>)\n\n[相对](./demo.rs)\n\n[web](https://example.com) 打开 E:\\project\\报告.pdf。\n\n## image.png: E:/image.png"}]});
    let f = Files::scan(&doc, Path::new("E:/project"), None, Path::new(""));
    assert_eq!(f.paths.len(), 4, "{:?}", f.paths);
    assert!(f.paths.contains(&PathBuf::from("E:/project/a b.md")));
    assert!(f.paths.contains(&PathBuf::from("E:/project/报告.pdf")));
    for raw in [
        r"\\host\share\x",
        "file://host/share",
        "https://host/a.pdf",
        "javascript:foo",
        "E:/file%00.txt",
    ] {
        assert!(local(raw, Path::new("E:/project"), true).is_none());
    }
}
