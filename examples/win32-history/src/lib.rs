use serde_json::{json, Value as V};
use std::{fmt::Write as _, fs, path::Path};

pub fn read(p: &Path) -> Result<V, String> {
    serde_json::from_slice(&fs::read(p).map_err(|e| e.to_string())?).map_err(|e| e.to_string())
}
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

pub fn document(history: &Path, preferences: &Path, item: &V) -> Result<V, String> {
    let id = s(item, "id");
    if !valid_id(id) {
        return Err("无效的 Cove ID".into());
    }
    let root = if item["_local"] == true {
        preferences.with_file_name("threads")
    } else {
        history.to_path_buf()
    };
    let mut x = read(&root.join(format!("{id}.json")))?;
    if s(&x, "thread_id") != id || !x["messages"].is_array() {
        return Err("记录 ID 不匹配或正文无效。".into());
    }
    if item["_local"] == true {
        if let Ok(map) = read(&history.with_file_name("history-attachments.json")) {
            if let Some(ms) = x["messages"].as_array_mut() {
                for m in ms {
                    let file = &map[id][s(m, "id")];
                    if file.is_array() {
                        m["_attachment"] = file.clone();
                    }
                }
            }
        }
    }
    Ok(x)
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
    if item["_local"] == true {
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

// Stock builds can rewrite preferences without the optional previous_sessions
// field. Keep a profile-local index of observed IDs, never conversation text.
// The command-line reader only merges this index in memory.
pub fn merge_session_ids(prefs: &Path, settings: &mut V, save: bool) -> Result<(), String> {
    let Some(threads) = settings["threads"].as_array_mut() else {
        return Ok(());
    };
    let dir = prefs
        .parent()
        .and_then(Path::parent)
        .ok_or("会话配置目录无效")?
        .join("local/cove");
    let file = dir.join("history-agent-ids.json");
    let prior = match fs::read(&file) {
        Ok(bytes) => serde_json::from_slice::<V>(&bytes).map_err(|e| e.to_string())?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => json!({}),
        Err(e) => return Err(e.to_string()),
    };
    if !prior.is_object() {
        return Err("会话编号索引无效".into());
    }
    let mut next = json!({});
    for thread in threads {
        let id = s(thread, "id");
        if !valid_id(id) || id.starts_with("hist-") {
            continue;
        }
        let mut pairs: Vec<V> = Vec::new();
        let current = (s(thread, "provider"), s(thread, "session_id"));
        for item in [&prior[id], &thread["previous_sessions"]]
            .into_iter()
            .filter_map(V::as_array)
            .flatten()
        {
            let (provider, sid) = (s(item, "provider"), s(item, "session_id"));
            if provider.is_empty()
                || sid.trim().is_empty()
                || current.0.eq_ignore_ascii_case(provider) && current.1 == sid
                || pairs.iter().any(|p| {
                    s(p, "provider").eq_ignore_ascii_case(provider) && s(p, "session_id") == sid
                })
            {
                continue;
            }
            pairs.push(json!({"provider":provider,"session_id":sid}));
        }
        if save {
            let mut all = pairs.clone();
            if !current.0.is_empty() && !current.1.trim().is_empty() {
                all.push(json!({"provider":current.0,"session_id":current.1}));
            }
            if !all.is_empty() {
                next[id] = V::Array(all);
            }
        }
        if !pairs.is_empty() {
            thread["previous_sessions"] = V::Array(pairs);
        }
    }
    if save && prior != next {
        let tmp = file.with_extension("tmp");
        fs::create_dir_all(dir)
            .and_then(|_| fs::write(&tmp, next.to_string()))
            .and_then(|_| fs::rename(&tmp, &file))
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

pub fn lookup(config: &Path, id: &str, agent: Option<&str>) -> Result<(V, V), String> {
    if id.trim().is_empty() || (agent.is_none() && !valid_id(id)) {
        return Err("无效的会话 ID。".into());
    }
    let cfg = read(config)?;
    let history = Path::new(s(&cfg, "history"));
    let prefs = Path::new(s(&cfg, "profile")).join("cove/preferences.json");
    if !history.is_absolute() || !prefs.is_absolute() {
        return Err("Cove 目录配置无效。".into());
    }
    let archived = read(&history.join("index.json"))?;
    let mut active = if prefs.exists() {
        read(&prefs)?
    } else {
        V::Null
    };
    let _ = merge_session_ids(&prefs, &mut active, false);
    let mut found = None;
    for (local, rows) in [(false, &archived), (true, &active["threads"])] {
        for t in rows.as_array().into_iter().flatten() {
            let matches = match agent {
                None => s(t, "id") == id,
                Some(p) => native_ids(t)
                    .iter()
                    .any(|(name, sid)| name.eq_ignore_ascii_case(p) && *sid == id),
            };
            if !matches {
                continue;
            }
            if found.is_some() {
                return Err("匹配到多条记录，请核对 Cove ID。".into());
            }
            let mut item = t.clone();
            item["_local"] = V::Bool(local);
            if !local {
                let dirs =
                    read(&config.with_file_name("cove-history-workdirs.json")).unwrap_or(V::Null);
                let dir = dirs[s(t, "id")].as_str().unwrap_or(s(t, "imported_dir"));
                item["_dir"] = V::String(dir.into());
            }
            found = Some(item);
        }
    }
    let item = found.ok_or("找不到对应的 Cove 会话。")?;
    let doc = document(history, &prefs, &item)?;
    Ok((item, doc))
}

#[derive(Clone, Copy)]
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
