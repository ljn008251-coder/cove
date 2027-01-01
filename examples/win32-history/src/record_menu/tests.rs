use super::*;
use serde_json::json;

fn item() -> V {
    json!({"id":"hist-1a2b3c4d5e6f78901234","title":"整理项目交接文档",
        "provider":"codex","model_label":"Codex","session_id":"01234567-89ab-cdef-0123-456789abcdef"})
}
fn main_rows() -> Vec<Row> {
    menu(&item(), &json!(["codex", "claude", "gemini", "opencode"]))
}

#[test]
fn compact_labels_keep_the_original_values() {
    let t = item();
    let rows = main_rows();
    for (row, k) in rows.iter().zip(["id", "session_id"]) {
        let id = s(&t, k);
        assert_eq!(row.action, Action::Copy(id.to_string()));
        assert!(row.hint.contains('…') && row.hint.chars().count() <= 12);
        assert!(!row.label.contains(id))
    }
    assert_eq!(rows[2].action, Action::Copy(instructions(s(&t, "id"))));
    assert_eq!(rows[4].action, Action::Markdown);
    assert_eq!(rows[5].action, Action::Json);
    let mut t = item();
    t["session_id"] = V::Null;
    t["previous_sessions"] = json!([{"provider":"claude","session_id":"old-01"}]);
    let mut p = Popup::new(&t, Anchor::More, menu(&t, &V::Null));
    assert_eq!(p.rows[1].action, Action::Disabled);
    p.step(1);
    p.step(1);
    assert_eq!(p.selected, Some(2));
    assert_eq!(p.select(2, true), None);
    assert_eq!(p.select(1, true), Some(Action::Copy("old-01".into())));
    assert!(p.back());
    assert_eq!(p.selected, Some(2));
}

#[test]
fn stock_cove_offers_a_manual_draft_without_sending() {
    let request = json!({"sourceID":"hist-abc","provider":"codex","dir":"E:/项目","draft":"摘录\n\n【本次要求】\n"});
    let mut popup = Popup::new(&item(), Anchor::Continue, manual_rows(&request));
    popup.step(1);
    assert_eq!(popup.selected, Some(1));
    assert!(popup.rows[0].label.contains("Codex"));
    assert_eq!(
        popup.select(1, true),
        Some(Action::Copy(
            "来源 Cove ID：hist-abc\r\n原工作目录：E:/项目\r\n摘录\r\n\r\n【本次要求】\r\n"
                .to_owned()
        ))
    );
    assert_eq!(popup.select(2, true), Some(Action::Copy("E:/项目".into())));
    let no_dir = manual_rows(&json!({"draft":"原文","sourceID":"hist-1","dir":"未记录目录"}));
    assert_eq!(no_dir.len(), 2);
    assert!(no_dir
        .iter()
        .all(|r| matches!(r.action, Action::Disabled | Action::Copy(_))));
}

#[test]
fn agent_page_stays_in_place_and_returns_to_trigger() {
    let mut p = Popup::new(&item(), Anchor::More, main_rows());
    assert_eq!(p.select(3, true), None);
    assert_eq!(p.selected, Some(1));
    p.step(1);
    assert_eq!(
        p.select(p.selected.unwrap(), true),
        Some(Action::Handoff("claude".into()))
    );
    assert_eq!(p.select(0, false), None);
    assert_eq!(p.selected, Some(3));
    assert!(!p.back());
}

fn fixture() -> App {
    let dir = std::env::temp_dir().join(format!(
        "cove-menu-{}-{:?}",
        std::process::id(),
        std::thread::current().id()
    ));
    fs::create_dir(&dir).unwrap();
    let config = dir.join("cove.json");
    let index = dir.join("index.json");
    fs::write(
        &config,
        json!({"history":dir,"profile":dir,"files":dir}).to_string(),
    )
    .unwrap();
    fs::write(&index, json!([item()]).to_string()).unwrap();
    let mut a = App::load(&config, nil()).unwrap();
    fs::remove_file(config).unwrap();
    fs::remove_file(index).unwrap();
    fs::remove_dir(dir).unwrap();
    a.view = true;
    a.panel.current = Some(0);
    a
}

#[test]
fn clamps_and_scrolls_inside_the_sidebar() {
    let mut a = fixture();
    for scale in [100, 125, 150, 200] {
        a.scale = scale;
        for anchor in [
            Anchor::More,
            Anchor::Point(0, 0),
            Anchor::Point(9999, 9999),
            Anchor::Files,
        ] {
            let mut p = Popup::new(&item(), anchor, main_rows());
            for height in [175, 235, 315, 600] {
                let w = a.dp(290);
                let h = a.dp(height);
                for i in 0..p.rows.len() {
                    p.selected = Some(i);
                    p.layout(&a, w, h);
                    let r = p.bounds;
                    assert!(r.left >= a.dp(10) && r.right <= w - a.dp(10));
                    let bottom = if matches!(anchor, Anchor::Point(..)) {
                        h - a.dp(10)
                    } else {
                        h - a.dp(52)
                    };
                    assert!(r.top >= a.dp(10) && r.bottom <= bottom);
                    assert!(p.first <= i && i < p.first + p.cells.len());
                    let c = p.cells[i - p.first];
                    assert_eq!(p.hit(c.left + 1, c.top + 1), Some(i));
                    assert_eq!(p.hit(r.left, r.bottom), None);
                }
            }
        }
        let help = |x| {
            a.footer_help(a.dp(290), a.dp(600), a.dp(x), a.dp(574))
                .map(|v| v.0)
        };
        assert_eq!(help(27), Some("置顶会话"));
        assert_eq!(help(61), None);
        assert_eq!(help(186), Some("新开会话继续，编辑后再发送"));
        assert_eq!(help(263), Some("会话 ID、接手与导出"));
    }
}

#[test]
fn menu_keyboard_and_outside_click_dismissal() {
    let mut a = fixture();
    unsafe {
        let h = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            w("STATIC").as_ptr(),
            nil(),
            WS_POPUP,
            0,
            0,
            320,
            580,
            nil(),
            nil(),
            GetModuleHandleW(nil()),
            nil(),
        );
        assert!(!h.is_null());
        a.init_panel();
        let mut pop = Popup::new(&item(), Anchor::More, main_rows());
        assert!(pop.present(&a, h));
        let layer = pop.layer.handle();
        assert_eq!(GetWindow(layer, GW_OWNER), h);
        assert_eq!(IsWindowVisible(layer), 0);
        assert_eq!(IsWindowVisible(h), 0);
        let pos = |r: RECT| (((r.top + 2) << 16) | (r.left + 2)) as isize;
        let agent = pos(pop.cells[3]);
        a.popup = Some(pop);
        for event in [WM_MOUSEMOVE, WM_LBUTTONDOWN, WM_LBUTTONUP] {
            assert!(input(&mut a, h, event, 0, agent));
        }
        assert!(a.popup.as_ref().unwrap().parent.is_some());
        assert!(input(&mut a, h, WM_KEYDOWN, 40, 0));
        assert!(input(&mut a, h, WM_KEYDOWN, 40, 0));
        assert_eq!(a.popup.as_ref().unwrap().selected, Some(1));
        assert!(input(&mut a, h, WM_KEYDOWN, 27, 0));
        assert_eq!(a.popup.as_ref().unwrap().selected, Some(3));
        assert!(input(&mut a, h, WM_KEYDOWN, 27, 0));
        assert!(a.popup.is_none());
        assert_eq!(IsWindow(layer), 0);
        a.popup = Some(Popup::new(&item(), Anchor::More, main_rows()));
        assert!(input(&mut a, h, WM_LBUTTONDOWN, 0, -1));
        assert!(a.popup.is_none());
        assert!(a.view);
        let hint = paint::copied(&a, h);
        assert!(hint.is_some());
        drop(hint);
        DestroyWindow(h);
        for font in a.panel.fonts {
            DeleteObject(font);
        }
        DeleteObject(a.panel.search_bg);
    }
}

#[test]
fn pagination_avoids_footer_actions() {
    let mut a = fixture();
    for scale in [100, 125, 150, 200] {
        a.scale = scale;
        for pages in [4, 30, 300] {
            a.fixture_pages(pages);
            for width in [220, 266, 280, 310, 314, 354] {
                let w = a.dp(width);
                let h = a.dp(540);
                let top = h - a.footer_height(w);
                let mut pop = Popup::new(&item(), Anchor::More, main_rows());
                pop.layout(&a, w, h);
                assert!(pop.bounds.bottom <= top);
                let mut labels = std::collections::BTreeSet::new();
                for y in [h - a.dp(26), h - a.dp(60)] {
                    for x in (0..w).step_by(5) {
                        if let Some((name, r)) = a.footer_help(w, h, x, y) {
                            assert!(r.top >= top && r.left >= 0 && r.right <= w);
                            labels.insert(name);
                        }
                    }
                }
                assert!(labels.contains("下一页"));
                assert!(labels.contains("新开会话继续，编辑后再发送"));
                assert_eq!(labels.len(), 5);
            }
        }
    }
}

#[test]
fn toolbar_edges_at_desktop_scales() {
    use crate::panel::{color, DARK};
    let folder = std::env::var_os("COVE_MENU_PREVIEW").map(PathBuf::from);
    for (scale, dark, pages, hover) in [
        (150, true, 1, false),
        (150, true, 1, true),
        (100, true, 1, false),
        (125, false, 1, false),
        (175, true, 1, false),
        (200, false, 1, false),
        (150, true, 4, false),
    ] {
        DARK.set(dark);
        let mut a = fixture();
        a.scale = scale;
        let (w, h) = (a.dp(280), a.dp(60));
        unsafe {
            a.init_panel();
            a.related = files::Files::scan(&json!({}), &a.root, Some(a.root.clone()), &a.root);
            if pages > 1 {
                a.fixture_pages(pages);
            }
            let (x, y) = (w - a.dp(76), h - a.dp(26));
            let (_, button) = a.footer_help(w, h, x, y).unwrap();
            if hover {
                a.panel.mouse = (x, y + a.dp(300) - h);
            }
            let screen = GetDC(nil());
            let dc = CreateCompatibleDC(screen);
            let bm = CreateCompatibleBitmap(screen, w, h);
            ReleaseDC(nil(), screen);
            let old = SelectObject(dc, bm);
            SetViewportOrgEx(dc, 0, h - a.dp(300), nil());
            a.paint(dc, w, a.dp(300));
            SetViewportOrgEx(dc, 0, 0, nil());
            let (l, t, r, b) = (button.left, button.top, button.right - 1, button.bottom - 1);
            let bg = color(0x141414, 0xffffff);
            let face = GetPixel(dc, (l + r) / 2, t);
            assert_ne!(face, bg);
            if hover {
                assert_ne!(face, color(0xe9e9e9, 0x1b1b1b));
            }
            assert_eq!(GetPixel(dc, l, t), bg);
            let mut letters = 0;
            for x in (l + a.dp(8))..((l + r) / 2) {
                let pixel = GetPixel(dc, x, (t + b) / 2);
                assert_eq!(pixel & 255, (pixel >> 8) & 255);
                assert_eq!(pixel & 255, (pixel >> 16) & 255);
                if pixel != face {
                    letters += 1;
                }
            }
            assert!(letters > 0);
            let mut partial = 0;
            for dy in 0..a.dp(9) {
                for dx in 0..a.dp(8) {
                    let px = GetPixel(dc, l + dx, t + dy);
                    if px != face && px != bg {
                        partial += 1;
                    }
                    assert_eq!(px, GetPixel(dc, r - dx, b - dy));
                    assert_eq!(px, GetPixel(dc, l + dx, b - dy));
                    assert_eq!(px, GetPixel(dc, r - dx, t + dy));
                }
            }
            if let Some(dir) = &folder {
                let name = format!("toolbar-{scale}-{pages}-{hover}.bmp");
                rows::save_bmp(dir.join(name).into_os_string(), dc, bm, old, w, h);
            } else {
                SelectObject(dc, old);
            }
            DeleteObject(bm);
            DeleteDC(dc);
            for font in a.panel.fonts {
                DeleteObject(font);
            }
            DeleteObject(a.panel.search_bg);
            assert!(partial >= a.dp(5), "jagged edge at {scale}%");
        }
    }
}

#[test]
fn render_reader_and_menu() {
    use crate::panel::{color, rect, text, DARK};
    let mut a = fixture();
    let folder = std::env::var_os("COVE_MENU_PREVIEW").map(PathBuf::from);
    for (name, dark, scale, width) in [
        ("dark", true, 150, 290),
        ("light", false, 125, 354),
        ("agents", true, 150, 290),
        ("files", true, 100, 290),
        ("rest", true, 150, 290),
        ("official", true, 150, 280),
        ("pages", true, 150, 280),
        ("narrow", false, 125, 230),
    ] {
        DARK.set(dark);
        a.scale = scale;
        let d = |v: i32| (v * scale + 50) / 100;
        let (width, height) = (d(width), d(490));
        unsafe {
            a.init_panel();
            if name == "pages" || name == "narrow" {
                a.fixture_pages(4);
            }
            a.related = files::Files::scan(&json!({}), &a.root, Some(a.root.clone()), &a.root);
            let mut p = Popup::new(&item(), Anchor::More, main_rows());
            p.selected = Some(3);
            if name == "official" {
                p = Popup::new(
                    &item(),
                    Anchor::Continue,
                    manual_rows(&json!({"sourceID":"hist-demo","draft":"示例","dir":"E:/项目"})),
                );
                p.selected = Some(1);
            }
            if name == "agents" {
                p.select(3, true);
            }
            if name == "files" {
                p.anchor = Anchor::Files;
                p.rows = vec![
                    Row::new(
                        Glyph::File,
                        "新版本功能说明与项目交接计划（评审修订稿）.md",
                        Action::Open("readme.md".into()),
                    )
                    .hint(r"E:\Documents\Project\2026\Cove\release\plan\final\documents"),
                    Row::new(Glyph::Folder, "项目文档", Action::Open("Docs".into()))
                        .hint(r"E:\Documents\Project"),
                ];
                p.selected = Some(0);
            }
            p.layout(&a, width, height);
            a.popup = if name == "rest" { None } else { Some(p) };
            let screen = GetDC(nil());
            let dc = CreateCompatibleDC(screen);
            let bm = CreateCompatibleBitmap(screen, width, height);
            ReleaseDC(nil(), screen);
            let old = SelectObject(dc, bm);
            a.paint(dc, width, height);
            SetBkMode(dc, TRANSPARENT as _);
            for (line, y, header) in [
                ("你", 65, true),
                ("整理这次改动和待办，方便下一位同事接手。", 93, false),
                ("Codex", 136, true),
                ("已整理工作目录、相关文件和未完成的任务。", 164, false),
            ] {
                text(
                    dc,
                    a.panel.fonts[if header { 3 } else { 1 }],
                    if header {
                        color(0xeeeeee, 0x222222)
                    } else {
                        color(0xcacaca, 0x484848)
                    },
                    rect(d(17), d(y), width - d(16), d(y + 22)),
                    line,
                    0,
                );
            }
            if let Some(pop) = a.popup.as_ref() {
                assert!(pop.preview(&a, dc));
            }
            if let Some(dir) = &folder {
                rows::save_bmp(
                    dir.join(format!("{name}.bmp")).into_os_string(),
                    dc,
                    bm,
                    old,
                    width,
                    height,
                );
            } else {
                SelectObject(dc, old);
            }
            DeleteObject(bm);
            DeleteDC(dc);
            for font in a.panel.fonts {
                DeleteObject(font);
            }
            DeleteObject(a.panel.search_bg);
        }
    }
}
