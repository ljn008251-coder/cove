use super::*;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use std::fmt::Write;
use windows_sys::Win32::System::LibraryLoader::{LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

pub unsafe fn class() -> &'static str {
    static RICH: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *RICH.get_or_init(|| {
        !LoadLibraryExW(
            w("Msftedit.dll").as_ptr(),
            nil(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
        .is_null()
    }) {
        "RICHEDIT50W"
    } else {
        "EDIT"
    }
}

// Emit ASCII RTF only. Untrusted transcript text cannot introduce control words.
fn escaped(out: &mut String, text: &str) {
    for u in text.encode_utf16() {
        match u {
            13 => {}
            10 => out.push_str(r"\line "),
            9 => out.push_str(r"\tab "),
            92 | 123 | 125 => {
                out.push('\\');
                out.push(u as u8 as char);
            }
            32..=126 => out.push(u as u8 as char),
            _ => {
                let _ = write!(out, r"\u{}?", u as i16);
            }
        }
    }
}
fn header(dark: bool) -> String {
    let mut out = String::from(
        r"{\rtf1\ansi\deff0\uc1{\fonttbl{\f0\fnil Microsoft YaHei UI;}{\f1\fmodern Consolas;}}{\colortbl;",
    );
    for c in if dark {
        [
            0xe2e2e2, 0xffffff, 0xa6acb5, 0xd1d9e1, 0x1e1e1e, 0x97d6bf, 0x303030, 0x232323,
            0x141414,
        ]
    } else {
        [
            0x262628, 0x111111, 0x646970, 0x225fb5, 0xf0f2f5, 0x196d57, 0xced2d9, 0xf0f0f0,
            0xffffff,
        ]
    } {
        let _ = write!(
            out,
            r"\red{}\green{}\blue{};",
            c >> 16,
            (c >> 8) & 255,
            c & 255
        );
    }
    out.push_str(r"}\viewkind4\pard\f0\fs21\cf1 ");
    out
}
const BODY: &str = r"\pard\plain\f0\fs21\cf1\sa115\sl248\slmult1 ";
fn render(files: &files::Files, out: &mut String, text: &str, width: i32, offset: i32, color: i32) {
    let mut links = Vec::new();
    let mut lists: Vec<Option<u64>> = vec![];
    let mut code = false;
    let mut quote = 0;
    let mut columns = 0;
    let mut score = false;
    let mut head = false;
    let mut row = false;
    let mut item = false;
    let mut line = false;
    let mut cell = 0;
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    for e in Parser::new_ext(text, options) {
        match e {
            Event::Start(Tag::Heading { level, .. }) => {
                let size = match level as u8 {
                    1 => 29,
                    2 => 26,
                    _ => 23,
                };
                let _ = write!(out, r"\pard\plain\f0\cf2\b\fs{size}\sb140\sa110 ");
            }
            Event::Start(Tag::Paragraph) => {
                if !item {
                    out.push_str(BODY);
                }
                if quote > 0 {
                    out.push_str(r"\li220\brdrl\brdrs\brdrw18\brdrcf7\brsp80\cf3 ");
                }
                item = false;
            }
            Event::End(TagEnd::Paragraph | TagEnd::Heading(_)) => {
                out.push_str(r"\par ");
                line = false;
            }
            Event::Start(Tag::BlockQuote(_)) => quote += 1,
            Event::End(TagEnd::BlockQuote(_)) => quote -= 1,
            Event::Start(Tag::CodeBlock(_)) => {
                out.push_str(r"\pard\plain\li140\ri100\sa140\sb60\f1\fs20\cf1\highlight5 ");
                code = true;
            }
            Event::End(TagEnd::CodeBlock) => {
                code = false;
                out.push_str(r"\par ");
                line = false;
            }
            Event::Start(Tag::Strong) => out.push_str(r"{\b\cf2 "),
            Event::Start(Tag::Emphasis) => out.push_str(r"{\i "),
            Event::Start(Tag::Strikethrough) => out.push_str(r"{\strike "),
            Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) => {
                let active = links.is_empty() && files.start(out, &dest_url);
                if !active {
                    out.push_str(r"{\cf4 ")
                }
                links.push(active);
            }
            Event::End(TagEnd::Link | TagEnd::Image) => {
                out.push_str(if links.pop() == Some(true) {
                    "}}}"
                } else {
                    "}"
                })
            }
            Event::End(TagEnd::Strong | TagEnd::Emphasis | TagEnd::Strikethrough) => out.push('}'),
            Event::Start(Tag::List(start)) => {
                if line {
                    out.push_str(r"\par ");
                    line = false;
                }
                lists.push(start);
            }
            Event::End(TagEnd::List(_)) => {
                lists.pop();
            }
            Event::Start(Tag::Item) => {
                let left = lists.len() * 300;
                let _ = write!(
                    out,
                    r"\pard\plain\f0\fs21\cf1\sa75\sl248\slmult1\li{left}\fi-270\tx{left} "
                );
                if let Some(Some(n)) = lists.last_mut() {
                    let _ = write!(out, r"{}.\tab ", n);
                    *n = n.saturating_add(1);
                } else {
                    out.push_str(r"{\cf3\bullet}\tab ");
                }
                item = true;
            }
            Event::End(TagEnd::Item) => {
                if line {
                    out.push_str(r"\par ");
                }
                line = false;
                item = false;
            }
            Event::TaskListMarker(on) => escaped(out, if on { "☑ " } else { "☐ " }),
            Event::Start(Tag::Table(align)) => {
                columns = align.len().max(1);
                score = columns == 3 && text.lines().any(|l| l.replace(" ", "").contains("|评分|"));
                head = true;
            }
            Event::Start(Tag::TableHead | Tag::TableRow) => {
                row = true;
                cell = 0;
                if columns <= 6 {
                    // Delimit table rows before wrapping ordinary paragraphs in chat cells.
                    let _ = write!(out, "\x01\\trowd\\trgaph105\\trleft{} ", offset + 150);
                    for i in 1..=columns {
                        if head {
                            out.push_str(r"\clcbpat5");
                        } else {
                            let _ = write!(out, r"\clcbpat{color}");
                        }
                        let _ = write!(
                            out,
                            r"\clbrdrt\brdrs\brdrw8\brdrcf7\clbrdrl\brdrs\brdrw8\brdrcf7\clbrdrr\brdrs\brdrw8\brdrcf7\clbrdrb\brdrs\brdrw8\brdrcf7\cellx{} ",
                            if score {
                                offset + 150 + (width - 150) * [30, 47, 100][i - 1] / 100
                            } else {
                                offset + 150 + (width - 150) * i as i32 / columns as i32
                            }
                        );
                    }
                } else {
                    out.push_str(BODY);
                }
            }
            Event::Start(Tag::TableCell) => {
                if columns <= 6 {
                    out.push_str(r"\pard\plain\intbl\f0\fs19\cf1\sb55\sa55 ");
                } else if cell > 0 {
                    out.push_str(r"  \u183?  ");
                }
                if head {
                    out.push_str(r"\b\cf2 ");
                }
                cell += 1;
            }
            Event::End(TagEnd::TableCell) => {
                if columns <= 6 {
                    out.push_str(r"\cell ");
                }
            }
            Event::End(TagEnd::TableHead | TagEnd::TableRow) => {
                out.push_str(if columns <= 6 { "\\row \x02" } else { r"\par " });
                row = false;
                head = false;
                line = false;
            }
            Event::End(TagEnd::Table) => {
                if color == 9 {
                    out.push_str(r"\pard\plain\f0\fs9\par ");
                }
            }
            Event::Code(t) => {
                out.push_str(r"{\f1\fs20\cf4\highlight5 ");
                let link = links.is_empty() && files.start(out, &t);
                escaped(out, &t);
                if link {
                    out.push_str("}}}")
                }
                out.push('}');
                line = true;
            }
            Event::Text(t) | Event::Html(t) | Event::InlineHtml(t) => {
                let text = if code {
                    t.strip_suffix('\n').unwrap_or(&t)
                } else {
                    &t
                };
                if !links.is_empty() {
                    escaped(out, text)
                } else if files.start(out, text) {
                    escaped(out, text);
                    out.push_str("}}}")
                } else {
                    let mut rest = text;
                    for key in files::prose(text) {
                        if let Some((before, after)) = rest.split_once(key) {
                            escaped(out, before);
                            let active = files.start(out, key);
                            escaped(out, key);
                            if active {
                                out.push_str("}}}")
                            }
                            rest = after;
                        }
                    }
                    escaped(out, rest)
                }
                line = true;
            }
            Event::Rule => out.push_str(r"\pard\brdrb\brdrs\brdrw10\brdrcf7\fs8\sa100\par "),
            Event::SoftBreak | Event::HardBreak => out.push_str(if row { " " } else { r"\line " }),
            _ => {}
        }
    }
}
fn assistant(files: &files::Files, out: &mut String, m: &V, width: i32) {
    let width = (width - 220).max(1150);
    let duration = s(m, "work_duration");
    if !duration.is_empty() {
        out.push_str(r"\pard\plain\f0\fs19\cf3\sb240\sa165\brdrb\brdrs\brdrw10\brdrcf7\brsp75 ");
        escaped(out, "工作了 ");
        escaped(out, duration);
        out.push_str(r"\par ");
    }
    let text = s(m, "text");
    let mut activity = std::collections::BTreeMap::<usize, [usize; 3]>::new();
    if let Some(tools) = m["tools"].as_array() {
        for t in tools {
            let kind = s(t, "kind");
            if matches!(kind, "status" | "reasoning" | "") {
                continue;
            }
            let at = t["text_offset"]
                .as_u64()
                .map(|n| n as usize)
                .filter(|&n| text.is_char_boundary(n))
                .unwrap_or(0);
            let counts = activity.entry(at).or_default();
            counts[usize::from(kind == "command")] += 1;
            counts[2] += usize::from(t["failed"] == true);
        }
    }
    let mut start = 0;
    for (at, [tools, commands, failed]) in activity {
        render(files, out, text[start..at].trim(), width, 0, 9);
        start = at;
        let mut summary = vec![];
        if tools > 0 {
            summary.push(format!("使用了 {tools} 个工具"));
        }
        if commands > 0 {
            summary.push(format!("运行了 {commands} 条命令"));
        }
        if failed > 0 {
            summary.push(format!("失败 {failed} 次"));
        }
        out.push_str(r"\pard\plain\f0\fs18\cf3\sb60\sa130 ");
        escaped(out, "活动   ·   ");
        escaped(out, &summary.join("，"));
        out.push_str(r"\par ");
    }
    render(files, out, text[start..].trim(), width, 0, 9);
}
fn chat(files: &files::Files, out: &mut String, file: &V, text: &str, width: i32) {
    let measured = text
        .lines()
        .map(|s| {
            s.chars()
                .map(|c| if c.is_ascii() { 126 } else { 220 })
                .sum::<i32>()
        })
        .max()
        .unwrap_or(0);
    let available = width - 240;
    let cap = available * 80 / 100;
    let size =
        if text.starts_with("# Files mentioned") || text.contains("|") && text.contains("---") {
            cap
        } else {
            (measured + 370).clamp(850, cap)
        };
    let size = if file.is_array() {
        size.max(3850.min(cap))
    } else {
        size
    };
    let offset = available - size;
    let color = 8;
    let mut content = String::new();
    if let Some(name) = file[0].as_str() {
        content.push_str(r"\pard\plain\f0\fs18\cf1\sa20 ");
        let max = ((size - 450) / 105).max(10) as usize;
        let short = if name.chars().count() > max {
            format!("{}…", name.chars().take(max - 1).collect::<String>())
        } else {
            name.to_owned()
        };
        let link = files.start(&mut content, name);
        escaped(&mut content, &short);
        if link {
            content.push_str("}}}")
        }
        content.push_str(r"\par \pard\plain\f0\fs16\cf3\sa110 ");
        escaped(
            &mut content,
            &format!("{:.1} KB", file[1].as_u64().unwrap_or(0) as f64 / 1024.0),
        );
        content.push_str(r"\par ");
    }
    message(files, &mut content, true, text, size, offset, color);
    // RichEdit uses stacked, fixed-height cell edges to round the user panel without an overlay.
    let cap_row = |out: &mut String, dy: f64| {
        let delta = (210. - (210. * 210. - dy * dy).max(0.).sqrt()).round() as i32;
        let _ = write!(
            out,
            r"\trowd\trrh-15\trgaph0\trleft{}\clcbpat8\clbrdrt\brdrs\brdrw10\brdrcf8\clbrdrl\brdrs\brdrw10\brdrcf8\clbrdrb\brdrs\brdrw10\brdrcf8\clbrdrr\brdrs\brdrw10\brdrcf8\cellx{} \pard\intbl\fs1\cell\row ",
            offset + 150 + delta,
            offset + size - delta
        );
    };
    for i in (0..9).rev() {
        cap_row(out, 23. * (i as f64 + 0.5));
    }
    let mut parts = content.split('\x01');
    let mut plain = parts.next().unwrap_or("");
    loop {
        if !plain.trim().is_empty() {
            let _ = write!(out, r"\trowd\trgaph150\trleft{} ", offset + 150);
            let _ = write!(
                out,
                r"\clcbpat{color}\clbrdrt\brdrs\brdrw10\brdrcf{color}\clbrdrl\brdrs\brdrw10\brdrcf{color}\clbrdrr\brdrs\brdrw10\brdrcf{color}\clbrdrb\brdrs\brdrw10\brdrcf{color}\cellx{} ",
                offset + size
            );
            let trimmed = plain.strip_suffix(r"\par ").unwrap_or(plain);
            let mut trimmed = trimmed.to_owned();
            if let Some(k) = trimmed.rfind(r"\pard") {
                let last = trimmed[k..].replacen(r"\sa115", r"\sa0", 1);
                trimmed.truncate(k);
                trimmed.push_str(&last);
            }
            out.push_str(&trimmed.replace(r"\pard", r"\pard\intbl").replacen(
                r"\plain",
                r"\plain\sb0",
                1,
            ));
            out.push_str(r"\cell\row ");
        }
        let Some(part) = parts.next() else { break };
        let (table, tail) = part.split_once('\x02').unwrap_or((part, ""));
        out.push_str(table);
        plain = tail;
    }
    for i in 0..9 {
        cap_row(out, 23. * (i as f64 + 0.5));
    }
    out.push_str(r"\pard\plain\f0\fs22\par ");
}
fn message(
    files: &files::Files,
    out: &mut String,
    user: bool,
    text: &str,
    width: i32,
    offset: i32,
    color: i32,
) {
    let mut body = text.trim();
    if user && body.starts_with("# Files mentioned by the user:") {
        if let Some((header, request)) = body.split_once("## My request:") {
            for file in header.lines().filter_map(|l| l.strip_prefix("## ")) {
                let name = file.split_once(": ").map_or(file, |v| v.0);
                out.push_str(r"\pard\plain\f0\fs18\cf3\sa90 ");
                escaped(out, "附件   ");
                let link = file
                    .split_once(": ")
                    .is_some_and(|(_, p)| files.start(out, p));
                escaped(out, name);
                if link {
                    out.push_str("}}}")
                }
                out.push_str(r"\par ");
            }
            body = request.trim();
        }
    }
    render(files, out, body, width, offset, color);
}
pub unsafe fn display(files: &files::Files, edit: HWND, doc: &V, raw: bool, width: i32) -> bool {
    let mut out = header(panel::DARK.get());
    let Some(messages) = doc["messages"].as_array() else {
        return false;
    };
    if !raw {
        out.push_str(r"\pard\plain\f0\fs6\par ");
    }
    let mut i = 0;
    while i < messages.len() {
        let user = messages[i]["is_user"] == true;
        let text = s(&messages[i], "text");
        i += 1;
        if raw {
            out.push_str(BODY);
            escaped(&mut out, if user { "你\n" } else { "助手\n" });
            escaped(&mut out, text);
            out.push_str(r"\par\par ");
        } else {
            if user {
                chat(
                    files,
                    &mut out,
                    &messages[i - 1]["_attachment"],
                    text,
                    width.max(1500),
                );
            } else {
                assistant(files, &mut out, &messages[i - 1], width.max(1500));
            }
        }
    }
    out.retain(|c| c != '\x01' && c != '\x02');
    out.push_str("}\0");
    SendMessageW(
        edit,
        WM_USER + 69,
        0,
        SendMessageW(edit, WM_USER + 59, 0, 0) | 0x04000000,
    );
    SendMessageW(edit, WM_USER + 67, 0, panel::color(0x141414, 0xffffff) as _);
    SendMessageW(edit, WM_USER + 53, 0, 0x7ffffffe);
    // EM_SETTEXTEX accepts an RTF stream with the default ANSI codepage.
    let settings = [0u32, 0u32];
    let ok = SendMessageW(
        edit,
        WM_USER + 97,
        settings.as_ptr() as _,
        out.as_ptr() as _,
    );
    SendMessageW(edit, EM_SETSEL, 0, 0);
    SendMessageW(edit, WM_VSCROLL, SB_TOP as _, 0);
    ok != 0
}
#[test]
fn formatting() {
    let mut o = String::new();
    chat(&Default::default(),&mut o,&V::Null,"# Files mentioned by the user:\n## demo.md: E:/demo.md\n## My request:\n# 标题\n**重点**\n\n| A | B |\n|---|---|\n| 1 | 2 |",6000);
    assert!(
        o.contains("demo.md")
            && !o.contains("E:/")
            && !o.contains("**")
            && o.contains(r"\cellx")
            && o.contains(r"\fs29")
    );
    let mut v = String::new();
    escaped(&mut v, r"{\object}");
    assert_eq!(v, r"\{\\object\}");
}

#[test]
fn chat_alignment() {
    let m = serde_json::json!({"text":"abc def","work_duration":"5m 33s","tools":[{"kind":"command","failed":true,"text_offset":3}]});
    for width in [3700, 8900] {
        let mut user = String::new();
        chat(&Default::default(), &mut user, &V::Null, "Hello", width);
        assert!(user.contains(&format!(r"\cellx{} ", width - 240)));
        let mut reply = String::new();
        assistant(&Default::default(), &mut reply, &m, width);
        assert!(!reply.contains(r"\trowd") && reply.contains("5m 33s"));
        assert!(reply.find("abc") < reply.find(" 1 ") && reply.find(" 1 ") < reply.find("def"));
    }
}
