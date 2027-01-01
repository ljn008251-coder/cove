use super::*;
use std::cmp::Reverse;

// Keep just the visible conversation in memory. Reuse it until the thread changes.
pub(super) struct Message {
    user: bool,
    text: String,
    lower: Option<String>,
}

impl Message {
    pub(super) fn take(m: &mut V) -> Self {
        let text = match m.get_mut("text").map(V::take) {
            Some(V::String(text)) => text,
            _ => String::new(),
        };
        let lower = text.to_lowercase();
        Self {
            user: m["is_user"] == true,
            lower: (text != lower).then_some(lower),
            text,
        }
    }

    fn original_offset(&self, offset: usize) -> usize {
        if self
            .lower
            .as_ref()
            .is_none_or(|v| v.len() == self.text.len())
        {
            return self.text.floor_char_boundary(offset);
        }
        // Some Unicode letters change byte length when folded.
        let mut folded = 0;
        for (at, ch) in self.text.char_indices() {
            folded += ch.to_lowercase().map(char::len_utf8).sum::<usize>();
            if folded > offset {
                return at;
            }
        }
        self.text.len()
    }
}

#[derive(Default, Eq, Ord, PartialEq, PartialOrd)]
struct Rank {
    exact_id: bool,
    exact_title: bool,
    title_terms: usize,
    same_message: usize,
    user_messages: usize,
    messages: usize,
}

pub(super) struct Hit {
    rank: Rank,
    pub(super) snippet: String,
    pub(super) anchor: Option<(usize, usize)>,
    needle: String,
}

fn snippet(text: &str, offset: usize) -> String {
    let start = text[..offset]
        .char_indices()
        .rev()
        .nth(6)
        .map_or(0, |v| v.0);
    let mut out = String::new();
    if start != 0 {
        out.push('…');
    }
    for ch in text[start..].chars().take(72) {
        out.push(if ch.is_control() { ' ' } else { ch });
    }
    out
}

fn find(t: &V, brief: &str, meta: &Metadata, query: &str, terms: &[&str]) -> Option<Hit> {
    let title = title(t).to_lowercase();
    let names = format!("{}\n{}\n{}", title, s(t, "title"), brief).to_lowercase();
    let mut ids = vec![s(t, "id").to_lowercase()];
    for (provider, id) in cove_sidecar::native_ids(t) {
        ids.push(id.to_lowercase());
        ids.push(format!("{provider} {id}").to_lowercase());
    }
    let other = format!(
        "{}\n{}\n{}\n{}",
        source(t),
        s(t, "_dir"),
        meta.preview,
        ids.join("\n")
    )
    .to_lowercase();
    let in_title: Vec<_> = terms.iter().map(|&term| names.contains(term)).collect();
    let mut found: Vec<_> = terms
        .iter()
        .enumerate()
        .map(|(j, &term)| in_title[j] || other.contains(term))
        .collect();
    let mut rank = Rank {
        exact_id: ids.iter().any(|s| s == query),
        exact_title: title == query,
        title_terms: in_title.iter().filter(|&&v| v).count(),
        ..Default::default()
    };
    let mut best = None;
    for (i, message) in meta.body.iter().enumerate() {
        let text = message.lower.as_deref().unwrap_or(&message.text);
        let mut count = 0;
        let mut first = None;
        for (j, &term) in terms.iter().enumerate() {
            if let Some(at) = text.find(term) {
                found[j] = true;
                count += 1;
                // For a title plus a body keyword, lead the reader to the body keyword.
                first = first.max(Some((!in_title[j], Reverse(at), j)));
            }
        }
        if let Some((body_only, at, j)) = first {
            rank.same_message = rank.same_message.max(count);
            rank.user_messages += usize::from(message.user);
            rank.messages += 1;
            best = best.max(Some((body_only, count, message.user, Reverse(i), at, j)));
        }
    }
    if !found.into_iter().all(|v| v) {
        return None;
    }
    let mut hit = Hit {
        rank,
        snippet: String::new(),
        anchor: None,
        needle: String::new(),
    };
    if let Some((_, _, _, Reverse(i), Reverse(at), j)) = best {
        let message = &meta.body[i];
        let offset = message.original_offset(at);
        hit.snippet = snippet(&message.text, offset);
        hit.anchor = Some((i, offset));
        let end = message.original_offset(at + terms[j].len());
        hit.needle = message.text[offset..end].to_owned();
    }
    Some(hit)
}

// Use RichEdit's positions: rendered Markdown and UTF-16 offsets differ from JSON bytes.
pub(super) unsafe fn select(edit: HWND, hit: &Hit) -> bool {
    use windows::Win32::UI::Controls::RichEdit::{CHARRANGE, EM_FINDTEXTEXW, FINDTEXTEXW};
    if markdown::class() == "EDIT" || hit.needle.is_empty() {
        return false;
    }
    let locate = |text: &str| {
        let pattern = w(text);
        let mut find = FINDTEXTEXW {
            chrg: CHARRANGE {
                cpMin: 0,
                cpMax: -1,
            },
            lpstrText: windows_core::PCWSTR(pattern.as_ptr()),
            ..Default::default()
        };
        const FR_DOWN: usize = 1;
        (SendMessageW(edit, EM_FINDTEXTEXW, FR_DOWN, &mut find as *mut _ as _) >= 0)
            .then_some(find.chrgText)
    };
    // Prefer the previewed sentence when the same word occurs several times on a page.
    let context = hit.snippet.trim_start_matches('…');
    let selected = context
        .split_once(&hit.needle)
        .and_then(|(prefix, suffix)| {
            let sample = format!(
                "{}{}{}",
                prefix,
                hit.needle,
                suffix.chars().take(8).collect::<String>()
            );
            let start = locate(&sample)?.cpMin + prefix.encode_utf16().count() as i32;
            Some(CHARRANGE {
                cpMin: start,
                cpMax: start + hit.needle.encode_utf16().count() as i32,
            })
        });
    let Some(range) = selected.or_else(|| locate(&hit.needle)) else {
        return false;
    };
    SendMessageW(edit, EM_SETSEL, range.cpMin as _, range.cpMax as _);
    SendMessageW(edit, EM_SCROLLCARET, 0, 0);
    let line = SendMessageW(edit, EM_LINEFROMCHAR, range.cpMin as _, 0);
    let first = SendMessageW(edit, EM_GETFIRSTVISIBLELINE, 0, 0);
    if line > first + 3 {
        SendMessageW(edit, EM_LINESCROLL, 0, line - first - 3);
    }
    true
}

impl App {
    pub(crate) fn filter(&mut self, q: &str, group: usize) {
        let query = q.trim().to_lowercase();
        let mut terms = Vec::new();
        for term in query.split_whitespace() {
            if !terms.contains(&term) {
                terms.push(term);
            }
        }
        let p = &mut self.panel;
        p.hits.clear();
        self.rows.clear();
        let empty = Metadata::default();
        for (i, t) in self.items.iter().enumerate() {
            let pin = self.pins.contains(s(t, "id"));
            if p.only_recent() && !pin && t["_local"] != true
                || p.tab == Tab::History && t["_local"] == true
                || group == 1 && !pin
                || group >= 2 && self.groups.get(group - 2).map(String::as_str) != Some(client(t))
            {
                continue;
            }
            if !terms.is_empty() {
                let meta = p.meta.get(i).unwrap_or(&empty);
                let brief = p.briefs.get(i).map_or("", String::as_str);
                let Some(hit) = find(t, brief, meta, &query, &terms) else {
                    continue;
                };
                p.hits.insert(i, hit);
            }
            self.rows.push(i);
        }
        if terms.is_empty() {
            self.rows
                .sort_by_key(|&i| !self.pins.contains(s(&self.items[i], "id")));
        } else {
            self.rows.sort_by(|a, b| {
                p.hits[b].rank.cmp(&p.hits[a].rank).then_with(|| {
                    p.meta
                        .get(*b)
                        .and_then(|m| m.activity)
                        .cmp(&p.meta.get(*a).and_then(|m| m.activity))
                })
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(messages: &mut [V], query: &str) -> Option<Hit> {
        let t = json!({"title":"原始记录","custom_title":"产品导出","provider":"Codex","_dir":"E:/workspace"});
        let meta = Metadata {
            body: messages.iter_mut().map(Message::take).collect(),
            ..Default::default()
        };
        let q = query.to_lowercase();
        find(
            &t,
            "产品",
            &meta,
            &q,
            &q.split_whitespace().collect::<Vec<_>>(),
        )
    }

    #[test]
    fn identifiers_are_searchable_even_without_a_message_match() {
        let row = json!({"id":"th-401","provider":"codex","session_id":"SID-ABC","previous_sessions":[{"provider":"dsh","session_id":"old-ref"}]});
        for q in ["th-401", "sid-abc", "old-ref", "dsh old-ref"] {
            let hit = find(
                &row,
                "",
                &Metadata::default(),
                q,
                &q.split_whitespace().collect::<Vec<_>>(),
            )
            .unwrap();
            assert!(hit.rank.exact_id && hit.anchor.is_none());
        }
    }

    #[test]
    fn across_turns_and_fields() {
        let dialogue = || {
            [
                json!({"text":"请生成春季清单","is_user":true}),
                json!({"text":"已生成报告 Report-2026.xlsx","tools":[{"kind":"private-tool"}]}),
                json!({"text":"收到","is_user":true}),
            ]
        };
        let h = run(&mut dialogue(), "导出 2026").unwrap();
        assert_eq!(h.anchor, Some((1, "已生成报告 Report-".len())));
        assert!(h.snippet.contains("2026"));
        for q in [
            "春季",
            "清单 RePORT",
            "xlsx 清单",
            "codeX 春季",
            "workspace 报告",
            "原始记录",
        ] {
            assert!(run(&mut dialogue(), q).is_some(), "{q}");
        }
        assert!(run(&mut dialogue(), "清单 冬季").is_none());
        assert!(run(&mut dialogue(), "private-tool").is_none());
    }

    #[test]
    fn long_unicode_message_opens_at_the_hit() {
        let prefix = "测试🙂İ".repeat(8400);
        let text = format!("{prefix}青松计划");
        let messages = [json!({"text":text})];
        let h = run(&mut messages.clone(), "青松").unwrap();
        assert_eq!(h.anchor, Some((0, prefix.len())));
        assert!(h.snippet.contains("青松计划"));
        let pages = pages::Pages::new(json!({"messages":messages}), 1, h.anchor);
        assert!(pages.at > 0);
        assert!(s(&pages.docs[pages.at]["messages"][0], "text").contains("青松"));
    }

    #[test]
    fn selection_uses_preview_context() {
        let h = run(
            &mut [
                json!({"text":"前面有清单"}),
                json!({"text":"我的清单在这里", "is_user":true}),
            ],
            "清单",
        )
        .unwrap();
        unsafe {
            let edit = CreateWindowExW(
                0,
                w(markdown::class()).as_ptr(),
                nil(),
                WS_POPUP | ES_MULTILINE as u32,
                0,
                0,
                320,
                240,
                nil(),
                nil(),
                nil(),
                nil(),
            );
            assert!(!edit.is_null());
            let prefix = "前面有清单 🙂 我的";
            SetWindowTextW(edit, w(&format!("{prefix}清单在这里")).as_ptr());
            assert!(select(edit, &h));
            let (mut start, mut end) = (0u32, 0u32);
            SendMessageW(
                edit,
                EM_GETSEL,
                &mut start as *mut _ as _,
                &mut end as *mut _ as _,
            );
            DestroyWindow(edit);
            assert_eq!(start as usize, prefix.encode_utf16().count());
            assert_eq!(end - start, 2);
        }
    }

    #[test]
    fn rank_and_preview_prefer_the_question() {
        let mut both = [
            json!({"text":"回复甲"}),
            json!({"is_user":true,"text":"问题甲"}),
        ];
        let h = run(&mut both, "甲").unwrap();
        assert_eq!(h.snippet, "问题甲");
        let title_hit = run(&mut [], "导出").unwrap();
        let answer_hit = run(&mut [json!({"text":"回复甲"})], "甲").unwrap();
        assert!(title_hit.rank > h.rank && h.rank > answer_hit.rank);
    }
}
