use super::*;
const LOGOS: &[u8] = include_bytes!("brands.bgra");
pub(super) const SIZES: [i32; 7] = [16, 20, 24, 28, 32, 40, 48];
pub(super) fn index(t: &V) -> Option<usize> {
    brand(&source(t))
}
pub(super) fn brand(src: &str) -> Option<usize> {
    let raw = src.trim_start_matches("Orca · ").to_ascii_lowercase();
    [
        "antigravity",
        "codex",
        "dsh",
        "opencode",
        "gemini",
        "qwen",
        "claude",
    ]
    .iter()
    .position(|v| *v == raw)
}
pub(super) fn name(t: &V) -> String {
    let x = title(t);
    let x = x.trim();
    if x.is_empty() {
        "未命名会话".into()
    } else {
        x.into()
    }
}
pub(super) fn shortened(s: &str, fits: impl Fn(&str) -> bool) -> String {
    if fits(s) {
        return s.into();
    }
    let chars: Vec<_> = s.chars().collect();
    let mut lo = 0;
    let mut hi = chars.len();
    let mut out = "…".to_string();
    while lo < hi {
        let n = (lo + hi) / 2;
        let tail = (n + 2) / 3;
        let text = format!(
            "{}…{}",
            chars[..n - tail].iter().collect::<String>().trim_end(),
            chars[chars.len() - tail..]
                .iter()
                .collect::<String>()
                .trim_start()
        );
        if fits(&text) {
            out = text;
            lo = n + 1
        } else {
            hi = n
        }
    }
    out
}
pub(super) unsafe fn logo(dc: HDC, id: usize, left: i32, top: i32, n: i32, bg: u32) {
    let sum = |sizes: &[i32]| sizes.iter().map(|x| (x * x * 4) as usize).sum::<usize>();
    let i = SIZES.iter().position(|v| *v == n).unwrap();
    let offset = sum(&SIZES) * id + sum(&SIZES[..i]);
    let mut buf = [0u8; 48 * 48 * 4];
    let count = (n * n * 4) as usize;
    for (dst, px) in buf[..count]
        .chunks_exact_mut(4)
        .zip(LOGOS[offset..offset + count].chunks_exact(4))
    {
        for channel in 0..3 {
            let base = (bg >> (8 * (2 - channel))) & 255;
            dst[channel] = (px[channel] as u32 + base * (255 - px[3] as u32) / 255).min(255) as u8;
        }
    }
    let mut info = BITMAPINFO::default();
    let hdr = &mut info.bmiHeader;
    hdr.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as _;
    hdr.biWidth = n;
    hdr.biHeight = -n;
    hdr.biPlanes = 1;
    hdr.biBitCount = 32;
    SetDIBitsToDevice(
        dc,
        left,
        top,
        n as _,
        n as _,
        0,
        0,
        0,
        n as _,
        buf.as_ptr() as _,
        &info,
        DIB_RGB_COLORS,
    );
}
pub(super) struct Tip {
    hwnd: HWND,
    tool: TTTOOLINFOW,
    text: Vec<u16>,
    last: Option<(usize, std::time::Instant)>,
    shown: bool,
    footer: Option<(&'static str, std::time::Instant, Option<record_menu::Layer>)>,
}
impl Tip {
    pub(super) unsafe fn new(parent: HWND, scale: i32) -> Self {
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            TOOLTIPS_CLASSW,
            nil(),
            WS_POPUP | TTS_ALWAYSTIP | TTS_NOPREFIX,
            0,
            0,
            0,
            0,
            parent,
            nil(),
            GetModuleHandleW(nil()),
            nil(),
        );
        let mut text = w(" ");
        let tool = TTTOOLINFOW {
            cbSize: std::mem::size_of::<TTTOOLINFOW>() as _,
            hwnd: parent,
            uId: 1,
            uFlags: TTF_TRACK | TTF_ABSOLUTE,
            lpszText: text.as_mut_ptr(),
            ..Default::default()
        };
        SendMessageW(hwnd, TTM_ADDTOOLW, 0, &tool as *const _ as _);
        SendMessageW(hwnd, TTM_SETMAXTIPWIDTH, 0, (410 * scale / 100) as _);
        Self {
            hwnd,
            tool,
            text,
            last: None,
            shown: false,
            footer: None,
        }
    }
    pub(super) unsafe fn hide(&mut self) {
        self.footer = None;
        self.last = None;
        if self.shown {
            SendMessageW(self.hwnd, TTM_TRACKACTIVATE, 0, &self.tool as *const _ as _);
            self.shown = false;
        }
    }
    pub(super) unsafe fn update(&mut self, a: &App, h: HWND) {
        let list = h;
        let mut pt = POINT::default();
        GetCursorPos(&mut pt);
        if a.popup.is_some() || a.hint.is_some() || a.panel.menu || WindowFromPoint(pt) != h {
            self.hide();
            KillTimer(h, 2);
            return;
        }
        if a.view {
            let mut r = RECT::default();
            GetClientRect(h, &mut r);
            ScreenToClient(h, &mut pt);
            let Some((label, button)) = a.footer_help(r.right, r.bottom, pt.x, pt.y) else {
                self.hide();
                KillTimer(h, 2);
                return;
            };
            if self.footer.as_ref().map(|f| f.0) != Some(label) {
                self.hide();
                self.footer = Some((label, std::time::Instant::now(), None));
            }
            if let Some((_, when, layer)) = &mut self.footer {
                if when.elapsed().as_millis() >= 360 {
                    if layer.is_none() {
                        *layer = record_menu::help(a, h, label, button);
                    }
                    KillTimer(h, 2);
                }
            }
            return;
        }
        self.footer = None;
        let id = {
            a.panel
                .hover
                .or_else(|| a.folder_tip(a.panel.mouse.1).map(|g| usize::MAX - g))
        };
        if id != self.last.map(|v| v.0) {
            if self.shown {
                SendMessageW(self.hwnd, TTM_TRACKACTIVATE, 0, &self.tool as *const _ as _);
                self.shown = false;
            }
            self.last = id.map(|i| (i, std::time::Instant::now()));
        }
        if let Some((i, when)) = self.last {
            if !self.shown && when.elapsed().as_millis() >= 350 {
                self.text = if let Some(t) = a.items.get(i) {
                    w(&format!(
                        "{}\r\n{}\r\n继续 · 在新会话中编辑近期对话摘录",
                        source(t),
                        name(t)
                    ))
                } else if let Some(label) = a.folder_label(usize::MAX - i) {
                    w(label)
                } else {
                    return;
                };
                self.tool.lpszText = self.text.as_mut_ptr();
                SendMessageW(
                    self.hwnd,
                    TTM_UPDATETIPTEXTW,
                    0,
                    &self.tool as *const _ as _,
                );
                let mut bounds = RECT::default();
                GetWindowRect(list, &mut bounds);
                let mut mi = MONITORINFO::default();
                mi.cbSize = std::mem::size_of::<MONITORINFO>() as _;
                GetMonitorInfoW(MonitorFromWindow(list, MONITOR_DEFAULTTONEAREST), &mut mi);
                let x = bounds
                    .left
                    .min(mi.rcWork.right - 430 * a.scale / 100)
                    .max(mi.rcWork.left);
                let y = if pt.y + 130 * a.scale / 100 > mi.rcWork.bottom {
                    pt.y - 120 * a.scale / 100
                } else {
                    pt.y + 22 * a.scale / 100
                };
                SendMessageW(
                    self.hwnd,
                    TTM_TRACKPOSITION,
                    0,
                    ((y << 16) | (x & 65535)) as _,
                );
                SendMessageW(self.hwnd, TTM_TRACKACTIVATE, 1, &self.tool as *const _ as _);
                self.shown = true;
            }
            if self.shown {
                KillTimer(h, 2);
            }
        } else {
            KillTimer(h, 2);
        }
    }
}
#[cfg(test)]
pub(super) unsafe fn save_bmp(
    path: std::ffi::OsString,
    dc: HDC,
    bm: HBITMAP,
    old: HGDIOBJ,
    width: i32,
    height: i32,
) {
    let mut buf = vec![0u8; (width * height * 4) as usize];
    let mut info = BITMAPINFO::default();
    let hdr = &mut info.bmiHeader;
    hdr.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as _;
    hdr.biWidth = width;
    hdr.biHeight = height;
    hdr.biPlanes = 1;
    hdr.biBitCount = 32;
    SelectObject(dc, old);
    GetDIBits(
        dc,
        bm,
        0,
        height as u32,
        buf.as_mut_ptr() as _,
        &mut info,
        DIB_RGB_COLORS,
    );
    let mut bytes = b"BM".to_vec();
    bytes.extend_from_slice(&((buf.len() + 54) as u32).to_le_bytes());
    bytes.extend_from_slice(&[0, 0, 0, 0, 54, 0, 0, 0]);
    bytes.extend_from_slice(std::slice::from_raw_parts(
        &info.bmiHeader as *const _ as *const u8,
        40,
    ));
    bytes.extend(buf);
    fs::write(path, bytes).unwrap();
}
