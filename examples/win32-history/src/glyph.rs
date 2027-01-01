//! Cove Lucide icons from the desktop app. The build-time masks use src/actions.LICENSE.
use super::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Glyph {
    Copy,
    Terminal,
    Message,
    Arrow,
    Text,
    Code,
    Right,
    Left,
    Bot,
    Pin,
    Unpin,
    Clip,
    More,
    Check,
    File,
    Folder,
    Branch,
}

const SIZES: [i32; 11] = [14, 16, 18, 20, 21, 24, 28, 32, 36, 42, 48];

pub fn size(px: i32) -> i32 {
    *SIZES.iter().min_by_key(|s| (**s - px).abs()).unwrap()
}

// The history pane uses monochrome GDI colors. Compose the pre-rendered SVG
// coverage against the actual row background to keep strokes smooth at any DPI.
pub unsafe fn draw(dc: HDC, glyph: Glyph, x: i32, y: i32, px: i32, fg: u32, bg: u32) {
    const DATA: &[u8] = include_bytes!("actions.alpha");
    let n = size(px);
    let sum = |limit: i32| {
        SIZES
            .iter()
            .filter(|v| **v < limit)
            .map(|v| (v * v) as usize)
            .sum::<usize>()
    };
    let start = glyph as usize * sum(i32::MAX) + sum(n);
    let mut pixels = [0u32; 48 * 48];
    for (p, &a) in pixels
        .iter_mut()
        .zip(&DATA[start..start + (n * n) as usize])
    {
        let gray = ((fg & 255) * a as u32 + (bg & 255) * (255 - a as u32) + 127) / 255;
        *p = 0x010101 * gray;
    }
    blit(dc, x - n / 2, y - n / 2, n, n, &pixels);
}

pub(super) unsafe fn blit(dc: HDC, x: i32, y: i32, width: i32, height: i32, pixels: &[u32]) {
    debug_assert!(pixels.len() >= (width * height) as usize);
    let mut info = BITMAPINFO::default();
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: width,
        biHeight: -height,
        biPlanes: 1,
        biBitCount: 32,
        ..Default::default()
    };
    SetDIBitsToDevice(
        dc,
        x,
        y,
        width as _,
        height as _,
        0,
        0,
        0,
        height as _,
        pixels.as_ptr() as _,
        &info,
        DIB_RGB_COLORS,
    );
}
