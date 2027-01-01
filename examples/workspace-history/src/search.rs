use super::*;
use std::cmp::Reverse;

// Keep just the visible conversation in memory. Reuse it until the thread changes.
pub struct Message {
    user: bool,
    text: String,
    lower: Option<String>,
}

impl Message {
    pub fn take(m: &mut V) -> Self {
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
pub struct Rank {
    exact_id: bool,
    exact_title: bool,
    title_terms: usize,
    same_message: usize,
    user_messages: usize,
    messages: usize,
}

pub struct Hit {
    pub rank: Rank,
    pub snippet: String,
    pub anchor: Option<(usize, usize)>,
    pub needle: String,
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

#[derive(Default)]
pub struct Metadata {
    pub preview: String,
    pub body: Vec<Message>,
}

pub fn search(item: &V, brief: &str, meta: &Metadata, query: &str) -> Option<Hit> {
    let lower = query.trim().to_lowercase();
    let terms: Vec<_> = lower.split_whitespace().collect();
    if terms.is_empty() {
        return None;
    }
    find(item, brief, meta, &lower, &terms)
}

fn find(t: &V, brief: &str, meta: &Metadata, query: &str, terms: &[&str]) -> Option<Hit> {
    let title = title(t).to_lowercase();
    let names = format!("{}\n{}\n{}", title, s(t, "title"), brief).to_lowercase();
    let mut ids = vec![s(t, "id").to_lowercase()];
    for (provider, id) in crate::native_ids(t) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(messages: &mut [V], query: &str) -> Option<Hit> {
        let t = json!({"title":"原始记录","custom_title":"产品导出","provider":"Codex","_dir":"example/workspace"});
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
