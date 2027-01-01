use super::*;
use crate::{
    glyph::draw,
    panel::{color, fill, rect, text},
};

// The reader is a separate RichEdit HWND. Keep the menu above it without
// moving focus to another window. All events go to the history pane.
#[derive(Default)]
pub(crate) struct Layer(HWND);
impl Drop for Layer {
    fn drop(&mut self) {
        unsafe {
            if !self.0.is_null() && IsWindow(self.0) != 0 {
                DestroyWindow(self.0);
            }
        }
    }
}

const BLEND: BLENDFUNCTION = BLENDFUNCTION {
    BlendOp: AC_SRC_OVER as u8,
    BlendFlags: 0,
    SourceConstantAlpha: 255,
    AlphaFormat: AC_SRC_ALPHA as u8,
};

// GDI leaves alpha undefined. Restore the opaque interior and compose a
// one-pixel outline and a small soft shadow in premultiplied BGRA.
fn edges(pixels: &mut [u32], width: i32, height: i32, pad: i32, radius: i32) {
    let border = color(0x393939, 0xe0e0e0);
    let opacity = color(60, 24) as f32;
    for (y, row) in pixels.chunks_exact_mut(width as usize).enumerate() {
        let edge_y = (y as i32).min(height - y as i32 - 1) - pad;
        for (x, pixel) in row.iter_mut().enumerate() {
            let edge_x = (x as i32).min(width - x as i32 - 1) - pad;
            if edge_y.min(edge_x) >= 1 && edge_x.max(edge_y) >= radius {
                *pixel |= 0xff000000;
                continue;
            }
            let dx = ((radius - edge_x) as f32 - 0.5).max(0.);
            let dy = ((radius - edge_y) as f32 - 0.5).max(0.);
            let dist = (dx * dx + dy * dy).sqrt() - radius as f32;
            if dist <= -1.5 {
                *pixel |= 0xff000000;
                continue;
            }
            let shadow = (1. - dist / pad as f32).clamp(0., 1.);
            let face = (0.5 - dist).clamp(0., 1.);
            let inside = (-0.5 - dist).clamp(0., 1.);
            let alpha = (face * 255. + (1. - face) * opacity * shadow * shadow).round() as u32;
            let gray = ((border & 255) as f32 * (face - inside) + (*pixel & 255) as f32 * inside)
                .round() as u32;
            *pixel = (alpha << 24) | gray * 0x10101;
        }
    }
}

unsafe fn surface(
    a: &App,
    bounds: RECT,
    radius: i32,
    paint: impl FnOnce(HDC, u32),
    show: impl FnOnce(HDC, POINT, SIZE) -> bool,
) -> bool {
    let pad = a.dp(10);
    let origin = POINT {
        x: bounds.left - pad,
        y: bounds.top - pad,
    };
    let size = SIZE {
        cx: bounds.right - bounds.left + 2 * pad,
        cy: bounds.bottom - bounds.top + 2 * pad,
    };
    if size.cx <= 0 || size.cy <= 0 {
        return false;
    }
    let dc = CreateCompatibleDC(nil());
    if dc.is_null() {
        return false;
    }
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size.cx,
            biHeight: -size.cy,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut bits = nil();
    let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, nil(), 0);
    if bitmap.is_null() {
        DeleteDC(dc);
        return false;
    }
    let old = SelectObject(dc, bitmap);
    SetViewportOrgEx(dc, -origin.x, -origin.y, nil());
    SetBkMode(dc, TRANSPARENT as _);
    let bg = color(0x1c1c1c, 0xffffff);
    fill(dc, bounds, bg, 0);
    paint(dc, bg);
    SetViewportOrgEx(dc, 0, 0, nil());
    GdiFlush();
    edges(
        std::slice::from_raw_parts_mut(bits as *mut u32, (size.cx * size.cy) as usize),
        size.cx,
        size.cy,
        pad,
        a.dp(radius),
    );
    let ok = show(dc, origin, size);
    SelectObject(dc, old);
    DeleteObject(bitmap);
    DeleteDC(dc);
    ok
}

impl Layer {
    #[cfg(test)]
    pub(super) fn handle(&self) -> HWND {
        self.0
    }
    unsafe fn present(
        &mut self,
        a: &App,
        h: HWND,
        bounds: RECT,
        radius: i32,
        paint: impl FnOnce(HDC, u32),
    ) -> bool {
        if self.0.is_null() {
            self.0 = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT,
                w("STATIC").as_ptr(),
                nil(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                h,
                nil(),
                GetModuleHandleW(nil()),
                nil(),
            );
            if self.0.is_null() {
                return false;
            }
        }
        let ok = surface(a, bounds, radius, paint, |dc, mut pt, size| {
            ClientToScreen(h, &mut pt);
            UpdateLayeredWindow(
                self.0,
                nil(),
                &pt,
                &size,
                dc,
                &POINT::default(),
                0,
                &BLEND,
                ULW_ALPHA,
            ) != 0
        });
        if ok && IsWindowVisible(h) != 0 && IsWindowVisible(self.0) == 0 {
            ShowWindow(self.0, SW_SHOWNOACTIVATE);
        }
        ok
    }
}

unsafe fn measure(dc: HDC, label: &str) -> i32 {
    let wstr = w(label);
    let mut sz = SIZE::default();
    GetTextExtentPoint32W(dc, wstr.as_ptr(), (wstr.len() - 1) as _, &mut sz);
    sz.cx
}

impl Popup {
    pub(super) unsafe fn present(&mut self, a: &App, h: HWND) -> bool {
        let mut r = RECT::default();
        GetClientRect(h, &mut r);
        if r.right < a.dp(130) || r.bottom < a.dp(118) {
            return false;
        }
        self.layout(a, r.right, r.bottom);
        let mut layer = std::mem::take(&mut self.layer);
        let ok = layer.present(a, h, self.bounds, 14, |dc, bg| self.paint(a, dc, bg));
        self.layer = layer;
        ok
    }
    unsafe fn paint(&self, a: &App, dc: HDC, bg: u32) {
        let d = |v| a.dp(v);
        let main = color(0xeeeeee, 0x191919);
        let muted = color(0xaaaaaa, 0x686868);
        let disabled = color(0x787878, 0x999999);
        let label_font = a.panel.fonts[3];
        let small = a.panel.fonts[1];
        for (j, &cell) in self.cells.iter().enumerate() {
            let i = j + self.first;
            let row = &self.rows[i];
            let off = row.action == Action::Disabled;
            let hover = self.selected == Some(i);
            if j > 0 && row.divider && cell.top > self.cells[j - 1].bottom {
                let y = cell.top - d(5);
                fill(
                    dc,
                    rect(cell.left + d(7), y, cell.right - d(7), y + 1),
                    color(0x343434, 0xececec),
                    0,
                );
            }
            let face = if hover && self.pressed == Some(i) {
                color(0x363636, 0xececec)
            } else if hover {
                color(0x2c2c2c, 0xf3f3f3)
            } else {
                bg
            };
            if face != bg {
                fill(dc, cell, face, d(8))
            }
            let fg = if off { disabled } else { main };
            let ink = if off {
                disabled
            } else if hover {
                main
            } else {
                color(0xc5c5c5, 0x515151)
            };
            let x = cell.left + d(17);
            let y = (cell.top + cell.bottom) / 2;
            if let Action::Handoff(ref agent) = row.action {
                if let Some(id) = rows::brand(agent) {
                    let n = *rows::SIZES
                        .iter()
                        .min_by_key(|n| (**n - d(16)).abs())
                        .unwrap();
                    rows::logo(dc, id, x - n / 2, y - n / 2, n, face);
                } else {
                    draw(dc, row.glyph, x, y, d(14), ink, face)
                }
            } else {
                draw(dc, row.glyph, x, y, d(14), ink, face)
            }
            let left = cell.left + d(34);
            let mut right = cell.right - d(10);
            if self.is_files() && !row.hint.is_empty() {
                SelectObject(dc, label_font);
                let name = rows::shortened(&row.label, |candidate| {
                    measure(dc, candidate) <= right - left
                });
                text(
                    dc,
                    label_font,
                    fg,
                    rect(left, cell.top + d(3), right, y + d(1)),
                    &name,
                    0,
                );
                text(
                    dc,
                    small,
                    muted,
                    rect(left, y, right, cell.bottom - d(3)),
                    &row.hint,
                    DT_PATH_ELLIPSIS,
                );
                continue;
            }
            if matches!(row.action, Action::Page(_)) {
                draw(dc, Glyph::Right, right - d(6), y, d(14), muted, face);
                right -= d(20);
            } else if !row.hint.is_empty() {
                // Prefer the complete command over its optional ID preview.
                SelectObject(dc, label_font);
                let start = left + measure(dc, &row.label) + d(8);
                SelectObject(dc, small);
                let short;
                let mut hint = row.hint.as_str();
                if measure(dc, hint) > right - start {
                    if let Some((_, suffix)) = hint.split_once('…') {
                        short = format!("…{suffix}");
                        hint = &short;
                    }
                }
                if measure(dc, hint) <= right - start {
                    text(
                        dc,
                        small,
                        if off { disabled } else { muted },
                        rect(start, cell.top, right, cell.bottom),
                        hint,
                        DT_RIGHT,
                    );
                    right = start - d(4);
                }
            }
            text(
                dc,
                label_font,
                fg,
                rect(left, cell.top, right, cell.bottom),
                &row.label,
                0,
            );
        }
        if self.cells.len() < self.rows.len() {
            let b = self.bounds;
            let height = b.bottom - b.top - d(28);
            let length = (height * self.cells.len() as i32 / self.rows.len() as i32).max(d(10));
            let top = b.top
                + d(14)
                + (height - length) * self.first as i32
                    / (self.rows.len() - self.cells.len()) as i32;
            fill(
                dc,
                rect(b.right - d(5), top, b.right - d(2), top + length),
                color(0x555555, 0xcccccc),
                d(1),
            );
        }
    }
    #[cfg(test)]
    pub(super) unsafe fn preview(&self, a: &App, dst: HDC) -> bool {
        surface(
            a,
            self.bounds,
            14,
            |dc, bg| self.paint(a, dc, bg),
            |dc, p, s| AlphaBlend(dst, p.x, p.y, s.cx, s.cy, dc, 0, 0, s.cx, s.cy, BLEND) != 0,
        )
    }
}

pub(crate) unsafe fn help(a: &App, h: HWND, label: &str, button: RECT) -> Option<Layer> {
    let mut client = RECT::default();
    GetClientRect(h, &mut client);
    let d = |v| a.dp(v);
    let width = d(label.chars().count() as i32 * 12 + 22);
    let left = ((button.left + button.right - width) / 2)
        .min(client.right - width - d(10))
        .max(d(10));
    let bounds = rect(left, button.top - d(36), left + width, button.top - d(7));
    let mut layer = Layer::default();
    layer
        .present(a, h, bounds, 9, |dc, _| {
            text(
                dc,
                a.panel.fonts[1],
                color(0xeeeeee, 0x191919),
                bounds,
                label,
                DT_CENTER,
            )
        })
        .then_some(layer)
}
pub(super) unsafe fn copied(a: &App, h: HWND) -> Option<Layer> {
    let mut r = RECT::default();
    GetClientRect(h, &mut r);
    let d = |v| a.dp(v);
    let x = r.right / 2;
    let y = r.bottom - d(if a.view { 73 } else { 34 });
    let bounds = rect(x - d(44), y - d(16), x + d(44), y + d(16));
    let mut layer = Layer::default();
    layer
        .present(a, h, bounds, 12, |dc, bg| {
            let ink = color(0xeeeeee, 0x191919);
            draw(dc, Glyph::Check, x - d(23), y, d(14), ink, bg);
            text(
                dc,
                a.panel.fonts[3],
                ink,
                rect(x - d(9), bounds.top, bounds.right, bounds.bottom),
                "已复制",
                0,
            );
        })
        .then_some(layer)
}
