use serde_json::{Value as V, json};
use std::fmt::Write as _;

pub mod draft;
pub mod search;

pub fn s<'a>(v: &'a V, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}
pub fn source(t: &V) -> String {
    let name = if s(t, "id").starts_with("hist-") {
        s(t, "model_label")
    } else {
        s(t, "provider")
    };
    let name = match name.to_lowercase().as_str() {
        "antigravity" => "Antigravity",
        "opencode" => "OpenCode",
        "codex" => "Codex",
        _ => name,
    };
    if s(t, "title").starts_with("[Orca · ") {
        format!("Orca · {name}")
    } else {
        name.into()
    }
}
pub fn client(t: &V) -> &str {
    let label = s(t, "model_label");
    let raw = if label.is_empty() || !s(t, "id").starts_with("hist-") {
        s(t, "provider")
    } else {
        label
    };
    [
        "Antigravity",
        "OpenCode",
        "DSH",
        "Qwen",
        "Codex",
        "Gemini",
        "Claude",
    ]
    .into_iter()
    .find(|n| n.eq_ignore_ascii_case(raw))
    .unwrap_or(if raw.is_empty() { "其他" } else { raw })
}
pub fn title(t: &V) -> String {
    let mut x = s(t, "custom_title");
    if x.is_empty() {
        x = s(t, "title")
    }
    x.trim_start_matches(&format!("[{}] ", source(t)))
        .replace(['\r', '\n', '\0'], " ")
}

pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

pub fn provider_label(id: &str) -> &str {
    match id {
        "codex" => "Codex",
        "opencode" => "OpenCode",
        "claude" => "Claude",
        "antigravity" => "Antigravity",
        "dsh" => "DSH",
        "hermes" => "Hermes",
        "qwen" => "Qwen",
        "kimi" => "Kimi",
        "zcode" => "ZCode",
        "copilot" => "Copilot",
        "cursor" => "Cursor",
        "grok" => "Grok",
        "kiro" => "Kiro",
        "cline" => "Cline",
        "pi" => "Pi",
        "droid" => "Droid",
        "codebuddy" => "CodeBuddy",
        "gemini" => "Gemini",
        _ => id,
    }
}

pub fn directory(item: &V) -> &str {
    if item["_local"] == true || !s(item, "worktree_path").is_empty() {
        s(item, "worktree_path")
    } else {
        s(item, "_dir")
    }
}

// Keep native IDs paired with the agent that issued them. Historical imports
// sometimes used "codex" as a placeholder provider for another client.
pub fn native_ids(item: &V) -> Vec<(&str, &str)> {
    let mut ids = Vec::new();
    let current = s(item, "session_id");
    if !current.trim().is_empty() {
        ids.push((client(item), current));
    }
    for old in item["previous_sessions"]
        .as_array()
        .into_iter()
        .flatten()
        .rev()
    {
        let provider = s(old, "provider");
        let sid = s(old, "session_id");
        if !provider.is_empty()
            && !sid.trim().is_empty()
            && !ids
                .iter()
                .any(|(p, id)| p.eq_ignore_ascii_case(provider) && *id == sid)
        {
            ids.push((provider_label(provider), sid));
        }
    }
    ids
}

pub enum Format {
    Markdown,
    Json,
    Meta,
}

pub fn render(t: &V, mut doc: V, format: Format, tail: Option<usize>) -> Result<String, String> {
    let id = s(t, "id");
    if !valid_id(id) || id != s(&doc, "thread_id") {
        return Err("会话 ID 不匹配。".into());
    }
    let messages = doc["messages"].as_array().ok_or("无法读取正文。")?;
    let agent = provider_label(client(t));
    let dir = directory(t);
    let mut info = json!({"cove_id":id, "agent":agent, "session_id":t["session_id"],
        "title": title(t), "workdir":dir,"message_count":messages.len()});
    for key in ["model_id", "handoff_source", "previous_sessions", "branch"] {
        if !t[key].is_null() {
            info[key] = t[key].clone()
        }
    }
    match format {
        Format::Meta => return Ok(info.to_string()),
        Format::Json => {
            doc["metadata"] = info;
            return serde_json::to_string_pretty(&doc).map_err(|e| e.to_string());
        }
        Format::Markdown => {}
    }
    let mut out = format!("# {}\n\n- Cove ID：{id}\n- Agent：{agent}\n", title(t));
    if s(t, "session_id").is_empty() {
        let _ = writeln!(out, "- {agent} ID：未记录");
    }
    for (p, sid) in native_ids(t) {
        let _ = writeln!(out, "- {p} ID：{sid}");
    }
    if !s(t, "handoff_source").is_empty() {
        let _ = writeln!(out, "- 来源 Cove ID：{}", s(t, "handoff_source"));
    }
    if !dir.is_empty() {
        let _ = writeln!(out, "- 工作目录：{dir}");
    }
    let _ = writeln!(out, "- 消息数：{}", messages.len());
    let start = messages
        .len()
        .saturating_sub(tail.unwrap_or(messages.len()));
    if start > 0 {
        let _ = writeln!(out, "\n（已省略前 {start} 条消息）");
    }
    for (i, m) in messages.iter().enumerate().skip(start) {
        let role = if m["is_user"] == true {
            "用户"
        } else {
            "助手"
        };
        let _ = write!(out, "\n## {} · {role}", i + 1);
        if !s(m, "created_at").is_empty() {
            let _ = write!(out, " · {}", s(m, "created_at"));
        }
        let _ = writeln!(out, "\n\n{}", s(m, "text"));
        for file in m["_attachment"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(V::as_str)
        {
            let _ = writeln!(out, "\n附件：{file}");
        }
        if let Some(tools) = m["tools"].as_array().filter(|v| !v.is_empty()) {
            let _ = writeln!(out, "\n（{} 次工具调用，详情见 JSON 导出）", tools.len());
        }
    }
    Ok(out)
}
