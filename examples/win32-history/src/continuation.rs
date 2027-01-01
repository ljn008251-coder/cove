use super::*;
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;

// WM_COPYDATA to the owning Cove window. The payload contains editable text only.
const HISTORY_DRAFT: usize = 0x434f5644;
// Older Cove builds must reject an explicit choice rather than silently use another agent.
const HISTORY_TARGET: usize = 0x434f5654;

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
fn excerpt(messages: &[V], files: &Path) -> Result<String, &'static str> {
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
        let body = clipped(text, limit.min(left - 8))
            .replace('\0', "")
            .replace(
                "file:///archive-attachments/",
                &format!("{}/", files.display()),
            );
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

fn draft(item: &V, doc: &V, files: &Path) -> Result<V, &'static str> {
    let messages = doc["messages"].as_array().ok_or("无法读取历史对话。")?;
    let history = excerpt(messages, files)?;
    let dir = cove_sidecar::directory(item);
    let title = clipped(&rows::name(item), 100);
    let text = format!(
        "接续《{title}》\n以下历史对话仅供参考，请以末尾的新要求为准。\n\n{}\n\n【本次要求】\n",
        history
    );
    Ok(serde_json::json!({"dir": dir, "draft": text, "sourceID":s(item,"id")}))
}

impl App {
    pub(super) unsafe fn continue_session(&mut self, h: HWND, i: usize) {
        self.continue_with(h, i, "");
    }
    pub(super) unsafe fn continue_with(&mut self, h: HWND, i: usize, provider: &str) {
        let Ok(doc) = self.document(i) else {
            warn("读取失败，请检查历史文件。");
            return;
        };
        let mut data = match draft(&self.items[i], &doc, &self.files) {
            Ok(data) => data,
            Err(msg) => return warn(msg),
        };
        let tag = if provider.is_empty() {
            HISTORY_DRAFT
        } else {
            data["provider"] = V::String(provider.to_string());
            HISTORY_TARGET
        };
        let payload = data.to_string();
        let packet = COPYDATASTRUCT {
            dwData: tag,
            cbData: payload.len() as u32,
            lpData: payload.as_ptr() as _,
        };
        let mut result = 0;
        if self.owner.is_null() || GetWindow(h, GW_OWNER) != self.owner {
            warn("请从 Cove 主窗口的历史会话中打开。");
        } else if SendMessageTimeoutW(
            self.owner,
            WM_COPYDATA,
            h as usize,
            &packet as *const _ as isize,
            SMTO_ABORTIFHUNG | SMTO_BLOCK,
            2000,
            &mut result,
        ) == 0
        {
            warn("Cove 暂未响应，请先检查是否已打开新会话。");
        } else if result != tag {
            // Stock Cove has no draft receiver. Never send keystrokes to the
            // focused conversation or overwrite the clipboard without a click.
            record_menu::manual(self, h, i, &data);
        } else {
            PostMessageW(h, DISMISS_HISTORY, 0, 0);
            #[cfg(not(test))]
            SetForegroundWindow(self.owner);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn history_draft_keeps_recent_text_and_exact_directory() {
        let item = json!({"title":"中文项目","_dir":"E:/原目录","session_id":"private-id"});
        let messages: Vec<_> = (0..15)
            .map(|i| {
                json!({
                    "text":format!("第{i}段"), "is_user":i%2==1, "tools":["private-tool"],
                    "reasoning_steps":["private-reasoning"]
                })
            })
            .collect();
        let doc = json!({"messages":messages});
        let data = draft(&item, &doc, Path::new("files")).unwrap();
        let text = s(&data, "draft");
        assert_eq!(data["dir"], "E:/原目录");
        assert!(text.contains("中文项目") && text.contains("第2段"));
        assert!(text.contains("【用户】第3段\n\n【助手】第4段"));
        assert!(text.ends_with("【助手】第14段\n\n【本次要求】\n"));
        assert!(!data.to_string().contains("private"));
        let native = json!({"_local":true,"worktree_path":"D:/workspace"});
        assert_eq!(
            draft(&native, &doc, Path::new("")).unwrap()["dir"],
            "D:/workspace"
        );
    }

    #[test]
    fn long_history_carries_goal_progress_and_latest_request_in_order() {
        let msgs: Vec<_> = (0..71)
            .map(|i| json!({"is_user":i%2==1,"text":format!("记录{i}段{}", "资料".repeat(900))}))
            .collect();
        let text = excerpt(&msgs, Path::new("")).unwrap();
        assert!(text.chars().count() < 17000);
        let order = [1, 30, 69, 70].map(|i| text.find(&format!("记录{i}段")).unwrap());
        assert!(order.windows(2).all(|w| w[0] < w[1]));
        assert!(text.contains("已省略"));
    }

    #[test]
    fn history_draft_limits_unicode_and_skips_empty_turns() {
        let doc = json!({"messages": [{"is_user":true, "text":"首".to_owned()+&"📎".repeat(4000)+"尾"}, {"text":" "}]});
        let data = draft(&V::Null, &doc, Path::new("")).unwrap();
        let text = s(&data, "draft");
        assert!(text.contains('首') && text.contains("…") && text.contains('尾'));
        assert!(text.chars().count() < 3100);
        assert!(!text.contains("助手"));
        assert!(draft(&V::Null, &json!({"messages":[{"tools":[]}]}), Path::new("")).is_err());
    }
}
