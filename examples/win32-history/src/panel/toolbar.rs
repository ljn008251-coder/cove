use super::*;
use crate::glyph::{draw, Glyph};
pub(super) const LABEL_FONT: usize = 5;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Button {
    Pin,
    Files,
    Continue,
    More,
    Prev,
    Next,
}

pub(super) fn inside(r: RECT, x: i32, y: i32) -> bool {
    (r.left..r.right).contains(&x) && (r.top..r.bottom).contains(&y)
}

// All toolbar surfaces are neutral colors over a solid panel. Integrate the
// circular edge over each pixel and mirror it so odd heights stay symmetric.
unsafe fn rounded(dc: HDC, r: RECT, radius: i32, face: u32, bg: u32) {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    let radius = radius.min(w / 2).min(h / 2);
    if radius <= 0 {
        return;
    }
    let mut pixels = vec![face; (w * h) as usize];
    let rad = radius as f32;
    let paper = (bg & 255) as f32;
    let contrast = (face & 255) as f32 - paper;
    for y in 0..radius {
        let edges: [f32; 8] = std::array::from_fn(|i| {
            let dy = rad - y as f32 - (i as f32 + 0.5) / 8.;
            rad - (rad * rad - dy * dy).sqrt()
        });
        for x in 0..radius {
            let coverage = edges
                .iter()
                .map(|edge| (x as f32 + 1. - edge).clamp(0., 1.))
                .sum::<f32>()
                / 8.;
            if coverage == 1. {
                break;
            }
            let pixel = (paper + contrast * coverage).round() as u32 * 0x010101;
            for row in [y, h - y - 1] {
                pixels[(row * w + x) as usize] = pixel;
                pixels[(row * w + w - 1 - x) as usize] = pixel;
            }
        }
    }
    glyph::blit(dc, r.left, r.top, w, h, &pixels);
}

impl App {
    #[cfg(test)]
    pub(crate) fn fixture_pages(&mut self, count: usize) {
        self.panel.pages.docs = vec![V::Null; count];
        self.pins.insert(s(&self.items[0], "id").into());
    }
    fn page_label_width(&self) -> i32 {
        let extra = self.panel.pages.docs.len().max(1).ilog10() as i32;
        self.dp(34 + extra * 14)
    }
    pub(super) fn stacked(&self, width: i32) -> bool {
        self.panel.pages.docs.len() > 1 && width < self.dp(232) + self.page_label_width()
    }
    pub(crate) fn footer_height(&self, width: i32) -> i32 {
        self.dp(if self.stacked(width) { 84 } else { 52 })
    }

    fn controls(&self, width: i32, height: i32) -> [(Button, RECT); 6] {
        let d = |v| self.dp(v);
        let bottom = height - d(11);
        let top = bottom - d(30);
        let inline = self.panel.pages.docs.len() > 1 && !self.stacked(width);
        let more = width - d(40);
        let end = more - d(5);
        let label = self.page_label_width();
        let start = if inline && width < d(280) + label {
            end - d(66)
        } else {
            (end - d(117)).max(d(72))
        };
        let mid = if inline {
            (start + d(66)) / 2
        } else {
            width / 2
        };
        let row = if inline { top } else { top - d(34) };
        let half = label / 2;
        [
            (Button::Pin, rect(d(10), top, d(38), bottom)),
            (Button::Files, rect(d(38), top, d(66), bottom)),
            (Button::Continue, rect(start, top, end, bottom)),
            (Button::More, rect(more, top, width - d(10), bottom)),
            (
                Button::Prev,
                rect(mid - half - d(24), row, mid - half, row + d(30)),
            ),
            (
                Button::Next,
                rect(mid + half, row, mid + half + d(24), row + d(30)),
            ),
        ]
    }
    fn enabled(&self, b: Button) -> bool {
        let pages = &self.panel.pages;
        match b {
            Button::Prev => pages.at > 0,
            Button::Next => pages.at + 1 < pages.docs.len(),
            Button::Files => pages.docs.len() > 1 || self.related.any(),
            _ => true,
        }
    }
    pub(super) fn footer_at(&self, width: i32, height: i32, x: i32, y: i32) -> Option<Button> {
        self.controls(width, height)
            .into_iter()
            .find(|&(b, r)| self.enabled(b) && inside(r, x, y))
            .map(|v| v.0)
    }
    pub(crate) fn footer_help(
        &self,
        width: i32,
        height: i32,
        x: i32,
        y: i32,
    ) -> Option<(&'static str, RECT)> {
        let i = self.panel.current?;
        let b = self.footer_at(width, height, x, y)?;
        let label = match b {
            Button::Pin if self.pins.contains(s(&self.items[i], "id")) => "取消置顶",
            Button::Pin => "置顶会话",
            Button::Files => "关联文件",
            Button::More => "会话 ID、接手与导出",
            Button::Continue => "新开会话继续，编辑后再发送",
            Button::Prev => "上一页",
            Button::Next => "下一页",
        };
        Some((
            label,
            self.controls(width, height)
                .into_iter()
                .find(|(btn, _)| *btn == b)?
                .1,
        ))
    }
    pub(super) unsafe fn draw_footer(&self, dc: HDC, width: i32, height: i32, i: usize) {
        let d = |v| self.dp(v);
        let (mx, my) = self.panel.mouse;
        let bg = color(0x141414, 0xffffff);
        let neutral = color(0xbcbcbc, 0x5c5c5c);
        let pages = &self.panel.pages;
        let pinned = self.pins.contains(s(&self.items[i], "id"));
        let top = height - self.footer_height(width);
        fill(
            dc,
            rect(d(12), top, width - d(12), top + 1),
            color(0x2a2a2a, 0xededed),
            0,
        );
        for (b, r) in self.controls(width, height) {
            if matches!(b, Button::Prev | Button::Next) && pages.docs.len() < 2 {
                continue;
            }
            if b == Button::Prev {
                text(
                    dc,
                    self.panel.fonts[LABEL_FONT],
                    neutral,
                    rect(r.right, r.top, r.right + self.page_label_width(), r.bottom),
                    &format!("{} / {}", pages.at + 1, pages.docs.len()),
                    DT_CENTER,
                );
            }
            let enabled = self.enabled(b);
            let hot = enabled && inside(r, mx, my);
            let active = match b {
                Button::Pin => pinned,
                Button::More => self.popup.as_ref().is_some_and(|v| v.is_more()),
                Button::Files => self.popup.as_ref().is_some_and(|v| v.is_files()),
                _ => false,
            };
            let x = (r.left + r.right) / 2;
            let y = (r.top + r.bottom) / 2;
            if b == Button::Continue {
                let face = if hot {
                    color(0xcfcfcf, 0x363636)
                } else {
                    color(0xe9e9e9, 0x1b1b1b)
                };
                let ink = color(0x141414, 0xffffff);
                rounded(dc, r, d(10), face, bg);
                let font = self.panel.fonts[LABEL_FONT];
                SelectObject(dc, font);
                let icon = glyph::size(d(13));
                let gap = d(6);
                let width = r.right - r.left;
                for (label, compact) in [("新开会话继续", false), ("继续", true)] {
                    let words = w(label);
                    let mut sz = SIZE::default();
                    GetTextExtentPoint32W(dc, words.as_ptr(), (words.len() - 1) as i32, &mut sz);
                    let total = sz.cx + gap + icon;
                    if total + d(16) > width {
                        if compact {
                            text(dc, font, ink, r, label, DT_CENTER);
                        }
                        continue;
                    }
                    let left = r.left + (width - total) / 2;
                    text(
                        dc,
                        font,
                        ink,
                        rect(left, r.top, left + sz.cx + 1, r.bottom),
                        label,
                        0,
                    );
                    draw(
                        dc,
                        Glyph::Arrow,
                        left + sz.cx + gap + icon / 2,
                        r.top + (r.bottom - r.top - icon) / 2 + icon / 2,
                        icon,
                        ink,
                        face,
                    );
                    break;
                }
                continue;
            }
            let ink = if !enabled {
                color(0x595959, 0xb8b8b8)
            } else if hot || active {
                color(0xeeeeee, 0x141414)
            } else {
                neutral
            };
            let surface = if active {
                color(0x2e2e2e, 0xeaeaea)
            } else if hot {
                color(0x252525, 0xf3f3f3)
            } else {
                bg
            };
            if surface != bg {
                rounded(dc, r, d(8), surface, bg)
            }
            let glyph = match b {
                Button::Pin if pinned => Glyph::Unpin,
                Button::Pin => Glyph::Pin,
                Button::Files => Glyph::Clip,
                Button::More => Glyph::More,
                Button::Prev => Glyph::Left,
                Button::Next => Glyph::Right,
                Button::Continue => unreachable!(),
            };
            draw(
                dc,
                glyph,
                x,
                y,
                if b == Button::More { d(18) } else { d(16) },
                ink,
                surface,
            );
        }
    }

    pub(super) unsafe fn footer_click(&mut self, h: HWND, i: usize, button: Button) {
        match button {
            Button::Pin => self.pin(i),
            Button::Files => {
                PostMessageW(h, record_menu::SHOW_FILES, 0, 0);
            }
            Button::Continue => self.continue_session(h, i),
            Button::More => {
                PostMessageW(h, WM_CONTEXTMENU, h as usize, -1);
            }
            Button::Prev => self.page_by(h, -1, false),
            Button::Next => self.page_by(h, 1, false),
        }
    }

    pub(crate) fn reader_files(&self, i: usize) -> Option<files::Files> {
        if self.panel.pages.docs.len() > 1 {
            let doc = self.document(i).ok()?;
            Some(self.scan_files(i, &doc))
        } else {
            None
        }
    }
}
