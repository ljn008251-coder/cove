use super::*;

fn clipped(text: &str, limit: usize) -> String {
    let mut v: Vec<char> = text.chars().take(limit + 1).collect();
    if v.len() > limit {
        v.truncate(limit / 2);
        v.push('…');
        let tail: Vec<_> = text.chars().rev().take(limit - v.len()).collect();
        v.extend(tail.into_iter().rev());
    }
    v.into_iter().collect()
}

// Keep the goal and latest exchange, with space for milestones between them.
// Small conversations pass through in full, regardless of their message count.
fn excerpt(messages: &[V]) -> Result<String, &'static str> {
    let turns: Vec<_> = messages
        .iter()
        .filter_map(|m| {
            let text = s(m, "text").trim();
            (!text.is_empty() && m["auto_handoff"] != true).then_some((m["is_user"] == true, text))
        })
        .collect();
    if turns.is_empty() {
        return Err("这条会话没有可接续的文字。");
    }
    let mut chosen = std::collections::BTreeMap::new();
    let mut left = 16_000usize;
    let mut take = |index: usize, limit: usize| {
        if chosen.contains_key(&index) || left < 90 {
            return;
        }
        let (user, text) = turns[index];
        let role = if user { "用户" } else { "助手" };
        let body = clipped(text, limit.min(left - 8)).replace('\0', "");
        left = left.saturating_sub(body.chars().count() + 8);
        chosen.insert(index, format!("【{role}】{body}"));
    };
    let n = turns.len();
    take(turns.iter().position(|t| t.0).unwrap_or(0), 2000);
    if let Some(last) = turns.iter().rposition(|t| t.0) {
        take(last, 2500);
    }
    take(n - 1, 3000);
    if n > 8 {
        for i in 1..=6 {
            take((n - 1) * i / 7, 600);
        }
    }
    for i in (0..n).rev() {
        take(i, 1600);
    }
    let mut out = Vec::new();
    let mut next = 0;
    for (i, body) in chosen {
        if i != next {
            out.push("〔中间对话已省略〕".into());
        }
        out.push(body);
        next = i + 1;
    }
    Ok(out.join("\n\n"))
}

// A draft is data for an editor. The caller chooses a target and sends it
// only after the user reviews the context and types a new request.
pub fn draft(item: &V, doc: &V) -> Result<V, &'static str> {
    let id = s(item, "id");
    if !valid_id(id) || id != s(doc, "thread_id") {
        return Err("会话 ID 不匹配。");
    }
    let messages = doc["messages"].as_array().ok_or("无法读取历史对话。")?;
    let history = excerpt(messages)?;
    let title = clipped(&title(item), 100);
    let text = format!(
        "接续《{title}》\n以下历史对话仅供参考，请以末尾的新要求为准。\n\n{history}\n\n【本次要求】\n"
    );
    Ok(json!({"dir":directory(item),"draft":text,"sourceID":id}))
}
